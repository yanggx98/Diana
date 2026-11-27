//! Link and image addresses in notes: which are local files, and which note a link points to.

use std::path::{Component, Path, PathBuf};

/// Whether the address starts with a URL scheme (`http:`, `data:`, `mailto:`, ...). A single
/// letter before the colon is a Windows drive, not a scheme.
pub fn has_scheme(source: &str) -> bool {
    let Some((scheme, _)) = source.split_once(':') else {
        return false;
    };
    scheme.len() > 1
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Decodes `%XX` escapes (`%20` is a space). A malformed escape is kept as it is.
pub fn percent_decode(s: &str) -> String {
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

/// The path of the note a link address points to, or `None` when it is not a link to a note:
/// a web or other URL address, a bare `#heading`, or a file that is not `.md`.
///
/// `from_dir` is the folder of the note holding the link; a relative address starts there, an
/// address starting with `/` starts at the vault `root`. A `#fragment` or `?query` is dropped and
/// `%20`-style escapes are decoded. `.` and `..` are resolved by name only; an address that leads
/// out of the vault gives `None`. The note may not exist: the caller checks.
pub fn resolve_note_link(root: &Path, from_dir: &Path, address: &str) -> Option<PathBuf> {
    let address = address.trim();
    let address = address.split(['#', '?']).next().unwrap_or_default();
    if address.is_empty() || has_scheme(address) {
        return None;
    }
    let decoded = percent_decode(address);
    let from_root = decoded.starts_with(['/', '\\']);
    let relative = Path::new(decoded.trim_start_matches(['/', '\\']));
    if relative
        .extension()
        .is_none_or(|e| !e.eq_ignore_ascii_case("md"))
    {
        return None;
    }
    let mut out = if from_root { root } else { from_dir }.to_path_buf();
    for part in relative.components() {
        match part {
            Component::Normal(name) => out.push(name),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::Prefix(_) | Component::RootDir => return None,
        }
    }
    out.starts_with(root).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemes_are_told_from_drives() {
        assert!(has_scheme("https://x.y"));
        assert!(has_scheme("mailto:a@b.c"));
        assert!(!has_scheme("C:\\notes\\a.md"));
        assert!(!has_scheme("notes/a.md"));
    }

    #[test]
    fn percent_escapes_are_decoded() {
        assert_eq!(percent_decode("a%20b%E4%B8%AD"), "a b中");
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[test]
    fn note_links_resolve_relative_to_the_notes_folder() {
        let root = Path::new("/v");
        let from = Path::new("/v/Work");
        let at = |a: &str| resolve_note_link(root, from, a);
        assert_eq!(at("b.md"), Some(PathBuf::from("/v/Work/b.md")));
        assert_eq!(at("./sub/b.md"), Some(PathBuf::from("/v/Work/sub/b.md")));
        assert_eq!(at("../a.md"), Some(PathBuf::from("/v/a.md")));
        assert_eq!(at("/top.md"), Some(PathBuf::from("/v/top.md")));
        assert_eq!(
            at("My%20Note.MD#intro"),
            Some(PathBuf::from("/v/Work/My Note.MD"))
        );
        assert_eq!(at("b.md?x=1"), Some(PathBuf::from("/v/Work/b.md")));
    }

    #[test]
    fn other_addresses_are_not_note_links() {
        let root = Path::new("/v");
        let from = Path::new("/v/Work");
        for a in [
            "",
            "#heading",
            "https://x.y/a.md",
            "mailto:a@b.c",
            "pic.png",
            "folder",
            "../../out.md",
            "../../../out.md",
        ] {
            assert_eq!(resolve_note_link(root, from, a), None, "{a:?}");
        }
    }
}
