//! Images that come into a note from outside: pasted from the clipboard or dropped as files.
//! They are stored in an `assets` folder next to the note and linked by a relative path, so
//! the note and its pictures move together. No UI here.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Write as _},
    path::{Component, Path, PathBuf},
};

use chrono::{DateTime, Local};
use sha2::{Digest as _, Sha256};
use thiserror::Error;

/// The folder (inside the note's folder) the images go in.
pub const ASSETS_FOLDER: &str = "assets";
/// Bigger images are refused: they would swell the vault and its Git history.
pub const MAX_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum AttachmentError {
    #[error("the file is {0} MB; files over 20 MB are not added")]
    TooBig(u64),
    #[error("not a regular file: {0}")]
    NotAFile(PathBuf),
    #[error("the note is not inside the vault")]
    OutsideVault,
    #[error("refusing to remove file outside an assets folder: {0}")]
    NotInAssets(PathBuf),
    #[error("not an SVG file: {0}")]
    NotSvg(PathBuf),
    #[error("file changed on disk: {0}")]
    Conflict(PathBuf),
    #[error("cannot move {path} to trash: {message}")]
    Trash { path: PathBuf, message: String },
    #[error("io error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Where an attachment comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageSource {
    /// Pasted: its bytes and the file extension of its format (`png`, `jpg`, ...).
    Bytes { extension: String, bytes: Vec<u8> },
    /// Dropped or picked: a file on disk, copied into the vault.
    File(PathBuf),
}

/// An attachment that was stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    pub path: PathBuf,
    /// The link to write in the note: relative to the note's folder, characters that would
    /// break a Markdown link escaped.
    pub link: String,
    /// What to write between the brackets: the file name without its extension for a dropped
    /// image, nothing for a pasted image, or the full file name for a non-image attachment.
    pub alt: String,
    /// Whether this attachment is an image (`![alt](link)`) or a linked file (`[alt](link)`).
    pub is_image: bool,
}

fn escape_label(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '[' | ']') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

impl Stored {
    /// The Markdown for the attachment: `![alt](link)` for images, `[name](link)` for other files.
    pub fn markdown(&self) -> String {
        if self.is_image {
            format!("![{}]({})", self.alt, self.link)
        } else {
            format!("[{}]({})", escape_label(&self.alt), self.link)
        }
    }
}

/// The lowercase extension of `path` when it is one of the image kinds notes show.
pub fn image_extension(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp"
    )
    .then_some(ext)
}

/// `Pasted image 20261128-153045` for a paste at `now` (the extension is added by the caller).
pub fn pasted_name(now: DateTime<Local>) -> String {
    format!("Pasted image {}", now.format("%Y%m%d-%H%M%S"))
}

/// `Drawing 20261218-105000` for a canvas drawing saved at `now`.
pub fn drawing_name(now: DateTime<Local>) -> String {
    format!("Drawing {}", now.format("%Y%m%d-%H%M%S"))
}

