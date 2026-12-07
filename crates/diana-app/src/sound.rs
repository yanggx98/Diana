//! Typing sound effects: pre-decoded WAV playback on a dedicated background audio thread.
//!
//! When disabled (the default), no audio thread or OS audio stream is ever created. Under
//! `#[cfg(test)]` playback is a no-op so headless GUI tests never touch audio hardware.

use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(not(test))]
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
#[cfg(not(test))]
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui::{App, Global};
use rodio::{Decoder, Source};
#[cfg(not(test))]
use rodio::{OutputStream, OutputStreamHandle};

use crate::editor::TypeSoundKind;

/// Default UI volume (linear 0.1..=1.0).
pub const VOLUME_DEFAULT: f32 = 0.5;
/// Minimum UI volume.
pub const VOLUME_MIN: f32 = 0.1;
/// Maximum UI volume.
pub const VOLUME_MAX: f32 = 1.0;
/// Volume adjustment step in Settings.
pub const VOLUME_STEP: f32 = 0.1;

/// Minimum interval between two played sounds so rapid duplicate callbacks (e.g. IME + pair
/// completion) never double-fire.
const DEBOUNCE_WINDOW: Duration = Duration::from_millis(15);
/// Maximum simultaneous overlapping voices to prevent clipping on held keys.
#[cfg(not(test))]
const MAX_POLYPHONY: usize = 10;
/// Release the OS audio stream after this much silence to save power on laptops.
#[cfg(not(test))]
const IDLE_RELEASE_TIMEOUT: Duration = Duration::from_secs(30);
/// Wait this long before retrying after an audio device open/play error.
#[cfg(not(test))]
const ERROR_RETRY_BACKOFF: Duration = Duration::from_secs(5);
/// Bounded channel capacity between UI thread and audio thread.
#[cfg(not(test))]
const CHANNEL_CAPACITY: usize = 16;

/// Bundled mechanical keyboard WAV samples (22.05 kHz, 16-bit mono PCM).
const MECH_KEY_1: &[u8] = include_bytes!("../../../assets/sounds/mechanical/key_1.wav");
const MECH_KEY_2: &[u8] = include_bytes!("../../../assets/sounds/mechanical/key_2.wav");
const MECH_KEY_3: &[u8] = include_bytes!("../../../assets/sounds/mechanical/key_3.wav");
const MECH_KEY_4: &[u8] = include_bytes!("../../../assets/sounds/mechanical/key_4.wav");
const MECH_SPACE: &[u8] = include_bytes!("../../../assets/sounds/mechanical/space.wav");
const MECH_ENTER: &[u8] = include_bytes!("../../../assets/sounds/mechanical/enter.wav");
const MECH_BACKSPACE: &[u8] = include_bytes!("../../../assets/sounds/mechanical/backspace.wav");

/// Available typing sound profiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SoundProfile {
    #[default]
    Mechanical,
}

impl SoundProfile {
    pub const ALL: &'static [Self] = &[Self::Mechanical];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Mechanical => "mechanical",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|p| p.id() == id)
    }
}

/// Global typing sound settings held in GPUI.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypingSoundSettings {
    /// Persisted master switch from Settings.
    pub enabled: bool,
    /// Ephemeral session mute toggled from the status bar (not persisted).
    pub muted: bool,
    /// Active sound profile.
    pub profile: SoundProfile,
    /// Linear UI volume in `VOLUME_MIN..=VOLUME_MAX`.
    pub volume: f32,
}

impl Default for TypingSoundSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            muted: false,
            profile: SoundProfile::default(),
            volume: VOLUME_DEFAULT,
        }
    }
}

impl Global for TypingSoundSettings {}

/// Clamps and snaps a volume value to `0.1` increments within `VOLUME_MIN..=VOLUME_MAX`.
pub fn clamp_volume(value: f32) -> f32 {
    if !value.is_finite() {
        return VOLUME_DEFAULT;
    }
    ((value * 10.0).round() / 10.0).clamp(VOLUME_MIN, VOLUME_MAX)
}

/// Maps linear UI volume `[0.0, 1.0]` to a natural perceptual gain curve.
pub fn perceptual_gain(volume: f32) -> f32 {
    let v = volume.clamp(0.0, 1.0);
    v * v
}

/// Reads the active typing sound settings (or defaults if uninitialized).
pub fn settings(cx: &App) -> TypingSoundSettings {
    cx.try_global::<TypingSoundSettings>()
        .copied()
        .unwrap_or_default()
}

