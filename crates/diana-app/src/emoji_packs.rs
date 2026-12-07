//! Downloadable emoji image packs: catalog, background downloader, local cache and active
//! selection. When no pack is active (or an emoji is missing from it), callers fall back to the
//! system font.

use std::{
    cell::RefCell,
    collections::{HashMap, hash_map::DefaultHasher},
    fs,
    hash::{Hash, Hasher},
    io::Read,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use diana_core::{
    EmojiPack, emoji,
    emoji_pack::{noto_codepoints, twemoji_codepoints},
};
use gpui::{App, Global, Image, ImageFormat, ImageSource, RenderImage, SvgSize};

/// Minimum/maximum physical pixel size accepted when rasterizing or resizing emoji assets.
const MIN_RASTER_PX: u32 = 16;
const MAX_RASTER_PX: u32 = 256;

use crate::config::{self, Config};

/// Metadata for a downloadable emoji pack.
#[derive(Clone, Copy, Debug)]
pub struct PackInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub license: &'static str,
    pub description: &'static str,
}

/// Built-in catalog of downloadable emoji packs.
pub const PACKS: &[PackInfo] = &[
    PackInfo {
        id: "fluent-3d",
        name: "Microsoft Fluent (3D)",
        license: "MIT",
        description: "Microsoft Fluent 3D glossy emoji (PNG)",
    },
    PackInfo {
        id: "fluent-color",
        name: "Microsoft Fluent (Color)",
        license: "MIT",
        description: "Microsoft Fluent color vector emoji (SVG)",
    },
    PackInfo {
        id: "fluent-flat",
        name: "Microsoft Fluent (Flat)",
        license: "MIT",
        description: "Microsoft Fluent flat vector emoji (SVG)",
    },
    PackInfo {
        id: "noto",
        name: "Google Noto Emoji",
        license: "Apache-2.0",
        description: "Google's color emoji set (128px PNG)",
    },
    PackInfo {
        id: "blobmoji",
        name: "Google Blob (Blobmoji)",
        license: "Apache-2.0",
        description: "Classic Google Blob emoji style (SVG)",
    },
    PackInfo {
        id: "twemoji",
        name: "Twemoji",
        license: "CC-BY 4.0",
        description: "Twitter's flat color emoji set (SVG)",
    },
];

/// Download progress or error state for one pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadState {
    Downloading { done: usize, total: usize },
    Failed(String),
}

struct ActiveDownload {
    state: DownloadState,
    cancel: Arc<AtomicBool>,
}

type EmojiImageCache = HashMap<(String, u32), Option<Arc<RenderImage>>>;

/// Global state for the active emoji pack, decoded image cache, and in-flight downloads.
pub struct EmojiPackState {
    active_id: Option<String>,
    active_pack: Option<Arc<EmojiPack>>,
    images: RefCell<EmojiImageCache>,
    downloads: HashMap<&'static str, ActiveDownload>,
}

impl Global for EmojiPackState {}

impl Default for EmojiPackState {
    fn default() -> Self {
        Self {
            active_id: None,
            active_pack: None,
            images: RefCell::new(HashMap::new()),
            downloads: HashMap::new(),
        }
    }
}

/// Directory where downloaded packs are stored: `<install root>/emoji` (falling back to
/// `<data_local_dir>/Diana/emoji` only if the executable path cannot be determined).
pub fn emoji_dir() -> Option<PathBuf> {
    config::install_root().map(|d| d.join("emoji")).or_else(|| {
        dirs::data_local_dir()
            .or_else(dirs::config_dir)
            .map(|d| d.join("Diana").join("emoji"))
    })
}

fn pack_path(id: &str) -> Option<PathBuf> {
    emoji_dir().map(|d| d.join(format!("{id}.pack")))
}

fn part_path(id: &str) -> Option<PathBuf> {
    emoji_dir().map(|d| d.join(format!("{id}.pack.part")))
}

/// Whether `id` is downloaded on disk.
pub fn is_installed(id: &str) -> bool {
    pack_path(id).is_some_and(|p| p.is_file())
}

