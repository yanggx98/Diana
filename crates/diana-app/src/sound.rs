//! Typing sound effects: pre-decoded 44.1 kHz WAV playback on a dedicated background audio thread
//! with baked near-field stereo reflections, equal-power stereo panning, cadence-aware velocity
//! dynamics, rapid backspace attenuation, and layered damped key-up tails.
//!
//! When disabled (the default), no audio thread or OS audio stream is ever created. Under
//! `#[cfg(test)]` playback is a no-op so headless GUI tests never touch audio hardware.

#[cfg(not(test))]
use std::collections::VecDeque;
use std::f32::consts::FRAC_PI_4;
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
/// Extra minimum interval between consecutive rapid Backspace keystrokes so holding Backspace
/// feels crisp and damped rather than buzzing.
const RAPID_BACKSPACE_WINDOW: Duration = Duration::from_millis(32);
/// Maximum simultaneous overlapping voices to prevent clipping on held keys.
#[cfg(not(test))]
const MAX_POLYPHONY: usize = 12;
/// Release the OS audio stream after this much silence to save power on laptops.
#[cfg(not(test))]
const IDLE_RELEASE_TIMEOUT: Duration = Duration::from_secs(30);
/// Wait this long before retrying after an audio device open/play error.
#[cfg(not(test))]
const ERROR_RETRY_BACKOFF: Duration = Duration::from_secs(5);
/// Bounded channel capacity between UI thread and audio thread.
#[cfg(not(test))]
const CHANNEL_CAPACITY: usize = 16;

/// Short typing rhythm played by the Settings "Preview" button (delta ms from previous stroke).
#[cfg(not(test))]
const PREVIEW_PHRASE: &[(u64, TypeSoundKind)] = &[
    (0, TypeSoundKind::Key),
    (95, TypeSoundKind::Key),
    (80, TypeSoundKind::Key),
    (105, TypeSoundKind::Space),
    (95, TypeSoundKind::Key),
    (78, TypeSoundKind::Key),
    (130, TypeSoundKind::Enter),
];

/// Bundled `snow_thock` WAV samples (44.1 kHz, 16-bit mono PCM, CC0-1.0).
const THOCK_KEYS: &[&[u8]] = &[
    include_bytes!("../../../assets/sounds/snow_thock/key_1.wav"),
    include_bytes!("../../../assets/sounds/snow_thock/key_2.wav"),
    include_bytes!("../../../assets/sounds/snow_thock/key_3.wav"),
    include_bytes!("../../../assets/sounds/snow_thock/key_4.wav"),
    include_bytes!("../../../assets/sounds/snow_thock/key_5.wav"),
    include_bytes!("../../../assets/sounds/snow_thock/key_6.wav"),
];
const THOCK_SPACES: &[&[u8]] = &[
    include_bytes!("../../../assets/sounds/snow_thock/space_1.wav"),
    include_bytes!("../../../assets/sounds/snow_thock/space_2.wav"),
];
const THOCK_ENTERS: &[&[u8]] = &[
    include_bytes!("../../../assets/sounds/snow_thock/enter_1.wav"),
    include_bytes!("../../../assets/sounds/snow_thock/enter_2.wav"),
];
const THOCK_BACKSPACES: &[&[u8]] = &[
    include_bytes!("../../../assets/sounds/snow_thock/backspace_1.wav"),
    include_bytes!("../../../assets/sounds/snow_thock/backspace_2.wav"),
];
const THOCK_KEYUPS: &[&[u8]] = &[
    include_bytes!("../../../assets/sounds/snow_thock/keyup_1.wav"),
    include_bytes!("../../../assets/sounds/snow_thock/keyup_2.wav"),
    include_bytes!("../../../assets/sounds/snow_thock/keyup_3.wav"),
    include_bytes!("../../../assets/sounds/snow_thock/keyup_4.wav"),
];

