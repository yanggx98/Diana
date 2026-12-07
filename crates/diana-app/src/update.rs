//! Looking for, downloading, verifying, and installing newer Diana releases. State lives in the
//! [`Updates`] global read by the status bar and the settings window.

use std::{
    io::Read as _,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use diana_core::update::{self, MAX_BINARY_SIZE, Platform, Release, Version};
use gpui::{App, Global};

use crate::config::{self, Config};

/// How long after start-up the automatic check waits, so it never competes with opening a note.
const START_DELAY: Duration = Duration::from_secs(10);
/// The most data read from the release metadata endpoint.
const MAX_RESPONSE: u64 = 1024 * 1024;
/// The most data read from a `.sha256` checksum asset.
const MAX_CHECKSUM_RESPONSE: u64 = 4096;

/// Where the check or in-app update stands.
#[derive(Clone, Debug, PartialEq)]
pub enum UpdateState {
    /// Nothing checked yet, or an automatic check failed (silently).
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading {
        release: Release,
        done: u64,
        total: u64,
    },
    Installing(Release),
    ReadyToRestart(Release),
    /// A check or installation the user asked for failed.
    Failed(String),
}

/// The state of the update check and installer, a global.
pub struct Updates {
    state: UpdateState,
    skipped: Option<Version>,
    auto: bool,
    cancel: Option<Arc<AtomicBool>>,
}

impl Global for Updates {}

impl Updates {
    /// Takes the outcome of a check. `manual` says whether the user asked for it: only then is a
    /// failure shown.
    fn finish(&mut self, result: Result<Option<Release>, String>, manual: bool) {
        self.state = match result {
            Ok(Some(release)) if release.is_newer_than(Version::current()) => {
                UpdateState::Available(release)
            }
            Ok(_) => UpdateState::UpToDate,
            Err(e) if manual => UpdateState::Failed(e),
            Err(_) => UpdateState::Idle,
        };
    }

    /// The release to tell the user about: a newer one they did not skip (or one ready to restart).
    fn pending(&self) -> Option<&Release> {
        match &self.state {
            UpdateState::Available(release) if Some(release.version) != self.skipped => {
                Some(release)
            }
            UpdateState::ReadyToRestart(release) => Some(release),
            _ => None,
        }
    }
}

/// Loads the saved settings, cleans up any leftover Windows `.old` binary from a prior update,
/// and schedules an automatic check when one is due.
pub fn init(cx: &mut App) {
    if let Ok(exe) = std::env::current_exe() {
        update::cleanup_old_binary(&exe);
    }
    let saved = Config::load();
    let auto = saved.auto_check_updates.unwrap_or(true);
    cx.set_global(Updates {
        state: UpdateState::Idle,
        skipped: saved.skipped_update.as_deref().and_then(Version::parse),
        auto,
        cancel: None,
    });
    if auto && update::check_is_due(saved.last_update_check, now()) {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(START_DELAY).await;
            cx.update(|cx| start_check(false, cx));
        })
        .detach();
    }
}

/// The state of the check/installer.
pub fn state(cx: &App) -> UpdateState {
    cx.try_global::<Updates>()
        .map_or(UpdateState::Idle, |u| u.state.clone())
}

/// A newer release the user has not skipped, if one is known.
pub fn pending(cx: &App) -> Option<Release> {
    cx.try_global::<Updates>()?.pending().cloned()
}

/// Whether `release` has both a package archive and a `.sha256` checksum for this platform.
pub fn can_install(release: &Release) -> bool {
    Platform::current()
        .and_then(|platform| release.package_for(platform))
        .is_some()
}

/// Whether the background check is on.
pub fn auto_enabled(cx: &App) -> bool {
    cx.try_global::<Updates>().is_none_or(|u| u.auto)
}

/// Turns the background check on or off and remembers it.
pub fn set_auto(on: bool, cx: &mut App) {
    with_updates(cx, |updates| updates.auto = on);
    save(|config| config.auto_check_updates = Some(on));
    cx.refresh_windows();
}

/// Stops telling the user about `release` (a newer one will be shown again).
pub fn skip(release: &Release, cx: &mut App) {
    with_updates(cx, |updates| updates.skipped = Some(release.version));
    save(|config| config.skipped_update = Some(release.version.to_string()));
    cx.refresh_windows();
}

/// Checks now because the user asked; a skipped release is shown again.
pub fn check_now(cx: &mut App) {
    if !cx.has_global::<Updates>()
        || matches!(
            cx.global::<Updates>().state,
            UpdateState::Checking | UpdateState::Downloading { .. } | UpdateState::Installing(_)
        )
    {
        return;
    }
    with_updates(cx, |updates| updates.skipped = None);
    save(|config| config.skipped_update = None);
    start_check(true, cx);
}