/// Toggles the session mute flag (used by the status bar quick button).
/// Returns the new `muted` state.
pub fn toggle_muted(cx: &mut App) -> bool {
    let mut current = settings(cx);
    current.muted = !current.muted;
    let muted = current.muted;
    cx.set_global(current);
    if !muted && current.enabled {
        play_preview(current.profile, current.volume, TypeSoundKind::Key);
    }
    cx.refresh_windows();
    muted
}

/// Plays a typing sound if enabled and not muted. Never blocks the UI thread.
pub fn play(cx: &App, kind: TypeSoundKind) {
    let cfg = settings(cx);
    if !cfg.enabled || cfg.muted {
        return;
    }
    send_cmd(SoundCmd::Play {
        kind,
        profile: cfg.profile,
        volume: cfg.volume,
        bypass_debounce: false,
    });
}

/// Plays a single preview sound regardless of the session mute flag (used in Settings).
pub fn play_preview(profile: SoundProfile, volume: f32, kind: TypeSoundKind) {
    send_cmd(SoundCmd::Play {
        kind,
        profile,
        volume,
        bypass_debounce: true,
    });
}

/// Preloads the decoded PCM samples for `profile` on the background thread.
pub fn preload(profile: SoundProfile) {
    send_cmd(SoundCmd::Preload(profile));
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, allow(dead_code))]
enum SoundCmd {
    Play {
        kind: TypeSoundKind,
        profile: SoundProfile,
        volume: f32,
        bypass_debounce: bool,
    },
    Preload(SoundProfile),
}

#[cfg(test)]
fn send_cmd(_cmd: SoundCmd) {}

#[cfg(not(test))]
fn send_cmd(cmd: SoundCmd) {
    if let SoundCmd::Play {
        bypass_debounce: false,
        ..
    } = cmd
        && !debounce_allow(Instant::now())
    {
        return;
    }
    let tx = audio_sender();
    let _ = tx.try_send(cmd);
}

#[cfg(not(test))]
fn debounce_allow(now: Instant) -> bool {
    static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    let lock = LAST.get_or_init(|| Mutex::new(None));
    let Ok(mut guard) = lock.lock() else {
        return true;
    };
    allow_after_debounce(&mut guard, now, DEBOUNCE_WINDOW)
}

fn allow_after_debounce(last: &mut Option<Instant>, now: Instant, window: Duration) -> bool {
    if let Some(prev) = *last
        && now.saturating_duration_since(prev) < window
    {
        return false;
    }
    *last = Some(now);
    true
}

#[cfg(not(test))]
fn audio_sender() -> &'static SyncSender<SoundCmd> {
    static SENDER: OnceLock<SyncSender<SoundCmd>> = OnceLock::new();
    SENDER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<SoundCmd>(CHANNEL_CAPACITY);
        let _ = std::thread::Builder::new()
            .name("diana-sound".into())
            .spawn(move || audio_thread_loop(rx));
        tx
    })
}

/// Pre-decoded mono PCM clip shared across plays without per-keystroke allocation.
#[derive(Clone)]
struct DecodedClip {
    samples: Arc<[f32]>,
    sample_rate: u32,
}

impl DecodedClip {
    fn from_wav(bytes: &'static [u8]) -> Option<Self> {
        let decoder = Decoder::new_wav(Cursor::new(bytes)).ok()?;
        let sample_rate = decoder.sample_rate();
        let channels = usize::from(decoder.channels().max(1));
        let raw: Vec<f32> = decoder.convert_samples::<f32>().collect();
        if raw.is_empty() {
            return None;
        }
        let samples: Vec<f32> = if channels == 1 {
            raw
        } else {
            raw.chunks_exact(channels)
                .map(|frame| frame.iter().sum::<f32>() / channels as f32)
                .collect()
        };
        Some(Self {
            samples: Arc::from(samples),
            sample_rate,
        })
    }
}

struct ProfileBank {
    keys: Vec<DecodedClip>,
    space: Option<DecodedClip>,
    enter: Option<DecodedClip>,
    backspace: Option<DecodedClip>,
}

impl ProfileBank {
    fn load(profile: SoundProfile) -> Self {
        match profile {
            SoundProfile::Mechanical => Self {
                keys: [MECH_KEY_1, MECH_KEY_2, MECH_KEY_3, MECH_KEY_4]
                    .into_iter()
                    .filter_map(DecodedClip::from_wav)
                    .collect(),
                space: DecodedClip::from_wav(MECH_SPACE),
                enter: DecodedClip::from_wav(MECH_ENTER),
                backspace: DecodedClip::from_wav(MECH_BACKSPACE),
            },
        }
    }