/// Bundled `snow_crisp` WAV samples (44.1 kHz, 16-bit mono PCM, CC0-1.0).
const CRISP_KEYS: &[&[u8]] = &[
    include_bytes!("../../../assets/sounds/snow_crisp/key_1.wav"),
    include_bytes!("../../../assets/sounds/snow_crisp/key_2.wav"),
    include_bytes!("../../../assets/sounds/snow_crisp/key_3.wav"),
    include_bytes!("../../../assets/sounds/snow_crisp/key_4.wav"),
    include_bytes!("../../../assets/sounds/snow_crisp/key_5.wav"),
    include_bytes!("../../../assets/sounds/snow_crisp/key_6.wav"),
];
const CRISP_SPACES: &[&[u8]] = &[
    include_bytes!("../../../assets/sounds/snow_crisp/space_1.wav"),
    include_bytes!("../../../assets/sounds/snow_crisp/space_2.wav"),
];
const CRISP_ENTERS: &[&[u8]] = &[
    include_bytes!("../../../assets/sounds/snow_crisp/enter_1.wav"),
    include_bytes!("../../../assets/sounds/snow_crisp/enter_2.wav"),
];
const CRISP_BACKSPACES: &[&[u8]] = &[
    include_bytes!("../../../assets/sounds/snow_crisp/backspace_1.wav"),
    include_bytes!("../../../assets/sounds/snow_crisp/backspace_2.wav"),
];
const CRISP_KEYUPS: &[&[u8]] = &[
    include_bytes!("../../../assets/sounds/snow_crisp/keyup_1.wav"),
    include_bytes!("../../../assets/sounds/snow_crisp/keyup_2.wav"),
    include_bytes!("../../../assets/sounds/snow_crisp/keyup_3.wav"),
    include_bytes!("../../../assets/sounds/snow_crisp/keyup_4.wav"),
];

/// Available typing sound profiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SoundProfile {
    /// Deep, muffled ultra-thock snow crunch (warm matte PBT + compressed dry snow).
    #[default]
    SnowThock,
    /// Real dry-snow crunch ASMR derived from crisp footsteps in fresh snow.
    SnowCrisp,
}

impl SoundProfile {
    pub const ALL: &'static [Self] = &[Self::SnowThock, Self::SnowCrisp];