/// SHA-256 digest of raw file bytes, used for conflict-checked drawing overwrites.
pub fn hash_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Escapes what would end or break a link destination (`%20` for a space), the way
/// `link::percent_decode` reads it back.
pub fn encode_link(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        match c {
            ' ' | '%' | '(' | ')' | '<' | '>' | '#' | '?' | '[' | ']' => {
                let mut buf = [0u8; 4];
                for b in c.encode_utf8(&mut buf).bytes() {
                    out.push_str(&format!("%{b:02X}"));
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// Stores `source` in the `assets` folder of `note_dir` (created when missing), which must be
/// `vault_root` or a folder inside it. A file that is already there is never touched: the new
/// one gets `name 2.png`, `name 3.png`, ... `now` names a pasted image.
pub fn store(
    vault_root: &Path,
    note_dir: &Path,
    source: &ImageSource,
    now: DateTime<Local>,
) -> Result<Stored, AttachmentError> {
    if !note_dir.starts_with(vault_root) {
        return Err(AttachmentError::OutsideVault);
    }
    let (stem, extension, alt, is_image, bytes) = match source {
        ImageSource::Bytes { extension, bytes } => (
            pasted_name(now),
            extension.to_lowercase(),
            String::new(),
            true,
            bytes.clone(),
        ),
        ImageSource::File(path) => {
            let io_err = |source| AttachmentError::Io {
                path: path.clone(),
                source,
            };
            let meta = fs::metadata(path).map_err(io_err)?;
            if !meta.is_file() {
                return Err(AttachmentError::NotAFile(path.clone()));
            }
            let size = meta.len();
            if size > MAX_BYTES {
                return Err(AttachmentError::TooBig(size.div_ceil(1024 * 1024)));
            }
            let bytes = fs::read(path).map_err(io_err)?;
            if let Some(extension) = image_extension(path) {
                let stem = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "image".to_owned());
                (stem.clone(), extension, stem, true, bytes)
            } else {
                let file_name = path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "file".to_owned());
                let extension = path
                    .extension()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let stem = if extension.is_empty() {
                    file_name.clone()
                } else {
                    path.file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| file_name.clone())
                };
                (stem, extension, file_name, false, bytes)
            }
        }
    };
    if bytes.len() as u64 > MAX_BYTES {
        return Err(AttachmentError::TooBig(
            (bytes.len() as u64).div_ceil(1024 * 1024),
        ));
    }
    let folder = note_dir.join(ASSETS_FOLDER);
    fs::create_dir_all(&folder).map_err(|source| AttachmentError::Io {
        path: folder.clone(),
        source,
    })?;
    for n in 1u32.. {
        let name = match (n, extension.is_empty()) {
            (1, true) => stem.clone(),
            (1, false) => format!("{stem}.{extension}"),
            (_, true) => format!("{stem} {n}"),
            (_, false) => format!("{stem} {n}.{extension}"),
        };
        let path = folder.join(&name);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                io::Write::write_all(&mut file, &bytes).map_err(|source| AttachmentError::Io {
                    path: path.clone(),
                    source,
                })?;
                return Ok(Stored {
                    link: format!("{ASSETS_FOLDER}/{}", encode_link(&name)),
                    alt,
                    path,
                    is_image,
                });
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(source) => return Err(AttachmentError::Io { path, source }),
        }
    }
    unreachable!("the loop only ends by returning")
}

/// Stores every one of `sources` next to the note in `note_dir` (see [`store`]), naming pasted
/// images by the current time. Each one succeeds or fails on its own, in the same order.
pub fn store_all(
    vault_root: &Path,
    note_dir: &Path,
    sources: &[ImageSource],
) -> Vec<Result<Stored, AttachmentError>> {
    let now = Local::now();
    sources
        .iter()
        .map(|source| store(vault_root, note_dir, source, now))
        .collect()
}

