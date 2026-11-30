//! Images that come into a note from outside: pasted from the clipboard or dropped as files.
//! They are stored in an `assets` folder next to the note and linked by a relative path, so
//! the note and its pictures move together. No UI here.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local};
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
}