/// Loads the saved emoji pack selection into the global state.
pub fn init(cx: &mut App) {
    let saved = Config::load().emoji_pack;
    let mut state = EmojiPackState::default();
    if let Some(id) = saved
        && let Some(path) = pack_path(&id)
        && let Ok(pack) = EmojiPack::open(&path)
    {
        state.active_id = Some(id);
        state.active_pack = Some(Arc::new(pack));
    }
    cx.set_global(state);
}

/// The currently selected pack ID, or `None` when using the system font.
pub fn active_id(cx: &App) -> Option<&str> {
    cx.try_global::<EmojiPackState>()
        .and_then(|s| s.active_id.as_deref())
}

/// Current download state for `id`, if downloading or failed.
pub fn download_state(id: &str, cx: &App) -> Option<DownloadState> {
    cx.try_global::<EmojiPackState>()
        .and_then(|s| s.downloads.get(id))
        .map(|d| d.state.clone())
}

/// Whether the currently active pack has an image for `emoji`.
pub fn pack_contains(emoji_str: &str, cx: &App) -> bool {
    cx.try_global::<EmojiPackState>()
        .and_then(|s| s.active_pack.as_ref())
        .is_some_and(|p| p.contains(emoji_str))
}

/// Non-zero hash identifying the active emoji pack (`0` when using the system font).
///
/// Used by the editor layout cache so switching packs invalidates shaped lines immediately.
pub fn active_pack_key(cx: &App) -> u64 {
    let Some(id) = active_id(cx) else {
        return 0;
    };
    let mut h = DefaultHasher::new();
    id.hash(&mut h);
    h.finish().max(1)
}

/// Computes the exact physical pixel target for an emoji drawn at `logical_size` px on a display
/// with `scale_factor`.
fn target_physical_px(logical_size: f32, scale_factor: f32) -> u32 {
    (logical_size * scale_factor.max(1.0))
        .round()
        .clamp(MIN_RASTER_PX as f32, MAX_RASTER_PX as f32) as u32
}

/// Resizes PNG bytes to `target_px × target_px` using Lanczos3 when the source image is larger
/// than the destination, avoiding GPUI's non-mipmapped bilinear downsampling aliasing.
fn resize_png_for_display(bytes: Vec<u8>, target_px: u32) -> Vec<u8> {
    let Ok(img) = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png) else {
        return bytes;
    };
    let (w, h) = (img.width(), img.height());
    if w <= target_px && h <= target_px {
        return bytes;
    }
    let scale = (target_px as f32 / w.max(h) as f32).min(1.0);
    let new_w = ((w as f32 * scale).round() as u32).max(1);
    let new_h = ((h as f32 * scale).round() as u32).max(1);
    let resized = img.resize_exact(new_w, new_h, image::imageops::FilterType::Lanczos3);
    let mut out = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut out);
    if resized
        .write_to(&mut cursor, image::ImageFormat::Png)
        .is_ok()
    {
        out
    } else {
        bytes
    }
}

/// Returns the cached `Arc<RenderImage>` for `emoji` rasterized/resized to match its exact
/// on-screen physical pixel size (`logical_size * scale_factor`), avoiding GPU downsampling
/// aliasing while staying crisp on HiDPI displays.
pub fn render_image_for_size(
    emoji_str: &str,
    logical_size: f32,
    scale_factor: f32,
    cx: &App,
) -> Option<Arc<RenderImage>> {
    let state = cx.try_global::<EmojiPackState>()?;
    let pack = state.active_pack.as_ref()?;
    let target_px = target_physical_px(logical_size, scale_factor);
    let key = (emoji_str.to_owned(), target_px);
    if let Some(cached) = state.images.borrow().get(&key) {
        return cached.clone();
    }
    let svg = cx.svg_renderer();
    let loaded = pack.get(emoji_str).and_then(|bytes| {
        if bytes.starts_with(b"\x89PNG") {
            let fitted = resize_png_for_display(bytes, target_px);
            Image::from_bytes(ImageFormat::Png, fitted)
                .to_image_data(svg)
                .ok()
        } else {
            let parsed = svg.parse_svg(&bytes).ok()?;
            let dim = target_px as i32;
            svg.render_parsed(
                &parsed,
                SvgSize::ExactSize(gpui::size(dim.into(), dim.into())),
            )
            .ok()
        }
    });
    state.images.borrow_mut().insert(key, loaded.clone());
    loaded
}