    pub const fn id(self) -> &'static str {
        match self {
            Self::SnowThock => "snow_thock",
            Self::SnowCrisp => "snow_crisp",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|p| p.id() == id)
    }

    /// Near-field desk reflection parameters `(early_reflection_gain, lowpass_hz)` baked once on
    /// bank load so every keystroke carries subtle natural room air without per-stroke DSP cost.
    const fn room_params(self) -> (f32, f32) {
        match self {
            Self::SnowThock => (0.038, 1450.0),
            Self::SnowCrisp => (0.042, 1750.0),
        }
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

/// Plays a single preview sound regardless of the session mute flag (used when stepping volume,
/// enabling sounds, or unmuting).
pub fn play_preview(profile: SoundProfile, volume: f32, kind: TypeSoundKind) {
    send_cmd(SoundCmd::Play {
        kind,
        profile,
        volume,
        bypass_debounce: true,
    });
}

/// Plays a short rhythmic typing phrase (`Key × 3 → Space → Key × 2 → Enter`) on the background
/// audio thread so Settings users immediately hear real typing cadence and big-key balance.
pub fn play_preview_phrase(profile: SoundProfile, volume: f32) {
    send_cmd(SoundCmd::PreviewPhrase { profile, volume });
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
    PreviewPhrase {
        profile: SoundProfile,
        volume: f32,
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

/// Pre-decoded interleaved stereo PCM clip `[L0, R0, L1, R1, ...]` with subtle near-field desk
/// reflections baked once at load time.
#[derive(Clone)]
struct DecodedStereoClip {
    samples: Arc<[f32]>,
    sample_rate: u32,
}

impl DecodedStereoClip {
    fn from_wav(bytes: &'static [u8], er_gain: f32, lp_hz: f32) -> Option<Self> {
        let decoder = Decoder::new_wav(Cursor::new(bytes)).ok()?;
        let sample_rate = decoder.sample_rate();
        let channels = usize::from(decoder.channels().max(1));
        let raw: Vec<f32> = decoder.convert_samples::<f32>().collect();
        if raw.is_empty() || sample_rate == 0 {
            return None;
        }
        let mono: Vec<f32> = if channels == 1 {
            raw
        } else {
            raw.chunks_exact(channels)
                .map(|frame| frame.iter().sum::<f32>() / channels as f32)
                .collect()
        };
        let stereo = bake_nearfield_room(&mono, sample_rate, er_gain, lp_hz);
        Some(Self {
            samples: Arc::from(stereo),
            sample_rate,
        })
    }

    fn frames(&self) -> usize {
        self.samples.len() / 2
    }
}

/// Adds ultra-subtle asymmetric near-field desk early reflections (2.2–5.6 ms) and outputs
/// interleaved stereo `[L, R, ...]`.
fn bake_nearfield_room(mono: &[f32], sample_rate: u32, er_gain: f32, lp_hz: f32) -> Vec<f32> {
    let sr = sample_rate as f32;
    let pad = (0.008 * sr) as usize;
    let frames = mono.len() + pad;
    let mut left = vec![0.0f32; frames];
    let mut right = vec![0.0f32; frames];
    for (i, &v) in mono.iter().enumerate() {
        left[i] = v;
        right[i] = v;
    }

    let warm = biquad_lowpass(mono, sr, lp_hz, 0.707);
    let add = |dst: &mut [f32], delay_s: f32, gain: f32| {
        let off = (delay_s * sr) as usize;
        for (i, &v) in warm.iter().enumerate() {
            if let Some(slot) = dst.get_mut(off + i) {
                *slot += v * gain;
            }
        }
    };
    add(&mut left, 0.0022, er_gain);
    add(&mut right, 0.0030, -er_gain * 0.85);
    add(&mut left, 0.0056, -er_gain * 0.30);
    add(&mut right, 0.0046, er_gain * 0.30);

    let mut interleaved = Vec::with_capacity(frames * 2);
    for (l, r) in left.into_iter().zip(right) {
        interleaved.push(l);
        interleaved.push(r);
    }
    interleaved
}

fn biquad_lowpass(input: &[f32], sample_rate: f32, cutoff_hz: f32, q: f32) -> Vec<f32> {
    let freq = cutoff_hz.clamp(20.0, sample_rate * 0.47);
    let w0 = std::f32::consts::TAU * freq / sample_rate;
    let cos_w = w0.cos();
    let alpha = w0.sin() / (2.0 * q.max(0.1));
    let a0 = 1.0 + alpha;
    let b0 = ((1.0 - cos_w) * 0.5) / a0;
    let b1 = (1.0 - cos_w) / a0;
    let b2 = b0;
    let a1 = (-2.0 * cos_w) / a0;
    let a2 = (1.0 - alpha) / a0;

    let mut out = Vec::with_capacity(input.len());
    let (mut x1, mut x2, mut y1, mut y2) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for &x0 in input {
        let y0 = b0 * x0 + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
        out.push(y0);
        x2 = x1;
        x1 = x0;
        y2 = y1;
        y1 = y0;
    }
    out
}

#[derive(Default)]
struct LastVariants {
    key: Option<usize>,
    space: Option<usize>,
    enter: Option<usize>,
    backspace: Option<usize>,
    keyup: Option<usize>,
}

struct ProfileBank {
    keys: Vec<DecodedStereoClip>,
    spaces: Vec<DecodedStereoClip>,
    enters: Vec<DecodedStereoClip>,
    backspaces: Vec<DecodedStereoClip>,
    keyups: Vec<DecodedStereoClip>,
}

impl ProfileBank {
    fn load(profile: SoundProfile) -> Self {
        let (er_gain, lp_hz) = profile.room_params();
        let decode_all = |slices: &[&'static [u8]], er: f32| -> Vec<DecodedStereoClip> {
            slices
                .iter()
                .filter_map(|&bytes| DecodedStereoClip::from_wav(bytes, er, lp_hz))
                .collect()
        };
        let (keys, spaces, enters, backspaces, keyups) = match profile {
            SoundProfile::SnowThock => (
                THOCK_KEYS,
                THOCK_SPACES,
                THOCK_ENTERS,
                THOCK_BACKSPACES,
                THOCK_KEYUPS,
            ),
            SoundProfile::SnowCrisp => (
                CRISP_KEYS,
                CRISP_SPACES,
                CRISP_ENTERS,
                CRISP_BACKSPACES,
                CRISP_KEYUPS,
            ),
        };
        Self {
            keys: decode_all(keys, er_gain),
            spaces: decode_all(spaces, er_gain),
            enters: decode_all(enters, er_gain),
            backspaces: decode_all(backspaces, er_gain),
            keyups: decode_all(keyups, er_gain * 0.6),
        }
    }

    fn pick(
        &self,
        kind: TypeSoundKind,
        rng: &mut XorShift64,
        last: &mut LastVariants,
    ) -> Option<(&DecodedStereoClip, Option<&DecodedStereoClip>)> {
        let (pool, slot) = match kind {
            TypeSoundKind::Key => (&self.keys, &mut last.key),
            TypeSoundKind::Space => (&self.spaces, &mut last.space),
            TypeSoundKind::Enter => (&self.enters, &mut last.enter),
            TypeSoundKind::Backspace => (&self.backspaces, &mut last.backspace),
        };
        let down = pick_variant(pool.len(), *slot, rng)
            .and_then(|idx| {
                *slot = Some(idx);
                pool.get(idx)
            })
            .or_else(|| self.keys.first())?;

        let up = pick_variant(self.keyups.len(), last.keyup, rng).and_then(|idx| {
            last.keyup = Some(idx);
            self.keyups.get(idx)
        });
        Some((down, up))
    }
}

/// Equal-power stereo gains `(left_gain, right_gain)` for `pan` in `-1.0..=1.0`.
fn equal_power_pan(pan: f32) -> (f32, f32) {
    let angle = (pan.clamp(-1.0, 1.0) + 1.0) * FRAC_PI_4;
    (angle.cos(), angle.sin())
}

/// Gentle soft limiter preventing harsh digital clipping during overlapping fast bursts.
fn soft_limit(sample: f32) -> f32 {
    let a = sample.abs();
    if a <= 0.88 {
        sample
    } else {
        sample.signum() * (0.88 + 0.09 * ((a - 0.88) / 0.09).tanh())
    }
}

/// Cadence-aware dynamics and stereo placement computed per keystroke.
#[derive(Clone, Copy, Debug)]
struct StrokeDynamics {
    velocity: f32,
    pan: f32,
    hold_ms: f32,
    up_velocity: f32,
}

#[derive(Default)]
struct CadenceTracker {
    last_event: Option<(Instant, TypeSoundKind)>,
    backspace_streak: u32,
    key_hand_toggle: bool,
}

impl CadenceTracker {
    /// Returns `None` when a rapid repeated Backspace falls inside [`RAPID_BACKSPACE_WINDOW`].
    fn next_stroke(
        &mut self,
        kind: TypeSoundKind,
        now: Instant,
        bypass_rapid_filter: bool,
        rng: &mut XorShift64,
    ) -> Option<StrokeDynamics> {
        let dt_ms = self
            .last_event
            .map(|(prev, _)| now.saturating_duration_since(prev).as_secs_f32() * 1000.0);
        let prev_kind = self.last_event.map(|(_, k)| k);

        if !bypass_rapid_filter
            && kind == TypeSoundKind::Backspace
            && prev_kind == Some(TypeSoundKind::Backspace)
            && dt_ms.is_some_and(|dt| dt < RAPID_BACKSPACE_WINDOW.as_secs_f32() * 1000.0)
        {
            return None;
        }

        let velocity = if kind == TypeSoundKind::Backspace {
            if prev_kind == Some(TypeSoundKind::Backspace) && dt_ms.is_some_and(|dt| dt < 75.0) {
                self.backspace_streak = self.backspace_streak.saturating_add(1);
                (0.76 - 0.07 * self.backspace_streak as f32).max(0.56) + rng.next_f32() * 0.05
            } else {
                self.backspace_streak = 0;
                0.86 + rng.next_f32() * 0.07
            }
        } else {
            self.backspace_streak = 0;
            match dt_ms {
                None => 0.96 + rng.next_f32() * 0.06,
                Some(dt) if dt >= 160.0 => 0.96 + rng.next_f32() * 0.07,
                Some(dt) if dt < 72.0 => 0.84 + rng.next_f32() * 0.08,
                Some(_) => 0.90 + rng.next_f32() * 0.09,
            }
        };

        let pan = match kind {
            TypeSoundKind::Space => (rng.next_f32() - 0.5) * 0.04,
            TypeSoundKind::Enter => 0.14 + (rng.next_f32() - 0.5) * 0.04,
            TypeSoundKind::Backspace => 0.17 + (rng.next_f32() - 0.5) * 0.04,
            TypeSoundKind::Key => {
                self.key_hand_toggle = !self.key_hand_toggle;
                let hand = if self.key_hand_toggle { -1.0 } else { 1.0 };
                (hand * (0.04 + rng.next_f32() * 0.12) + (rng.next_f32() - 0.5) * 0.05)
                    .clamp(-0.20, 0.20)
            }
        };

        let hold_ms = match kind {
            TypeSoundKind::Space | TypeSoundKind::Enter => 54.0 + rng.next_f32() * 18.0,
            TypeSoundKind::Backspace if self.backspace_streak > 0 => 32.0 + rng.next_f32() * 6.0,
            TypeSoundKind::Backspace => 40.0 + rng.next_f32() * 12.0,
            TypeSoundKind::Key => match dt_ms {
                Some(dt) if dt < 72.0 => 36.0 + rng.next_f32() * 12.0,
                _ => 46.0 + rng.next_f32() * 18.0,
            },
        };

        let up_velocity = velocity * (0.85 + rng.next_f32() * 0.24);
        self.last_event = Some((now, kind));

        Some(StrokeDynamics {
            velocity,
            pan,
            hold_ms,
            up_velocity,
        })
    }
}

/// Zero-allocation interleaved stereo `rodio::Source` that layers a keydown clip and an optional
/// delayed damped key-up clip inside one polyphony slot with equal-power stereo panning.
struct StereoKeystrokeSource {
    down: Arc<[f32]>,
    up: Option<Arc<[f32]>>,
    up_delay_frames: usize,
    total_frames: usize,
    frame: usize,
    emit_right: bool,
    sample_rate: u32,
    down_gain_l: f32,
    down_gain_r: f32,
    up_gain_l: f32,
    up_gain_r: f32,
    active_voices: Arc<AtomicUsize>,
}

impl StereoKeystrokeSource {
    fn new(
        down: &DecodedStereoClip,
        up: Option<&DecodedStereoClip>,
        base_gain: f32,
        dyn_stroke: StrokeDynamics,
        active_voices: Arc<AtomicUsize>,
    ) -> Self {
        active_voices.fetch_add(1, Ordering::Relaxed);
        let sample_rate = down.sample_rate;
        let up_delay_frames = ((dyn_stroke.hold_ms * sample_rate as f32) / 1000.0) as usize;
        let down_frames = down.frames();
        let up_frames = up.map_or(0, DecodedStereoClip::frames);
        let total_frames = if up_frames > 0 {
            down_frames.max(up_delay_frames + up_frames)
        } else {
            down_frames
        };

        let (dl, dr) = equal_power_pan(dyn_stroke.pan);
        let (ul, ur) = equal_power_pan(dyn_stroke.pan * 0.90);
        // Multiply by SQRT_2 so centered equal-power pan (cos(pi/4) = 1/sqrt(2)) keeps unity gain.
        let down_scale = base_gain * dyn_stroke.velocity * std::f32::consts::SQRT_2;
        let up_scale = base_gain * dyn_stroke.up_velocity * std::f32::consts::SQRT_2;

        Self {
            down: Arc::clone(&down.samples),
            up: up.map(|c| Arc::clone(&c.samples)),
            up_delay_frames,
            total_frames,
            frame: 0,
            emit_right: false,
            sample_rate,
            down_gain_l: dl * down_scale,
            down_gain_r: dr * down_scale,
            up_gain_l: ul * up_scale,
            up_gain_r: ur * up_scale,
            active_voices,
        }
    }
}

impl Drop for StereoKeystrokeSource {
    fn drop(&mut self) {
        self.active_voices.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Iterator for StereoKeystrokeSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.frame >= self.total_frames {
            return None;
        }
        let ch = usize::from(self.emit_right);
        let down_idx = self.frame * 2 + ch;
        let mut out = self.down.get(down_idx).copied().unwrap_or(0.0)
            * if self.emit_right {
                self.down_gain_r
            } else {
                self.down_gain_l
            };

        if let Some(ref up) = self.up
            && self.frame >= self.up_delay_frames
        {
            let up_idx = (self.frame - self.up_delay_frames) * 2 + ch;
            if let Some(&u) = up.get(up_idx) {
                out += u * if self.emit_right {
                    self.up_gain_r
                } else {
                    self.up_gain_l
                };
            }
        }

        if self.emit_right {
            self.emit_right = false;
            self.frame += 1;
        } else {
            self.emit_right = true;
        }

        Some(soft_limit(out))
    }
}

impl Source for StereoKeystrokeSource {
    fn current_frame_len(&self) -> Option<usize> {
        let remaining_frames = self.total_frames.saturating_sub(self.frame);
        let remaining_samples = remaining_frames * 2 - usize::from(self.emit_right);
        Some(remaining_samples)
    }

    fn channels(&self) -> u16 {
        2
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        if self.sample_rate == 0 {
            return None;
        }
        Some(Duration::from_secs_f64(
            self.total_frames as f64 / f64::from(self.sample_rate),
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
struct AudioState {
    bank_cache: Option<(SoundProfile, ProfileBank)>,
    output: Option<(OutputStream, OutputStreamHandle)>,
    last_open_error: Option<Instant>,
    logged_error: bool,
    last_variants: LastVariants,
    cadence: CadenceTracker,
    rng: XorShift64,
    active_voices: Arc<AtomicUsize>,
}

#[cfg(not(test))]
impl AudioState {
    fn new() -> Self {
        Self {
            bank_cache: None,
            output: None,
            last_open_error: None,
            logged_error: false,
            last_variants: LastVariants::default(),
            cadence: CadenceTracker::default(),
            rng: XorShift64::new(0xD1A4_A500_1234_5678),
            active_voices: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn ensure_bank(&mut self, profile: SoundProfile) {
        if self.bank_cache.as_ref().is_none_or(|(p, _)| *p != profile) {
            self.bank_cache = Some((profile, ProfileBank::load(profile)));
            self.last_variants = LastVariants::default();
        }
    }

    fn play_one(
        &mut self,
        kind: TypeSoundKind,
        profile: SoundProfile,
        volume: f32,
        bypass_rapid_filter: bool,
    ) {
        if self.active_voices.load(Ordering::Relaxed) >= MAX_POLYPHONY {
            return;
        }
        self.ensure_bank(profile);

        let Some(dyn_stroke) =
            self.cadence
                .next_stroke(kind, Instant::now(), bypass_rapid_filter, &mut self.rng)
        else {
            return;
        };

        let Some((_, ref bank)) = self.bank_cache else {
            return;
        };
        let Some((down, up)) = bank.pick(kind, &mut self.rng, &mut self.last_variants) else {
            return;
        };

        if self.output.is_none() {
            if let Some(err_at) = self.last_open_error
                && err_at.elapsed() < ERROR_RETRY_BACKOFF
            {
                return;
            }
            match OutputStream::try_default() {
                Ok(stream) => {
                    self.output = Some(stream);
                    self.last_open_error = None;
                    self.logged_error = false;
                }
                Err(e) => {
                    self.last_open_error = Some(Instant::now());
                    if !self.logged_error {
                        eprintln!("typing sound disabled (no audio output): {e}");
                        self.logged_error = true;
                    }
                    return;
                }
            }
        }

        let Some((_, ref handle)) = self.output else {
            return;
        };

        // Subtle pitch jitter (±2.0%) for organic feel without sounding detuned.
        let pitch = 0.98 + self.rng.next_f32() * 0.04;
        let base_gain = perceptual_gain(volume);

        let source = StereoKeystrokeSource::new(
            down,
            up,
            base_gain,
            dyn_stroke,
            Arc::clone(&self.active_voices),
        )
        .speed(pitch);

        if let Err(e) = handle.play_raw(source) {
            // Device may have been unplugged or switched; drop stream so next keystroke lazily
            // reconnects after backoff.
            self.output = None;
            self.last_open_error = Some(Instant::now());
            if !self.logged_error {
                eprintln!("typing sound playback failed: {e}");
                self.logged_error = true;
            }
        }
    }
}

#[cfg(not(test))]
fn audio_thread_loop(rx: mpsc::Receiver<SoundCmd>) {
    let mut state = AudioState::new();
    let mut preview_queue: VecDeque<(Instant, TypeSoundKind, SoundProfile, f32)> = VecDeque::new();

    loop {
        let cmd = if let Some(&(due, _, _, _)) = preview_queue.front() {
            let now = Instant::now();
            if now >= due {
                if let Some((_, kind, profile, volume)) = preview_queue.pop_front() {
                    state.play_one(kind, profile, volume, true);
                }
                continue;
            }
            match rx.recv_timeout(due.saturating_duration_since(now)) {
                Ok(cmd) => cmd,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else if state.output.is_some() {
            match rx.recv_timeout(IDLE_RELEASE_TIMEOUT) {
                Ok(cmd) => cmd,
                Err(RecvTimeoutError::Timeout) => {
                    // Release the OS audio stream after a quiet period to save power.
                    state.output = None;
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
            SoundCmd::Preload(profile) => state.ensure_bank(profile),
            SoundCmd::Play {
                kind,
                profile,
                volume,
                bypass_debounce,
            } => {
                // Real typing or direct single preview cancels any in-flight preview phrase.
                preview_queue.clear();
                state.play_one(kind, profile, volume, bypass_debounce);
            }
            SoundCmd::PreviewPhrase { profile, volume } => {
                preview_queue.clear();
                state.ensure_bank(profile);
                let mut at = Instant::now();
                for &(delta_ms, kind) in PREVIEW_PHRASE {
                    at += Duration::from_millis(delta_ms);
                    preview_queue.push_back((at, kind, profile, volume));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_snow_profiles_decode_all_variants_at_44k_stereo() {
        for &profile in SoundProfile::ALL {
            let bank = ProfileBank::load(profile);
            assert_eq!(bank.keys.len(), 6, "{profile:?} keys");
            assert_eq!(bank.spaces.len(), 2, "{profile:?} spaces");
            assert_eq!(bank.enters.len(), 2, "{profile:?} enters");
            assert_eq!(bank.backspaces.len(), 2, "{profile:?} backspaces");
            assert_eq!(bank.keyups.len(), 4, "{profile:?} keyups");
            for clip in bank
                .keys
                .iter()
                .chain(&bank.spaces)
                .chain(&bank.enters)
                .chain(&bank.backspaces)
                .chain(&bank.keyups)
            {
                assert_eq!(clip.sample_rate, 44_100);
                assert_eq!(clip.samples.len() % 2, 0);
                assert!(clip.frames() > 500);
            }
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
    fn cadence_tracker_attenuates_rapid_backspace_and_filters_buzz() {
        let mut tracker = CadenceTracker::default();
        let mut rng = XorShift64::new(99);
        let t0 = Instant::now();

        let first = tracker
            .next_stroke(TypeSoundKind::Backspace, t0, false, &mut rng)
            .expect("first backspace plays");
        // Within RAPID_BACKSPACE_WINDOW (32 ms) -> suppressed
        assert!(
            tracker
                .next_stroke(
                    TypeSoundKind::Backspace,
                    t0 + Duration::from_millis(20),
                    false,
                    &mut rng
                )
                .is_none()
        );
        // Rapid hold streak (> 32 ms, < 75 ms) -> attenuated below initial backspace
        let second = tracker
            .next_stroke(
                TypeSoundKind::Backspace,
                t0 + Duration::from_millis(45),
                false,
                &mut rng,
            )
            .expect("second backspace plays");
        let third = tracker
            .next_stroke(
                TypeSoundKind::Backspace,
                t0 + Duration::from_millis(90),
                false,
                &mut rng,
            )
            .expect("third backspace plays");
        assert!(second.velocity < first.velocity);
        assert!(third.velocity <= second.velocity + 0.05);
        // Pan stays subtly right for Backspace and centered for Space.
        assert!(first.pan > 0.10);
        let space = tracker
            .next_stroke(
                TypeSoundKind::Space,
                t0 + Duration::from_millis(300),
                false,
                &mut rng,
            )
            .unwrap();
        assert!(space.pan.abs() <= 0.05);
    }

    #[test]
    fn round_robin_variant_picker_never_repeats_immediately() {
        let mut rng = XorShift64::new(42);
        let mut last = None;
        for _ in 0..50 {
            let f = rng.next_f32();
            assert!((0.0..1.0).contains(&f));
            let next = pick_variant(6, last, &mut rng).unwrap();
            assert_ne!(Some(next), last);
            last = Some(next);
        }
    }

    #[test]
    fn profile_id_round_trips_and_unknown_falls_back() {
        for &profile in SoundProfile::ALL {
            assert_eq!(SoundProfile::from_id(profile.id()), Some(profile));
        }
        assert_eq!(SoundProfile::from_id("unknown"), None);
        // Legacy "mechanical" config value falls back cleanly to default SnowThock via unwrap_or_default.
        assert_eq!(
            SoundProfile::from_id("mechanical").unwrap_or_default(),
            SoundProfile::SnowThock
        );
    }

    #[test]
    fn stereo_source_tracks_voices_layers_keyup_and_soft_limits() {
        let bank = ProfileBank::load(SoundProfile::SnowThock);
        let mut rng = XorShift64::new(7);
        let mut last = LastVariants::default();
        let (down, up) = bank.pick(TypeSoundKind::Key, &mut rng, &mut last).unwrap();
        assert!(up.is_some());

        let active = Arc::new(AtomicUsize::new(0));
        let dyn_stroke = StrokeDynamics {
            velocity: 1.0,
            pan: 0.15,
            hold_ms: 50.0,
            up_velocity: 0.9,
        };
        {
            let mut src =
                StereoKeystrokeSource::new(down, up, 0.5, dyn_stroke, Arc::clone(&active));
            assert_eq!(active.load(Ordering::Relaxed), 1);
            assert_eq!(src.channels(), 2);
            assert_eq!(src.sample_rate(), 44_100);
            assert!(src.total_duration().is_some());
            // Layered source extends past the downstroke alone because of delayed key-up.
            let total_samples: Vec<f32> = src.by_ref().collect();
            assert!(total_samples.len() > down.samples.len());
            assert!(
                total_samples
                    .iter()
                    .all(|s| s.is_finite() && s.abs() <= 1.0)
            );
        }
        assert_eq!(active.load(Ordering::Relaxed), 0);
        assert!(soft_limit(2.5) < 1.0);
        assert!((soft_limit(0.5) - 0.5).abs() < 1e-6);
    }
}
