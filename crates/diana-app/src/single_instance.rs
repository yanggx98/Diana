//! Single-instance guard so launching Diana while it is already running focuses the existing
//! window instead of opening a second one.
//!
//! Uses a cross-platform exclusive file lock (`File::try_lock`) paired with a localhost TCP
//! listener whose port and per-run token are written to a companion file. Keeping the endpoint
//! outside the locked file avoids Windows mandatory-lock read failures.

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    future::Future,
    io::{BufRead as _, BufReader, Write as _},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Waker},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use gpui::{AnyWindowHandle, App, Global};

const LOCK_FILE: &str = "instance.lock";
const ENDPOINT_FILE: &str = "instance.endpoint";
const ACTIVATE_CMD: &str = "ACTIVATE";
const IO_TIMEOUT: Duration = Duration::from_millis(500);
const ENDPOINT_RETRIES: usize = 10;
const ENDPOINT_RETRY_DELAY: Duration = Duration::from_millis(30);

/// Result of attempting to become the single running instance of Diana.
pub enum Acquire {
    /// No other instance holds the lock; proceed with normal startup.
    Primary(SingleInstance),
    /// Another instance is already running and has been asked to focus its window.
    Secondary,
}

/// Holds the single-instance lock and loopback listener for the lifetime of the primary process.
pub struct SingleInstance {
    _lock: Option<File>,
    endpoint_path: Option<PathBuf>,
    listener: Option<TcpListener>,
    addr: Option<SocketAddr>,
    token: u64,
    stop: Arc<AtomicBool>,
}

impl Global for SingleInstance {}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(addr) = self.addr {
            // Unblock `listener.accept()` in the background thread.
            let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(100));
        }
        if let Some(path) = self.endpoint_path.take() {
            let _ = fs::remove_file(path);
        }
        // `_lock` is dropped here, releasing the OS file lock immediately.
    }
}

/// Acquires the single-instance lock in the default per-user state directory.
///
/// If another instance is already running, notifies it to activate its window and returns
/// [`Acquire::Secondary`]. On unexpected filesystem errors, fails open as [`Acquire::Primary`]
/// so the app can still start.
pub fn acquire() -> Acquire {
    acquire_in(&default_state_dir())
}

/// Starts listening for activation requests from future launches and focuses `main_window` when
/// one arrives. Stores `instance` as a global so it stays alive until the app exits or
/// [`release`] is called.
pub fn listen(mut instance: SingleInstance, main_window: AnyWindowHandle, cx: &mut App) {
    let listener = instance.listener.take();
    let token = instance.token;
    let stop = instance.stop.clone();
    cx.set_global(instance);

    let Some(listener) = listener else {
        return;
    };

    let rx = spawn_listener_thread(listener, token, stop);
    cx.spawn(async move |cx| {
        while rx.recv().await {
            cx.update(|cx| {
                cx.activate(true);
                let _ = main_window.update(cx, |_, window, _| {
                    window.activate_window();
                });
            });
        }
    })
    .detach();
}

/// Releases the single-instance lock early (used right before spawning an updated binary on
/// restart, so the new process can become the primary instance immediately).
pub fn release(cx: &mut App) {
    if cx.has_global::<SingleInstance>() {
        cx.remove_global::<SingleInstance>();
    }
}

fn default_state_dir() -> PathBuf {
    dirs::runtime_dir()
        .or_else(dirs::cache_dir)
        .or_else(dirs::config_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("Diana")
}

fn acquire_in(dir: &Path) -> Acquire {
    if fs::create_dir_all(dir).is_err() {
        return Acquire::Primary(SingleInstance::unlocked());
    }

    let lock_path = dir.join(LOCK_FILE);
    let endpoint_path = dir.join(ENDPOINT_FILE);

    let Ok(lock_file) = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
    else {
        return Acquire::Primary(SingleInstance::unlocked());
    };

    match lock_file.try_lock() {
        Ok(()) => {
            let token = make_token();
            let (listener, addr) = match TcpListener::bind("127.0.0.1:0") {
                Ok(listener) => match listener.local_addr() {
                    Ok(addr) => {
                        let _ = write_endpoint(&endpoint_path, addr.port(), token);
                        (Some(listener), Some(addr))
                    }
                    Err(_) => (None, None),
                },
                Err(_) => (None, None),
            };
            Acquire::Primary(SingleInstance {
                _lock: Some(lock_file),
                endpoint_path: Some(endpoint_path),
                listener,
                addr,
                token,
                stop: Arc::new(AtomicBool::new(false)),
            })
        }
        Err(TryLockError::WouldBlock) => {
            notify_primary(&endpoint_path);
            Acquire::Secondary
        }
        Err(TryLockError::Error(_)) => Acquire::Primary(SingleInstance::unlocked()),
    }
}

impl SingleInstance {
    fn unlocked() -> Self {
        Self {
            _lock: None,
            endpoint_path: None,
            listener: None,
            addr: None,
            token: 0,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }
}

fn make_token() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let pid = u64::from(std::process::id());
    // SplitMix64 mix so two launches in the same millisecond still get distinct tokens.
    let mut z = nanos ^ pid.rotate_left(32) ^ 0x9e37_79b9_7f4a_7c15;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn write_endpoint(path: &Path, port: u16, token: u64) -> std::io::Result<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)?;
    writeln!(file, "{port} {token}")?;
    file.flush()
}