/// Returns the cached `ImageSource` for `emoji` at `logical_size` × `scale_factor`, or `None` to
/// fall back to the system font.
pub fn image_for_size(
    emoji_str: &str,
    logical_size: f32,
    scale_factor: f32,
    cx: &App,
) -> Option<ImageSource> {
    render_image_for_size(emoji_str, logical_size, scale_factor, cx).map(ImageSource::Render)
}

/// Switches the active emoji source (`None` for the system font) and persists it.
pub fn select(id: Option<&str>, cx: &mut App) {
    let pack = id.and_then(|id| {
        let path = pack_path(id)?;
        EmojiPack::open(&path).ok().map(Arc::new)
    });
    let effective_id = pack.as_ref().and(id).map(str::to_owned);

    {
        let state = cx.default_global::<EmojiPackState>();
        state.active_id = effective_id.clone();
        state.active_pack = pack;
        state.images.borrow_mut().clear();
    }
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.emoji_pack = effective_id;
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save emoji pack selection: {e}");
        }
    }
    cx.refresh_windows();
}

/// Removes an installed pack from disk; if it was active, falls back to the system font.
pub fn remove(id: &str, cx: &mut App) {
    if let Some(path) = pack_path(id) {
        let _ = fs::remove_file(path);
    }
    if let Some(part) = part_path(id) {
        let _ = fs::remove_file(part);
    }
    if active_id(cx) == Some(id) {
        select(None, cx);
    } else {
        cx.refresh_windows();
    }
}

/// Cancels an in-progress download for `id`.
pub fn cancel_download(id: &str, cx: &mut App) {
    if cx.has_global::<EmojiPackState>()
        && let Some(active) = cx.global_mut::<EmojiPackState>().downloads.get(id)
    {
        active.cancel.store(true, Ordering::Relaxed);
    }
    cx.refresh_windows();
}