/// Atomically stores a new canvas SVG drawing in `note_dir/assets/` as
/// `Drawing YYYYMMDD-HHMMSS.svg` (appending ` 2`, ` 3`, ... on collision, never overwriting an
/// existing file). Writes to a temporary file first and links/renames without clobbering.
pub fn store_drawing(
    vault_root: &Path,
    note_dir: &Path,
    svg_bytes: &[u8],
    now: DateTime<Local>,
) -> Result<Stored, AttachmentError> {
    if !note_dir.starts_with(vault_root)
        || note_dir
            .strip_prefix(vault_root)
            .ok()
            .is_some_and(|rel| rel.components().any(|c| matches!(c, Component::ParentDir)))
    {
        return Err(AttachmentError::OutsideVault);
    }
    if svg_bytes.len() as u64 > MAX_BYTES {
        return Err(AttachmentError::TooBig(
            (svg_bytes.len() as u64).div_ceil(1024 * 1024),
        ));
    }
    let folder = note_dir.join(ASSETS_FOLDER);
    fs::create_dir_all(&folder).map_err(|source| AttachmentError::Io {
        path: folder.clone(),
        source,
    })?;

    let mut tmp = tempfile::Builder::new()
        .prefix(".diana-drawing-")
        .suffix(".tmp")
        .tempfile_in(&folder)
        .map_err(|source| AttachmentError::Io {
            path: folder.clone(),
            source,
        })?;
    tmp.write_all(svg_bytes)
        .and_then(|()| tmp.flush())
        .map_err(|source| AttachmentError::Io {
            path: tmp.path().to_path_buf(),
            source,
        })?;

    let stem = drawing_name(now);
    for n in 1u32.. {
        let name = if n == 1 {
            format!("{stem}.svg")
        } else {
            format!("{stem} {n}.svg")
        };
        let path = folder.join(&name);
        match tmp.persist_noclobber(&path) {
            Ok(_) => {
                return Ok(Stored {
                    link: format!("{ASSETS_FOLDER}/{}", encode_link(&name)),
                    alt: String::new(),
                    path,
                    is_image: true,
                });
            }
            Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => {
                tmp = err.file;
                continue;
            }
            Err(err) => {
                return Err(AttachmentError::Io {
                    path,
                    source: err.error,
                });
            }
        }
    }
    unreachable!("the loop only ends by returning")
}

/// Atomically stores a new canvas SVG drawing in `note_dir/assets/` using the current local time
/// (see [`store_drawing`]).
pub fn store_drawing_now(
    vault_root: &Path,
    note_dir: &Path,
    svg_bytes: &[u8],
) -> Result<Stored, AttachmentError> {
    store_drawing(vault_root, note_dir, svg_bytes, Local::now())
}

/// Atomically overwrites an existing `.svg` drawing inside a vault `assets/` folder, but only if
/// the current file on disk still matches `expected_hash`. Returns the new SHA-256 hash on
/// success, or [`AttachmentError::Conflict`] if the file changed or disappeared on disk.
pub fn overwrite_drawing_checked(
    vault_root: &Path,
    path: &Path,
    expected_hash: [u8; 32],
    svg_bytes: &[u8],
) -> Result<[u8; 32], AttachmentError> {
    if !path.starts_with(vault_root) {
        return Err(AttachmentError::OutsideVault);
    }
    let rel = path
        .strip_prefix(vault_root)
        .map_err(|_| AttachmentError::OutsideVault)?;
    if rel.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(AttachmentError::OutsideVault);
    }
    let in_assets = rel.parent().is_some_and(|p| {
        p.components().any(|c| {
            matches!(
                c,
                Component::Normal(s) if s.to_string_lossy().eq_ignore_ascii_case(ASSETS_FOLDER)
            )
        })
    });
    if !in_assets {
        return Err(AttachmentError::NotInAssets(path.to_path_buf()));
    }
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
    {
        return Err(AttachmentError::NotSvg(path.to_path_buf()));
    }
    if svg_bytes.len() as u64 > MAX_BYTES {
        return Err(AttachmentError::TooBig(
            (svg_bytes.len() as u64).div_ceil(1024 * 1024),
        ));
    }

    match fs::read(path) {
        Ok(current) if hash_bytes(&current) == expected_hash => {}
        Ok(_) => return Err(AttachmentError::Conflict(path.to_path_buf())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(AttachmentError::Conflict(path.to_path_buf()));
        }
        Err(source) => {
            return Err(AttachmentError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    }

    let parent = path
        .parent()
        .ok_or_else(|| AttachmentError::NotInAssets(path.to_path_buf()))?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".diana-drawing-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .map_err(|source| AttachmentError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    tmp.write_all(svg_bytes)
        .and_then(|()| tmp.flush())
        .map_err(|source| AttachmentError::Io {
            path: tmp.path().to_path_buf(),
            source,
        })?;
    tmp.persist(path).map_err(|err| AttachmentError::Io {
        path: path.to_path_buf(),
        source: err.error,
    })?;

    Ok(hash_bytes(svg_bytes))
}

/// An image file inside an `assets/` folder that no Markdown note in the vault references.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnusedAttachment {
    /// Absolute path on disk.
    pub path: PathBuf,
    /// Display path relative to the vault root (forward-slash separated).
    pub relative: String,
    /// Size in bytes.
    pub bytes: u64,
}