fn read_endpoint(path: &Path) -> Option<(u16, u64)> {
    let text = fs::read_to_string(path).ok()?;
    let mut parts = text.split_whitespace();
    let port: u16 = parts.next()?.parse().ok()?;
    let token: u64 = parts.next()?.parse().ok()?;
    Some((port, token))
}

fn notify_primary(endpoint_path: &Path) -> bool {
    for attempt in 0..ENDPOINT_RETRIES {
        if let Some((port, token)) = read_endpoint(endpoint_path)
            && send_activate(port, token)
        {
            return true;
        }
        if attempt + 1 < ENDPOINT_RETRIES {
            thread::sleep(ENDPOINT_RETRY_DELAY);
        }
    }
    false
}

fn send_activate(port: u16, token: u64) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, IO_TIMEOUT) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    if writeln!(stream, "{token} {ACTIVATE_CMD}").is_err() || stream.flush().is_err() {
        return false;
    }
    let mut reply = String::new();
    let mut reader = BufReader::new(stream);
    reader.read_line(&mut reply).is_ok() && reply.trim() == "OK"
}

fn spawn_listener_thread(
    listener: TcpListener,
    token: u64,
    stop: Arc<AtomicBool>,
) -> SignalReceiver {
    let (tx, rx) = signal_pair();
    let _ = thread::Builder::new()
        .name("diana-single-instance".into())
        .spawn(move || {
            for stream in listener.incoming() {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let Ok(stream) = stream else {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    continue;
                };
                handle_connection(stream, token, &tx);
            }
        });
    rx
}

fn handle_connection(mut stream: TcpStream, expected_token: u64, tx: &SignalSender) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let mut line = String::new();
    let read_ok = {
        let mut reader = BufReader::new(&stream);
        reader.read_line(&mut line).is_ok()
    };
    if !read_ok {
        return;
    }
    let mut parts = line.split_whitespace();
    let valid = parts
        .next()
        .and_then(|t| t.parse::<u64>().ok())
        .is_some_and(|t| t == expected_token)
        && parts.next() == Some(ACTIVATE_CMD);
    if valid {
        tx.notify();
        let _ = writeln!(stream, "OK");
        let _ = stream.flush();
    }
}

struct SignalState {
    notified: bool,
    closed: bool,
    waker: Option<Waker>,
}

struct SignalSender(Arc<Mutex<SignalState>>);

struct SignalReceiver(Arc<Mutex<SignalState>>);

fn signal_pair() -> (SignalSender, SignalReceiver) {
    let state = Arc::new(Mutex::new(SignalState {
        notified: false,
        closed: false,
        waker: None,
    }));
    (SignalSender(state.clone()), SignalReceiver(state))
}

impl SignalSender {
    fn notify(&self) {
        if let Ok(mut state) = self.0.lock() {
            state.notified = true;
            if let Some(waker) = state.waker.take() {
                waker.wake();
            }
        }
    }
}

impl Drop for SignalSender {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.lock() {
            state.closed = true;
            if let Some(waker) = state.waker.take() {
                waker.wake();
            }
        }
    }
}

impl SignalReceiver {
    fn recv(&self) -> impl Future<Output = bool> + '_ {
        SignalFuture(&self.0)
    }
}

struct SignalFuture<'a>(&'a Mutex<SignalState>);

impl Future for SignalFuture<'_> {
    type Output = bool;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let Ok(mut state) = self.0.lock() else {
            return Poll::Ready(false);
        };
        if state.notified {
            state.notified = false;
            Poll::Ready(true)
        } else if state.closed {
            Poll::Ready(false)
        } else {
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_instance_signals_first_and_lock_releases_on_drop() {
        let dir = tempfile::tempdir().unwrap();

        let Acquire::Primary(mut first) = acquire_in(dir.path()) else {
            panic!("first acquire should be Primary");
        };
        let listener = first.listener.take().expect("listener bound");
        let rx = spawn_listener_thread(listener, first.token, first.stop.clone());

        assert!(matches!(acquire_in(dir.path()), Acquire::Secondary));

        // The background thread should have flipped `notified` before `send_activate` returned.
        let notified = rx.0.lock().unwrap().notified;
        assert!(notified, "primary should have been notified to activate");

        // Releasing the first instance allows a new primary to take over (e.g. after restart).
        drop(first);
        assert!(matches!(acquire_in(dir.path()), Acquire::Primary(_)));
    }

    #[test]
    fn wrong_token_does_not_activate_primary() {
        let dir = tempfile::tempdir().unwrap();

        let Acquire::Primary(mut first) = acquire_in(dir.path()) else {
            panic!("first acquire should be Primary");
        };
        let port = first.addr.unwrap().port();
        let bad_token = first.token.wrapping_add(1);
        let listener = first.listener.take().expect("listener bound");
        let rx = spawn_listener_thread(listener, first.token, first.stop.clone());

        assert!(!send_activate(port, bad_token));
        assert!(!rx.0.lock().unwrap().notified);
    }

    #[test]
    fn stale_endpoint_file_does_not_block_fresh_start() {
        let dir = tempfile::tempdir().unwrap();
        write_endpoint(&dir.path().join(ENDPOINT_FILE), 1, 12345).unwrap();

        assert!(matches!(acquire_in(dir.path()), Acquire::Primary(_)));
    }
}