    fn pick(
        &self,
        kind: TypeSoundKind,
        rng: &mut XorShift64,
        last_key: &mut Option<usize>,
    ) -> Option<&DecodedClip> {
        match kind {
            TypeSoundKind::Key => {
                let idx = pick_variant(self.keys.len(), *last_key, rng)?;
                *last_key = Some(idx);
                self.keys.get(idx)
            }
            TypeSoundKind::Space => self.space.as_ref().or_else(|| self.keys.first()),
            TypeSoundKind::Enter => self.enter.as_ref().or_else(|| self.keys.first()),
            TypeSoundKind::Backspace => self.backspace.as_ref().or_else(|| self.keys.first()),
        }
    }
}

/// Zero-allocation `rodio::Source` over a shared mono `Arc<[f32]>` buffer with polyphony tracking.
struct PcmSource {
    samples: Arc<[f32]>,
    pos: usize,
    sample_rate: u32,
    active_voices: Arc<AtomicUsize>,
}

impl PcmSource {
    fn new(clip: &DecodedClip, active_voices: Arc<AtomicUsize>) -> Self {
        active_voices.fetch_add(1, Ordering::Relaxed);
        Self {
            samples: Arc::clone(&clip.samples),
            pos: 0,
            sample_rate: clip.sample_rate,
            active_voices,
        }
    }
}

impl Drop for PcmSource {
    fn drop(&mut self) {
        self.active_voices.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Iterator for PcmSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let sample = *self.samples.get(self.pos)?;
        self.pos += 1;
        Some(sample)
    }
}

impl Source for PcmSource {
    fn current_frame_len(&self) -> Option<usize> {
        Some(self.samples.len().saturating_sub(self.pos))
    }

    fn channels(&self) -> u16 {
        1
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        if self.sample_rate == 0 {
            return None;
        }
        Some(Duration::from_secs_f64(
            self.samples.len() as f64 / f64::from(self.sample_rate),
        ))
    }
}

struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Returns a value in `[0.0, 1.0)`.
    fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32)
    }
}

/// Picks a random index in `0..len` that avoids repeating `last` whenever `len > 1`.
fn pick_variant(len: usize, last: Option<usize>, rng: &mut XorShift64) -> Option<usize> {
    if len == 0 {
        return None;
    }
    if len == 1 {
        return Some(0);
    }
    let idx = (rng.next_u64() as usize) % len;
    if Some(idx) == last {
        Some((idx + 1) % len)
    } else {
        Some(idx)
    }
}