fn canonical_key(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) { s.to_lowercase() } else { s }
}

fn collect_vault_files(
    dir: &Path,
    in_assets: bool,
    notes: &mut Vec<PathBuf>,
    asset_images: &mut Vec<PathBuf>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            let child_assets = in_assets || name_str.eq_ignore_ascii_case(ASSETS_FOLDER);
            collect_vault_files(&path, child_assets, notes, asset_images);
        } else if ft.is_file() {
            if in_assets && image_extension(&path).is_some() {
                asset_images.push(path);
            } else if !in_assets
                && path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("md"))
            {
                notes.push(path);
            }
        }
    }
}

fn extract_html_attr_urls(html: &str, out: &mut Vec<String>) {
    for attr in ["src=", "href="] {
        let mut rest = html;
        while let Some(pos) = rest.find(attr) {
            rest = &rest[pos + attr.len()..];
            let trimmed = rest.trim_start();
            if let Some(quote) = trimmed.chars().next().filter(|&c| c == '"' || c == '\'') {
                let inner = &trimmed[1..];
                if let Some(end) = inner.find(quote) {
                    out.push(inner[..end].to_owned());
                    rest = &inner[end + 1..];
                } else {
                    break;
                }
            }
        }
    }
}

fn collect_referenced_files(
    vault_root: &Path,
    note_path: &Path,
    text: &str,
    referenced: &mut HashSet<String>,
) {
    let Some(note_dir) = note_path.parent() else {
        return;
    };
    let mut urls: Vec<String> = Vec::new();
    for event in pulldown_cmark::Parser::new(text) {
        match event {
            pulldown_cmark::Event::Start(
                pulldown_cmark::Tag::Image { dest_url, .. }
                | pulldown_cmark::Tag::Link { dest_url, .. },
            ) => urls.push(dest_url.into_string()),
            pulldown_cmark::Event::Html(html) | pulldown_cmark::Event::InlineHtml(html) => {
                extract_html_attr_urls(&html, &mut urls);
            }
            _ => {}
        }
    }
    for url in urls {
        if let Some(resolved) = crate::link::resolve_local_file(vault_root, note_dir, &url) {
            referenced.insert(canonical_key(&resolved));
        }
    }
}