/// Starts downloading `id` in the background and selects it once finished.
pub fn start_download(id: &'static str, cx: &mut App) {
    let (Some(pack_file), Some(part_file)) = (pack_path(id), part_path(id)) else {
        return;
    };
    let emojis: Vec<String> = emoji::groups()
        .into_iter()
        .flat_map(|(_, list)| list)
        .map(|e| e.as_str().to_owned())
        .collect();
    let total = emojis.len();
    let cancel = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicBool::new(false));

    {
        let state = cx.default_global::<EmojiPackState>();
        if matches!(
            state.downloads.get(id).map(|d| &d.state),
            Some(DownloadState::Downloading { .. })
        ) {
            return;
        }
        state.downloads.insert(
            id,
            ActiveDownload {
                state: DownloadState::Downloading { done: 0, total },
                cancel: cancel.clone(),
            },
        );
    }
    cx.refresh_windows();

    let bg_done = done.clone();
    let bg_cancel = cancel.clone();
    let bg_finished = finished.clone();
    let task = cx.background_executor().spawn(async move {
        let res = download_worker(id, &emojis, &part_file, &pack_file, &bg_done, &bg_cancel);
        bg_finished.store(true, Ordering::Relaxed);
        res
    });

    cx.spawn(async move |cx| {
        while !finished.load(Ordering::Relaxed) {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let count = done.load(Ordering::Relaxed);
            cx.update(|cx| {
                if let Some(entry) = cx.default_global::<EmojiPackState>().downloads.get_mut(id) {
                    entry.state = DownloadState::Downloading { done: count, total };
                    cx.refresh_windows();
                }
            });
        }
        let outcome = task.await;
        cx.update(|cx| match outcome {
            Ok(true) => {
                cx.default_global::<EmojiPackState>().downloads.remove(id);
                select(Some(id), cx);
            }
            Ok(false) => {
                cx.default_global::<EmojiPackState>().downloads.remove(id);
                cx.refresh_windows();
            }
            Err(err) => {
                cx.default_global::<EmojiPackState>().downloads.insert(
                    id,
                    ActiveDownload {
                        state: DownloadState::Failed(err),
                        cancel: Arc::new(AtomicBool::new(false)),
                    },
                );
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

fn upstream_url(pack_id: &str, emoji: &str) -> Option<String> {
    match pack_id {
        "fluent-3d" => Some(format!(
            "https://cdn.jsdelivr.net/gh/shuding/fluentui-emoji-unicode@latest/assets/{}_3d.png",
            twemoji_codepoints(emoji)
        )),
        "fluent-color" => Some(format!(
            "https://cdn.jsdelivr.net/gh/shuding/fluentui-emoji-unicode@latest/assets/{}_color.svg",
            twemoji_codepoints(emoji)
        )),
        "fluent-flat" => Some(format!(
            "https://cdn.jsdelivr.net/gh/shuding/fluentui-emoji-unicode@latest/assets/{}_flat.svg",
            twemoji_codepoints(emoji)
        )),
        "noto" => Some(format!(
            "https://fonts.gstatic.com/s/e/notoemoji/latest/{}/128.png",
            noto_codepoints(emoji)
        )),
        "blobmoji" => Some(format!(
            "https://cdn.jsdelivr.net/gh/C1710/blobmoji@main/svg/emoji_u{}.svg",
            noto_codepoints(emoji)
        )),
        "twemoji" => Some(format!(
            "https://cdn.jsdelivr.net/gh/jdecked/twemoji@latest/assets/svg/{}.svg",
            twemoji_codepoints(emoji)
        )),
        _ => None,
    }
}

fn is_valid_image(pack_id: &str, buf: &[u8]) -> bool {
    if matches!(
        pack_id,
        "fluent-color" | "fluent-flat" | "blobmoji" | "twemoji"
    ) {
        std::str::from_utf8(buf).is_ok_and(|s| s.contains("<svg"))
    } else {
        buf.starts_with(b"\x89PNG")
    }
}

fn download_worker(
    id: &str,
    emojis: &[String],
    part_file: &PathBuf,
    pack_file: &PathBuf,
    done: &AtomicUsize,
    cancel: &AtomicBool,
) -> Result<bool, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build();
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(String, Vec<u8>)>> = Mutex::new(Vec::with_capacity(emojis.len()));
    let last_err: Mutex<Option<String>> = Mutex::new(None);
    let workers = std::thread::available_parallelism().map_or(8, |n| n.get().clamp(4, 12));

    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some(emoji) = emojis.get(idx) else {
                        return;
                    };
                    if let Some(url) = upstream_url(id, emoji) {
                        match agent.get(&url).call() {
                            Ok(resp) => {
                                let mut buf = Vec::new();
                                if resp
                                    .into_reader()
                                    .take(256 * 1024)
                                    .read_to_end(&mut buf)
                                    .is_ok()
                                    && is_valid_image(id, &buf)
                                    && let Ok(mut guard) = results.lock()
                                {
                                    guard.push((emoji.clone(), buf));
                                }
                            }
                            Err(ureq::Error::Status(404, _)) => {}
                            Err(e) => {
                                if let Ok(mut err) = last_err.lock() {
                                    *err = Some(e.to_string());
                                }
                            }
                        }
                    }
                    done.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });

    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_file(part_file);
        return Ok(false);
    }

    let entries = results
        .into_inner()
        .map_err(|_| "download lock poisoned".to_owned())?;
    if entries.is_empty() {
        let _ = fs::remove_file(part_file);
        let msg = last_err
            .into_inner()
            .ok()
            .flatten()
            .unwrap_or_else(|| "no emoji images downloaded".to_owned());
        return Err(msg);
    }

    EmojiPack::write_pack(part_file, entries).map_err(|e| e.to_string())?;
    if let Err(e) = fs::rename(part_file, pack_file) {
        let _ = fs::remove_file(part_file);
        return Err(e.to_string());
    }
    Ok(true)
}