#[cfg(not(test))]
fn audio_thread_loop(rx: mpsc::Receiver<SoundCmd>) {
    let mut bank_cache: Option<(SoundProfile, ProfileBank)> = None;
    let mut output: Option<(OutputStream, OutputStreamHandle)> = None;
    let mut last_open_error: Option<Instant> = None;
    let mut logged_error = false;
    let mut last_key_variant: Option<usize> = None;
    let mut rng = XorShift64::new(0xD1A4_A500_1234_5678);
    let active_voices = Arc::new(AtomicUsize::new(0));

    loop {
        let cmd = if output.is_some() {
            match rx.recv_timeout(IDLE_RELEASE_TIMEOUT) {
                Ok(cmd) => cmd,
                Err(RecvTimeoutError::Timeout) => {
                    // Release the OS audio stream after a quiet period to save power.
                    output = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(cmd) => cmd,
                Err(_) => break,
            }
        };

        match cmd {
            SoundCmd::Preload(profile) => {
                if bank_cache.as_ref().is_none_or(|(p, _)| *p != profile) {
                    bank_cache = Some((profile, ProfileBank::load(profile)));
                }
            }
            SoundCmd::Play {
                kind,
                profile,
                volume,
                ..
            } => {
                if active_voices.load(Ordering::Relaxed) >= MAX_POLYPHONY {
                    continue;
                }
                if bank_cache.as_ref().is_none_or(|(p, _)| *p != profile) {
                    bank_cache = Some((profile, ProfileBank::load(profile)));
                }
                let Some((_, ref bank)) = bank_cache else {
                    continue;
                };
                let Some(clip) = bank.pick(kind, &mut rng, &mut last_key_variant) else {
                    continue;
                };

                if output.is_none() {
                    if let Some(err_at) = last_open_error
                        && err_at.elapsed() < ERROR_RETRY_BACKOFF
                    {
                        continue;
                    }
                    match OutputStream::try_default() {
                        Ok(stream) => {
                            output = Some(stream);
                            last_open_error = None;
                            logged_error = false;
                        }
                        Err(e) => {
                            last_open_error = Some(Instant::now());
                            if !logged_error {
                                eprintln!("typing sound disabled (no audio output): {e}");
                                logged_error = true;
                            }
                            continue;
                        }
                    }
                }

                let Some((_, ref handle)) = output else {
                    continue;
                };

                // Subtle pitch (0.97..1.03) and gain (0.92..1.00) jitter for organic feel.
                let pitch = 0.97 + rng.next_f32() * 0.06;
                let gain_jitter = 0.92 + rng.next_f32() * 0.08;
                let gain = perceptual_gain(volume) * gain_jitter;

                let source = PcmSource::new(clip, Arc::clone(&active_voices))
                    .speed(pitch)
                    .amplify(gain);

                if let Err(e) = handle.play_raw(source) {
                    // Device may have been unplugged or switched; drop stream so next keystroke
                    // lazily reconnects after backoff.
                    output = None;
                    last_open_error = Some(Instant::now());
                    if !logged_error {
                        eprintln!("typing sound playback failed: {e}");
                        logged_error = true;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_mechanical_wavs_decode_cleanly() {
        let bank = ProfileBank::load(SoundProfile::Mechanical);
        assert_eq!(bank.keys.len(), 4);
        assert!(bank.space.is_some());
        assert!(bank.enter.is_some());
        assert!(bank.backspace.is_some());
        for clip in &bank.keys {
            assert_eq!(clip.sample_rate, 22050);
            assert!(clip.samples.len() > 500);
        }
    }

    #[test]
    fn volume_clamps_and_snaps_to_tenths() {
        assert_eq!(clamp_volume(0.0), VOLUME_MIN);
        assert_eq!(clamp_volume(-5.0), VOLUME_MIN);
        assert_eq!(clamp_volume(2.0), VOLUME_MAX);
        assert_eq!(clamp_volume(f32::NAN), VOLUME_DEFAULT);
        assert!((clamp_volume(0.34) - 0.3).abs() < 1e-6);
        assert!((clamp_volume(0.76) - 0.8).abs() < 1e-6);
    }

    #[test]
    fn perceptual_gain_is_quadratic() {
        assert_eq!(perceptual_gain(0.0), 0.0);
        assert!((perceptual_gain(0.5) - 0.25).abs() < 1e-6);
        assert_eq!(perceptual_gain(1.0), 1.0);
    }

    #[test]
    fn debounce_blocks_within_window_and_allows_after() {
        let mut last = None;
        let t0 = Instant::now();
        assert!(allow_after_debounce(&mut last, t0, DEBOUNCE_WINDOW));
        assert!(!allow_after_debounce(
            &mut last,
            t0 + Duration::from_millis(5),
            DEBOUNCE_WINDOW
        ));
        assert!(allow_after_debounce(
            &mut last,
            t0 + Duration::from_millis(20),
            DEBOUNCE_WINDOW
        ));
    }

    #[test]
    fn round_robin_variant_picker_never_repeats_immediately() {
        let mut rng = XorShift64::new(42);
        let mut last = None;
        for _ in 0..50 {
            let f = rng.next_f32();
            assert!((0.0..1.0).contains(&f));
            let next = pick_variant(4, last, &mut rng).unwrap();
            assert_ne!(Some(next), last);
            last = Some(next);
        }
    }

    #[test]
    fn profile_id_round_trips() {
        for &profile in SoundProfile::ALL {
            assert_eq!(SoundProfile::from_id(profile.id()), Some(profile));
        }
        assert_eq!(SoundProfile::from_id("unknown"), None);
    }

    #[test]
    fn pcm_source_tracks_active_voices_and_streams_samples() {
        let bank = ProfileBank::load(SoundProfile::Mechanical);
        let mut rng = XorShift64::new(7);
        let mut last = None;
        let clip = bank.pick(TypeSoundKind::Key, &mut rng, &mut last).unwrap();
        let active = Arc::new(AtomicUsize::new(0));
        {
            let mut src = PcmSource::new(clip, Arc::clone(&active));
            assert_eq!(active.load(Ordering::Relaxed), 1);
            assert_eq!(src.channels(), 1);
            assert_eq!(src.sample_rate(), 22050);
            assert!(src.total_duration().is_some());
            assert!(src.next().is_some());
        }
        assert_eq!(active.load(Ordering::Relaxed), 0);
    }
}