/// Cancels an in-progress update download.
pub fn cancel_install(cx: &mut App) {
    with_updates(cx, |updates| {
        if let Some(cancel) = updates.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
    });
}

/// Downloads `release`, verifies its SHA-256 checksum, unpacks the executable, and swaps it into
/// place on the background executor.
pub fn install(release: Release, cx: &mut App) {
    if !cx.has_global::<Updates>()
        || matches!(
            cx.global::<Updates>().state,
            UpdateState::Downloading { .. } | UpdateState::Installing(_)
        )
    {
        return;
    }
    let Some(platform) = Platform::current() else {
        with_updates(cx, |u| {
            u.state = UpdateState::Failed("unsupported platform for in-app updates".into());
        });
        cx.refresh_windows();
        return;
    };
    let Some((archive, checksum)) = release.package_for(platform) else {
        with_updates(cx, |u| {
            u.state = UpdateState::Failed("no matching release package for this platform".into());
        });
        cx.refresh_windows();
        return;
    };
    let archive_name = archive.name.clone();
    let archive_url = archive.url.clone();
    let total = archive.size;
    let checksum_url = checksum.url.clone();
    let current_exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(e) => {
            with_updates(cx, |u| {
                u.state = UpdateState::Failed(format!("could not locate current executable: {e}"));
            });
            cx.refresh_windows();
            return;
        }
    };

    let progress = Arc::new(AtomicU64::new(0));
    let cancel = Arc::new(AtomicBool::new(false));
    let download_done = Arc::new(AtomicBool::new(false));
    with_updates(cx, |u| {
        u.cancel = Some(cancel.clone());
        u.state = UpdateState::Downloading {
            release: release.clone(),
            done: 0,
            total,
        };
    });
    cx.refresh_windows();

    let bg_progress = progress.clone();
    let bg_cancel = cancel.clone();
    let bg_download_done = download_done.clone();
    let task = cx.background_executor().spawn(async move {
        let downloaded = download_package(
            &archive_url,
            &archive_name,
            &checksum_url,
            &bg_progress,
            &bg_cancel,
        );
        bg_download_done.store(true, Ordering::Relaxed);
        let (archive_bytes, expected_sha256) = downloaded?;
        update::verify_sha256(&archive_bytes, &expected_sha256).map_err(|e| e.to_string())?;
        let binary =
            update::extract_executable(platform, &archive_bytes).map_err(|e| e.to_string())?;
        update::install_binary(&current_exe, &binary).map_err(|e| e.to_string())?;
        Ok::<(), String>(())
    });

    let poll_release = release.clone();
    let poll_progress = progress.clone();
    let poll_done = download_done.clone();
    let poll_cancel = cancel.clone();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let done = poll_progress.load(Ordering::Relaxed);
            let finished_download = poll_done.load(Ordering::Relaxed);
            let cancelled = poll_cancel.load(Ordering::Relaxed);
            let mut keep_polling = true;
            cx.update(|cx| {
                if !cx.has_global::<Updates>() {
                    keep_polling = false;
                    return;
                }
                let state = &mut cx.global_mut::<Updates>().state;
                match state {
                    UpdateState::Downloading { .. } if finished_download && !cancelled => {
                        *state = UpdateState::Installing(poll_release.clone());
                        keep_polling = false;
                        cx.refresh_windows();
                    }
                    UpdateState::Downloading { done: cur, .. } if !finished_download => {
                        if *cur != done {
                            *cur = done;
                            cx.refresh_windows();
                        }
                    }
                    _ => keep_polling = false,
                }
            });
            if !keep_polling {
                break;
            }
        }
    })
    .detach();

    cx.spawn(async move |cx| {
        let result = task.await;
        let cancelled = cancel.load(Ordering::Relaxed);
        cx.update(|cx| {
            with_updates(cx, |u| {
                u.cancel = None;
                u.state = match result {
                    Ok(()) => UpdateState::ReadyToRestart(release),
                    Err(_) if cancelled => UpdateState::Available(release),
                    Err(e) => UpdateState::Failed(e),
                };
            });
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Launches the newly installed executable and quits this instance.
pub fn restart(cx: &mut App) {
    let exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(e) => {
            with_updates(cx, |u| {
                u.state = UpdateState::Failed(format!("could not restart: {e}"));
            });
            cx.refresh_windows();
            return;
        }
    };
    crate::single_instance::release(cx);
    match Command::new(exe).spawn() {
        Ok(_) => cx.quit(),
        Err(e) => {
            with_updates(cx, |u| {
                u.state = UpdateState::Failed(format!("could not launch updated Diana: {e}"));
            });
            cx.refresh_windows();
        }
    }
}

fn start_check(manual: bool, cx: &mut App) {
    if !cx.has_global::<Updates>() || cx.global::<Updates>().state == UpdateState::Checking {
        return;
    }
    with_updates(cx, |updates| updates.state = UpdateState::Checking);
    cx.refresh_windows();
    let task = cx
        .background_executor()
        .spawn(async move { fetch_latest() });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            if result.is_ok() {
                save(|config| config.last_update_check = Some(now()));
            }
            with_updates(cx, |updates| updates.finish(result, manual));
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Asks GitHub for the latest stable release. No release at all (404) counts as none.
fn fetch_latest() -> Result<Option<Release>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build();
    let response = agent
        .get(&update::latest_release_api())
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", concat!("Diana/", env!("CARGO_PKG_VERSION")))
        .call();
    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(ureq::Error::Status(code @ (403 | 429), _)) => {
            return Err(format!(
                "GitHub is limiting requests right now (HTTP {code}); try again later"
            ));
        }
        Err(ureq::Error::Status(code, _)) => return Err(format!("GitHub answered HTTP {code}")),
        Err(e) => return Err(format!("could not reach GitHub: {e}")),
    };
    let mut body = String::new();
    response
        .into_reader()
        .take(MAX_RESPONSE)
        .read_to_string(&mut body)
        .map_err(|e| format!("could not read the answer: {e}"))?;
    update::parse_latest(&body).map_err(|e| e.to_string())
}

fn download_package(
    archive_url: &str,
    archive_name: &str,
    checksum_url: &str,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, String), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(120))
        .build();
    let checksum_resp = agent
        .get(checksum_url)
        .set("User-Agent", concat!("Diana/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| format!("could not download checksum: {e}"))?;
    let mut checksum_text = String::new();
    checksum_resp
        .into_reader()
        .take(MAX_CHECKSUM_RESPONSE)
        .read_to_string(&mut checksum_text)
        .map_err(|e| format!("could not read checksum: {e}"))?;
    let expected_sha256 =
        update::parse_sha256(&checksum_text, archive_name).map_err(|e| e.to_string())?;

    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }

    let archive_resp = agent
        .get(archive_url)
        .set("User-Agent", concat!("Diana/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| format!("could not download update: {e}"))?;
    let mut reader = archive_resp.into_reader().take(MAX_BINARY_SIZE + 1);
    let mut archive_bytes = Vec::new();
    let mut chunk = [0u8; 32 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let n = reader
            .read(&mut chunk)
            .map_err(|e| format!("download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        archive_bytes.extend_from_slice(&chunk[..n]);
        if archive_bytes.len() as u64 > MAX_BINARY_SIZE {
            return Err("update archive exceeds size limit".into());
        }
        progress.store(archive_bytes.len() as u64, Ordering::Relaxed);
    }
    Ok((archive_bytes, expected_sha256))
}

fn with_updates(cx: &mut App, change: impl FnOnce(&mut Updates)) {
    if cx.has_global::<Updates>() {
        change(cx.global_mut::<Updates>());
    }
}

/// Reads the settings file, changes it and writes it back (the same way the other settings do).
fn save(change: impl FnOnce(&mut Config)) {
    let Some(path) = config::default_path() else {
        return;
    };
    let mut saved = Config::load_from(&path);
    change(&mut saved);
    if let Err(e) = saved.save_to(&path) {
        eprintln!("cannot save the update settings: {e}");
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str) -> Release {
        update::parse_latest(&format!(r#"{{"tag_name": "v{version}"}}"#))
            .unwrap()
            .unwrap()
    }

    fn updates() -> Updates {
        Updates {
            state: UpdateState::Checking,
            skipped: None,
            auto: true,
            cancel: None,
        }
    }

    #[test]
    fn a_newer_release_is_pending_until_it_is_skipped() {
        let mut u = updates();
        u.finish(Ok(Some(release("99.0.0"))), false);
        assert!(u.pending().is_some());
        u.skipped = Some(Version::parse("99.0.0").unwrap());
        assert!(u.pending().is_none());
        // a still newer release is shown again
        u.finish(Ok(Some(release("99.1.0"))), false);
        assert!(u.pending().is_some());
    }

    #[test]
    fn the_same_or_an_older_release_means_up_to_date() {
        let mut u = updates();
        u.finish(Ok(Some(release("0.0.1"))), false);
        assert_eq!(u.state, UpdateState::UpToDate);
        u.finish(Ok(None), true);
        assert_eq!(u.state, UpdateState::UpToDate);
        assert!(u.pending().is_none());
    }

    #[test]
    fn only_a_manual_check_shows_its_failure() {
        let mut u = updates();
        u.finish(Err("offline".into()), false);
        assert_eq!(u.state, UpdateState::Idle);
        u.finish(Err("offline".into()), true);
        assert_eq!(u.state, UpdateState::Failed("offline".into()));
    }
}