/// Scans every `assets/` directory in `vault_root` for image files not referenced by any `.md`
/// note. `unsaved` supplies in-memory text for open notes with unsaved edits so newly pasted
/// images are never flagged as unused.
pub fn find_unused_images(
    vault_root: &Path,
    unsaved: &HashMap<PathBuf, String>,
) -> Vec<UnusedAttachment> {
    let mut notes = Vec::new();
    let mut asset_images = Vec::new();
    collect_vault_files(vault_root, false, &mut notes, &mut asset_images);
    if asset_images.is_empty() {
        return Vec::new();
    }

    let mut referenced = HashSet::new();
    for note_path in &notes {
        if let Some(text) = unsaved.get(note_path) {
            collect_referenced_files(vault_root, note_path, text, &mut referenced);
        } else if let Ok(text) = fs::read_to_string(note_path) {
            collect_referenced_files(vault_root, note_path, &text, &mut referenced);
        }
    }
    // Also scan any unsaved note whose path may not have been discovered yet.
    for (note_path, text) in unsaved {
        collect_referenced_files(vault_root, note_path, text, &mut referenced);
    }

    let mut unused: Vec<UnusedAttachment> = asset_images
        .into_iter()
        .filter(|path| !referenced.contains(&canonical_key(path)))
        .map(|path| {
            let relative = path
                .strip_prefix(vault_root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let bytes = fs::metadata(&path).map_or(0, |m| m.len());
            UnusedAttachment {
                path,
                relative,
                bytes,
            }
        })
        .collect();
    unused.sort_by_key(|a| a.relative.to_lowercase());
    unused
}

/// Moves `paths` into the system trash. Every path must be a regular file inside an `assets/`
/// folder under `vault_root`; anything else is refused without touching disk.
pub fn trash_attachments(vault_root: &Path, paths: &[PathBuf]) -> Result<usize, AttachmentError> {
    for path in paths {
        if !path.starts_with(vault_root) {
            return Err(AttachmentError::OutsideVault);
        }
        let in_assets = path
            .strip_prefix(vault_root)
            .ok()
            .and_then(Path::parent)
            .is_some_and(|p| {
                p.components().any(|c| {
                    matches!(
                        c,
                        std::path::Component::Normal(s)
                            if s.to_string_lossy().eq_ignore_ascii_case(ASSETS_FOLDER)
                    )
                })
            });
        if !in_assets {
            return Err(AttachmentError::NotInAssets(path.clone()));
        }
        let meta = fs::metadata(path).map_err(|source| AttachmentError::Io {
            path: path.clone(),
            source,
        })?;
        if !meta.is_file() {
            return Err(AttachmentError::NotAFile(path.clone()));
        }
    }
    let mut removed = 0usize;
    for path in paths {
        trash::delete(path).map_err(|e| AttachmentError::Trash {
            path: path.clone(),
            message: e.to_string(),
        })?;
        removed += 1;
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn at() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 11, 28, 15, 30, 45).unwrap()
    }

    #[test]
    fn only_image_files_are_images() {
        assert_eq!(
            image_extension(Path::new("a/B.PNG")).as_deref(),
            Some("png")
        );
        assert_eq!(
            image_extension(Path::new("x.jpeg")).as_deref(),
            Some("jpeg")
        );
        assert_eq!(image_extension(Path::new("x.svg")).as_deref(), Some("svg"));
        assert_eq!(image_extension(Path::new("x.pdf")), None);
        assert_eq!(image_extension(Path::new("png")), None);
    }

    #[test]
    fn links_escape_what_breaks_them_and_read_back() {
        assert_eq!(encode_link("my pic (1).png"), "my%20pic%20%281%29.png");
        assert_eq!(encode_link("a#b?c%d.png"), "a%23b%3Fc%25d.png");
        assert_eq!(encode_link("图 1.png"), "图%201.png");
        for name in ["my pic (1).png", "a#b?c%d.png", "图 1.png", "plain.png"] {
            assert_eq!(crate::link::percent_decode(&encode_link(name)), name);
        }
    }

    #[test]
    fn a_pasted_image_is_named_by_time_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let pasted = ImageSource::Bytes {
            extension: "PNG".to_owned(),
            bytes: vec![1, 2, 3],
        };
        let first = store(dir.path(), dir.path(), &pasted, at()).unwrap();
        assert_eq!(
            first.path,
            dir.path().join("assets/Pasted image 20261128-153045.png")
        );
        assert_eq!(first.link, "assets/Pasted%20image%2020261128-153045.png");
        assert_eq!(
            first.markdown(),
            "![](assets/Pasted%20image%2020261128-153045.png)"
        );
        assert_eq!(fs::read(&first.path).unwrap(), [1, 2, 3]);
        // the same second again: a number is added and the first one is kept
        let again = ImageSource::Bytes {
            extension: "png".to_owned(),
            bytes: vec![9],
        };
        let second = store(dir.path(), dir.path(), &again, at()).unwrap();
        assert_eq!(
            second.path,
            dir.path().join("assets/Pasted image 20261128-153045 2.png")
        );
        assert_eq!(fs::read(&first.path).unwrap(), [1, 2, 3]);
        assert_eq!(fs::read(&second.path).unwrap(), [9]);
    }

    #[test]
    fn a_dropped_file_is_copied_with_its_name_into_the_notes_folder() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let sub = dir.path().join("Work");
        fs::create_dir(&sub).unwrap();
        let picture = outside.path().join("my pic.JPG");
        fs::write(&picture, b"jpeg").unwrap();
        let stored = store(dir.path(), &sub, &ImageSource::File(picture.clone()), at()).unwrap();
        assert_eq!(stored.path, sub.join("assets").join("my pic.jpg"));
        assert_eq!(stored.markdown(), "![my pic](assets/my%20pic.jpg)");
        assert_eq!(fs::read(&stored.path).unwrap(), b"jpeg");
        assert!(picture.exists(), "the original stays where it was");
        // the same file twice: the second copy gets a number
        let twice = store(dir.path(), &sub, &ImageSource::File(picture), at()).unwrap();
        assert!(twice.path.ends_with("my pic 2.jpg"));
    }

    #[test]
    fn non_image_files_are_stored_as_attachment_links_and_invalid_ones_refused() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let doc = other.path().join("my report.pdf");
        fs::write(&doc, b"pdf").unwrap();
        let stored = store(dir.path(), dir.path(), &ImageSource::File(doc), at()).unwrap();
        assert!(!stored.is_image);
        assert_eq!(stored.path, dir.path().join("assets").join("my report.pdf"));
        assert_eq!(stored.markdown(), "[my report.pdf](assets/my%20report.pdf)");

        let subdir = other.path().join("folder");
        fs::create_dir(&subdir).unwrap();
        assert!(matches!(
            store(dir.path(), dir.path(), &ImageSource::File(subdir), at()),
            Err(AttachmentError::NotAFile(_))
        ));
        let huge = ImageSource::Bytes {
            extension: "png".to_owned(),
            bytes: vec![0; MAX_BYTES as usize + 1],
        };
        assert!(matches!(
            store(dir.path(), dir.path(), &huge, at()),
            Err(AttachmentError::TooBig(21))
        ));
        let pasted = ImageSource::Bytes {
            extension: "png".to_owned(),
            bytes: vec![1],
        };
        assert!(matches!(
            store(dir.path(), other.path(), &pasted, at()),
            Err(AttachmentError::OutsideVault)
        ));
        assert!(!other.path().join("assets").exists());
    }

    #[test]
    fn find_unused_images_respects_markdown_html_and_unsaved_references() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::create_dir_all(root.join("sub/assets")).unwrap();
        fs::create_dir_all(root.join(".git/assets")).unwrap();

        let used_md = root.join("assets/used pic.png");
        let used_html = root.join("assets/html.jpg");
        let used_unsaved = root.join("assets/pasted.webp");
        let unused_top = root.join("assets/orphan.png");
        let unused_sub = root.join("sub/assets/old.gif");
        let ignored_git = root.join(".git/assets/hidden.png");
        let non_assets = root.join("cover.png");

        for p in [
            &used_md,
            &used_html,
            &used_unsaved,
            &unused_top,
            &unused_sub,
            &ignored_git,
            &non_assets,
        ] {
            fs::write(p, b"img").unwrap();
        }
        fs::write(
            root.join("a.md"),
            "![pic](assets/used%20pic.png)\n<img src=\"assets/html.jpg\">\n",
        )
        .unwrap();
        let unsaved_note = root.join("b.md");
        fs::write(&unsaved_note, "old disk text").unwrap();
        let mut unsaved = HashMap::new();
        unsaved.insert(unsaved_note, "![](assets/pasted.webp)".to_owned());

        let found = find_unused_images(root, &unsaved);
        let rels: Vec<&str> = found.iter().map(|u| u.relative.as_str()).collect();
        assert_eq!(rels, ["assets/orphan.png", "sub/assets/old.gif"]);

        // Safety checks on trash_attachments
        assert!(matches!(
            trash_attachments(root, &[non_assets]),
            Err(AttachmentError::NotInAssets(_))
        ));
    }

    #[test]
    fn store_drawing_uses_timestamp_naming_never_overwrites_and_returns_image_link() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let svg1 = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><!-- v1 --></svg>";
        let svg2 = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><!-- v2 --></svg>";

        let first = store_drawing(root, root, svg1, at()).unwrap();
        assert!(first.is_image);
        assert!(first.alt.is_empty());
        assert_eq!(first.path, root.join("assets/Drawing 20261128-153045.svg"));
        assert_eq!(first.link, "assets/Drawing%2020261128-153045.svg");
        assert_eq!(
            first.markdown(),
            "![](assets/Drawing%2020261128-153045.svg)"
        );
        assert_eq!(fs::read(&first.path).unwrap(), svg1);

        let second = store_drawing(root, root, svg2, at()).unwrap();
        assert_eq!(
            second.path,
            root.join("assets/Drawing 20261128-153045 2.svg")
        );
        assert_eq!(fs::read(&first.path).unwrap(), svg1);
        assert_eq!(fs::read(&second.path).unwrap(), svg2);

        // Outside vault is refused
        let outside = tempfile::tempdir().unwrap();
        assert!(matches!(
            store_drawing(root, outside.path(), svg1, at()),
            Err(AttachmentError::OutsideVault)
        ));
    }

    #[test]
    fn overwrite_drawing_checked_enforces_hash_and_location_safety() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let svg_v1 = b"<svg><!-- v1 --></svg>";
        let svg_v2 = b"<svg><!-- v2 --></svg>";
        let svg_v3 = b"<svg><!-- v3 --></svg>";

        let stored = store_drawing(root, root, svg_v1, at()).unwrap();
        let h1 = hash_bytes(svg_v1);
        let h2 = overwrite_drawing_checked(root, &stored.path, h1, svg_v2).unwrap();
        assert_eq!(h2, hash_bytes(svg_v2));
        assert_eq!(fs::read(&stored.path).unwrap(), svg_v2);

        // Stale hash is refused without modifying disk
        assert!(matches!(
            overwrite_drawing_checked(root, &stored.path, h1, svg_v3),
            Err(AttachmentError::Conflict(_))
        ));
        assert_eq!(fs::read(&stored.path).unwrap(), svg_v2);

        // Missing file returns Conflict
        let missing = root.join("assets/missing.svg");
        assert!(matches!(
            overwrite_drawing_checked(root, &missing, h2, svg_v3),
            Err(AttachmentError::Conflict(_))
        ));

        // File outside assets/ is refused
        let outside_assets = root.join("root.svg");
        fs::write(&outside_assets, svg_v1).unwrap();
        assert!(matches!(
            overwrite_drawing_checked(root, &outside_assets, h1, svg_v2),
            Err(AttachmentError::NotInAssets(_))
        ));

        // Non-SVG inside assets/ is refused
        let png = root.join("assets/pic.png");
        fs::write(&png, b"png").unwrap();
        assert!(matches!(
            overwrite_drawing_checked(root, &png, hash_bytes(b"png"), svg_v2),
            Err(AttachmentError::NotSvg(_))
        ));

        // Outside vault is refused
        let outside = tempfile::tempdir().unwrap();
        let outside_svg = outside.path().join("assets/a.svg");
        fs::create_dir_all(outside_svg.parent().unwrap()).unwrap();
        fs::write(&outside_svg, svg_v1).unwrap();
        assert!(matches!(
            overwrite_drawing_checked(root, &outside_svg, h1, svg_v2),
            Err(AttachmentError::OutsideVault)
        ));
    }
}
