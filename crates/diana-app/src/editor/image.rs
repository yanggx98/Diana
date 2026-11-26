//! Local images in notes: where an address points, how big the picture is drawn, and what is
//! known about each image so far.
//!
//! Only files on disk are ever loaded; the editor never touches the network.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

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
    },
    /// Not a local file, missing, unreadable or not an image.
    Failed,
}

/// The images of the open note, by the address written in the note.
#[derive(Default)]
pub struct ImageStore {
    /// The folder relative addresses are resolved against (the note's folder).
    pub base_dir: Option<PathBuf>,
    states: HashMap<String, ImageState>,
    /// Bumped whenever a state changes, so layouts built from older states are redone.
    pub revision: u64,
}

impl ImageStore {
    pub fn get(&self, source: &str) -> Option<&ImageState> {
        self.states.get(source)
    }

    /// Records the state of an image; returns whether it changed anything.
    pub fn set(&mut self, source: &str, state: ImageState) -> bool {
        let same = match (self.states.get(source), &state) {
            (Some(ImageState::Loading), ImageState::Loading)
            | (Some(ImageState::Failed), ImageState::Failed) => true,
            (Some(ImageState::Ready { data: a, .. }), ImageState::Ready { data: b, .. }) => {
                Arc::ptr_eq(a, b)
            }
            _ => false,
        };
        if !same {
            self.states.insert(source.to_owned(), state);
            self.revision += 1;
        }
        !same
    }

    /// Forgets everything (the folder changed or the note was reloaded).
    pub fn clear(&mut self) {
        if !self.states.is_empty() {
            self.states.clear();
            self.revision += 1;
        }
    }
}

/// The file a note's image address points to, or `None` when it is not a local file: web and
/// other URL addresses, `data:` addresses and empty ones. Percent escapes (`%20`) are decoded;
/// relative paths are joined to `base`.
pub fn resolve(base: &Path, source: &str) -> Option<PathBuf> {
    let source = source.trim();
    if source.is_empty() || has_scheme(source) {
        return None;
    }
    let path = PathBuf::from(percent_decode(source));
    Some(if path.is_absolute() {
        path
    } else {
        base.join(path)
    })
}

/// Whether the address starts with a URL scheme (`http:`, `data:`, ...). A single letter
/// before the colon is a Windows drive, not a scheme.
fn has_scheme(source: &str) -> bool {
    let Some((scheme, _)) = source.split_once(':') else {
        return false;
    };
    scheme.len() > 1
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(byte) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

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
