//! Local images in notes: where an address points, how big the picture is drawn, and what is
//! known about each image so far.
//!
//! Only files on disk are ever loaded; the editor never touches the network.

use std::{
    collections::HashMap,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use diana_core::link;
use gpui::{Pixels, RenderImage, px};

/// What is known about one image address.
#[derive(Clone)]
pub enum ImageState {
    /// Requested, not decoded yet.
    Loading,
    /// Decoded; `size` is its natural size in logical pixels.
    Ready {
        data: Arc<RenderImage>,
        size: (f32, f32),
        /// Whether this local image is an `.svg` file (may have a transparent background).
        is_svg: bool,
        /// Whether this local `.svg` contains valid Diana canvas metadata and can be edited in
        /// place.
        editable_canvas: bool,
    },
    /// Not a local file, missing, unreadable or not an image.
    Failed,
}

/// A picture that was clicked, to be shown larger: the decoded image, its natural size in
/// logical pixels and its alt text.
#[derive(Clone)]
pub struct Enlarged {
    pub data: Arc<RenderImage>,
    pub size: (f32, f32),
    pub alt: String,
    /// Whether the lightbox should draw a themed backdrop behind the image (used for transparent
    /// diagrams so light-mode lines stay legible over the dark lightbox veil).
    pub surface: bool,
}

/// The images of the open note, by the address written in the note.
#[derive(Default)]
pub struct ImageStore {
    /// The folder relative addresses are resolved against (the note's folder).
    pub base_dir: Option<PathBuf>,
    states: HashMap<String, ImageState>,
    /// Per-source load generation used to ignore stale async SVG loads after invalidation.
    generations: HashMap<String, u64>,
    next_gen: u64,
    /// Last theme brightness used to render editable Diana canvas SVGs.
    theme_dark: Option<bool>,
    /// Last global stroke feel used to render editable Diana canvas SVGs.
    stroke_feel: Option<diana_core::canvas::StrokeFeel>,
    /// Last global brush tip used to render editable Diana canvas SVGs.
    stroke_brush: Option<diana_core::canvas::StrokeBrush>,
    /// Bumped whenever a state changes, so layouts built from older states are redone.
    pub revision: u64,
}

impl ImageStore {
    pub fn get(&self, source: &str) -> Option<&ImageState> {
        self.states.get(source)
    }

    /// Whether `source` is decoded and known to be an editable Diana canvas SVG.
    pub fn editable_canvas(&self, source: &str) -> bool {
        matches!(
            self.states.get(source),
            Some(ImageState::Ready {
                editable_canvas: true,
                ..
            })
        )
    }

    /// Records the state of an image; returns whether it changed anything.
    pub fn set(&mut self, source: &str, state: ImageState) -> bool {
        let same = match (self.states.get(source), &state) {
            (Some(ImageState::Loading), ImageState::Loading)
            | (Some(ImageState::Failed), ImageState::Failed) => true,
            (
                Some(ImageState::Ready {
                    data: a,
                    is_svg: sa,
                    editable_canvas: ea,
                    ..
                }),
                ImageState::Ready {
                    data: b,
                    is_svg: sb,
                    editable_canvas: eb,
                    ..
                },
            ) => Arc::ptr_eq(a, b) && sa == sb && ea == eb,
            _ => false,
        };
        if !same {
            self.states.insert(source.to_owned(), state);
            self.revision += 1;
        }
        !same
    }

    /// Marks an SVG `source` as loading and returns a unique generation token for the async load.
    pub fn begin_svg_load(&mut self, source: &str) -> u64 {
        self.next_gen = self.next_gen.wrapping_add(1);
        let generation = self.next_gen;
        self.generations.insert(source.to_owned(), generation);
        self.set(source, ImageState::Loading);
        generation
    }

    /// Applies the result of an async SVG load if its generation token is still current.
    pub fn finish_svg_load(&mut self, source: &str, generation: u64, state: ImageState) -> bool {
        if self.generations.get(source) != Some(&generation) {
            return false;
        }
        self.set(source, state)
    }

    /// Drops any cached entry matching `target` (either a Markdown source string such as
    /// `"assets/Drawing%201.svg"` or a resolved filesystem path), returning resolved paths that
    /// should also be evicted from GPUI's asset cache.
    pub fn invalidate(&mut self, target: &Path) -> Vec<PathBuf> {
        let target_str = target.to_str();
        let resolved_target = if target.is_absolute() {
            Some(target.to_path_buf())
        } else {
            self.base_dir
                .as_deref()
                .and_then(|base| target_str.and_then(|s| resolve(base, s)))
                .or_else(|| self.base_dir.as_deref().map(|base| base.join(target)))
        };
        let mut paths = Vec::new();
        if let Some(path) = resolved_target.clone() {
            paths.push(path);
        }
        let mut keys: Vec<String> = Vec::new();
        for key in self.states.keys().chain(self.generations.keys()) {
            let matches = target_str.is_some_and(|s| key == s)
                || resolved_target.as_deref().is_some_and(|t| {
                    self.base_dir
                        .as_deref()
                        .and_then(|base| resolve(base, key))
                        .is_some_and(|resolved| same_path(&resolved, t))
                });
            if matches && !keys.iter().any(|k| k == key) {
                keys.push(key.clone());
            }
        }
        let mut changed = false;
        for key in keys {
            changed |= self.states.remove(&key).is_some();
            changed |= self.generations.remove(&key).is_some();
        }
        self.next_gen = self.next_gen.wrapping_add(1);
        if changed {
            self.revision += 1;
        }
        paths
    }

    /// Invalidates cached editable Diana canvas SVGs when the app switches between light/dark
    /// themes, global canvas stroke feel, or brush tip so embedded diagrams re-render immediately.
    pub fn sync_theme(
        &mut self,
        dark: bool,
        stroke_feel: diana_core::canvas::StrokeFeel,
        stroke_brush: diana_core::canvas::StrokeBrush,
    ) -> bool {
        if self.theme_dark == Some(dark)
            && self.stroke_feel == Some(stroke_feel)
            && self.stroke_brush == Some(stroke_brush)
        {
            return false;
        }
        let had_prev =
            self.theme_dark.is_some() || self.stroke_feel.is_some() || self.stroke_brush.is_some();
        self.theme_dark = Some(dark);
        self.stroke_feel = Some(stroke_feel);
        self.stroke_brush = Some(stroke_brush);
        if !had_prev {
            return false;
        }
        let keys: Vec<String> = self
            .states
            .iter()
            .filter(|(_, v)| {
                matches!(
                    v,
                    ImageState::Ready {
                        editable_canvas: true,
                        ..
                    }
                )
            })
            .map(|(k, _)| k.clone())
            .collect();
        if keys.is_empty() {
            return false;
        }
        for key in keys {
            self.states.remove(&key);
            self.generations.remove(&key);
        }
        self.next_gen = self.next_gen.wrapping_add(1);
        self.revision += 1;
        true
    }

    /// Forgets everything (the folder changed or the note was reloaded).
    pub fn clear(&mut self) {
        self.next_gen = self.next_gen.wrapping_add(1);
        self.generations.clear();
        if !self.states.is_empty() {
            self.states.clear();
            self.revision += 1;
        }
    }
}

/// Whether `path` has an `.svg` extension (ASCII case-insensitive).
pub fn is_svg_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(component.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn canonical_path_key(path: &Path) -> String {
    let s = normalize_path(path).to_string_lossy().replace('\\', "/");
    if cfg!(windows) { s.to_lowercase() } else { s }
}

fn same_path(a: &Path, b: &Path) -> bool {
    canonical_path_key(a) == canonical_path_key(b)
}

/// The file a note's image address points to, or `None` when it is not a local file: web and
/// other URL addresses, `data:` addresses and empty ones. Percent escapes (`%20`) are decoded;
/// relative paths are joined to `base`.
pub fn resolve(base: &Path, source: &str) -> Option<PathBuf> {
    let source = source.trim();
    if source.is_empty() || link::has_scheme(source) {
        return None;
    }
    let path = PathBuf::from(link::percent_decode(source));
    Some(if path.is_absolute() {
        path
    } else {
        base.join(path)
    })
}

/// Space kept on each side of a picture so its border, shadow and selection ring are not
/// clipped at the editor's edge.
pub const INSET: f32 = 5.0;

/// The size an image of `natural` size is drawn at: scaled down to fit both limits, never
/// scaled up, aspect ratio kept.
pub fn fit(natural: (f32, f32), max_width: Pixels, max_height: Pixels) -> (Pixels, Pixels) {
    let (w, h) = natural;
    if w <= 0.0 || h <= 0.0 {
        return (px(0.0), px(0.0));
    }
    let scale = (f32::from(max_width) / w)
        .min(f32::from(max_height) / h)
        .clamp(0.0, 1.0);
    (px(w * scale), px(h * scale))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_joins_relative_paths_and_decodes_escapes() {
        let base = Path::new("/notes");
        assert_eq!(resolve(base, "a b.png"), Some(base.join("a b.png")));
        assert_eq!(resolve(base, "a%20b.png"), Some(base.join("a b.png")));
        assert_eq!(resolve(base, "./img/x.png"), Some(base.join("./img/x.png")));
        assert_eq!(resolve(base, "../x.png"), Some(base.join("../x.png")));
        assert_eq!(resolve(base, "  x.png  "), Some(base.join("x.png")));
        assert_eq!(resolve(base, "%E4%BD%A0.png"), Some(base.join("你.png")));
        // a stray percent sign stays as it is
        assert_eq!(resolve(base, "100%.png"), Some(base.join("100%.png")));
    }

    #[test]
    fn resolve_refuses_anything_that_is_not_a_local_file() {
        let base = Path::new("/notes");
        for source in [
            "http://x/y.png",
            "https://x",
            "HTTP://X/Y.PNG",
            "data:image/png;base64,AAAA",
            "ftp://host/a.png",
            "file:///etc/passwd",
            "",
            "   ",
        ] {
            assert_eq!(resolve(base, source), None, "{source:?}");
        }
        // a Windows drive letter is a path, not a scheme
        assert!(resolve(base, "C:\\pictures\\a.png").is_some());
    }

    #[test]
    fn fit_scales_down_only() {
        let (max_w, max_h) = (px(100.0), px(50.0));
        assert_eq!(fit((40.0, 20.0), max_w, max_h), (px(40.0), px(20.0)));
        // wider than the limit: scaled by width
        assert_eq!(fit((200.0, 40.0), max_w, max_h), (px(100.0), px(20.0)));
        // taller than the limit: scaled by height
        assert_eq!(fit((40.0, 100.0), max_w, max_h), (px(20.0), px(50.0)));
        assert_eq!(fit((0.0, 10.0), max_w, max_h), (px(0.0), px(0.0)));
        assert_eq!(fit((10.0, 0.0), max_w, max_h), (px(0.0), px(0.0)));
        let (w, h) = fit((10_000.0, 10_000.0), max_w, max_h);
        assert!(w > px(0.0) && h > px(0.0));
    }

    #[test]
    fn store_counts_real_changes_only() {
        let mut store = ImageStore::default();
        assert!(store.set("a.png", ImageState::Loading));
        let revision = store.revision;
        assert!(!store.set("a.png", ImageState::Loading));
        assert_eq!(store.revision, revision);
        assert!(store.set("a.png", ImageState::Failed));
        assert!(!store.set("a.png", ImageState::Failed));
        assert!(matches!(store.get("a.png"), Some(ImageState::Failed)));
        store.clear();
        assert!(store.get("a.png").is_none());
    }
}
