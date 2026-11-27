//! Full-text search over the notes of a vault. No UI here; callers run it on a background
//! thread.

use std::{
    fs,
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};

use crate::vault::{Note, Vault, VaultError};

/// Notes bigger than this are not searched.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// The search stops after this many matches in the whole vault.
pub const MAX_MATCHES: usize = 1000;
/// How many matches of one note are kept for display (the rest are only counted).
pub const MAX_PER_NOTE: usize = 30;
/// Characters of context kept before and after a match in its snippet.
const CONTEXT_BEFORE: usize = 40;
const CONTEXT_AFTER: usize = 120;

/// One place where the query was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// Line number, counting from 1.
    pub line: usize,
    /// The match in the note's text as the editor holds it (LF line ends, no BOM), in bytes.
    pub range: Range<usize>,
    /// The line around the match, cut short with `…` when it is long.
    pub snippet: String,
    /// The match inside `snippet`, in bytes.
    pub highlight: Range<usize>,
}

/// The matches of one note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteMatches {
    pub note: Note,
    /// The first [`MAX_PER_NOTE`] matches.
    pub matches: Vec<Match>,
    /// All matches found in the note (up to the vault-wide limit).
    pub total: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchResults {
    /// Notes with at least one match, in the vault's order.
    pub notes: Vec<NoteMatches>,
    pub total: usize,
    /// The search stopped at [`MAX_MATCHES`].
    pub truncated: bool,
    /// Notes that could not be read as text.
    pub skipped: usize,
}

/// Lower-cases one character without changing how many characters there are.
fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Every place `query` occurs in `text`, ignoring case. `text` is the note as the editor holds
/// it (LF line ends). An empty (or blank) query matches nothing.
pub fn search_text(text: &str, query: &str) -> Vec<Match> {
    let query: Vec<char> = query.trim().chars().map(fold).collect();
    let Some(&first) = query.first() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut line_start = 0;
    for (index, line) in text.split('\n').enumerate() {
        // cheap test first: most lines do not even hold the first character
        if line.chars().any(|c| fold(c) == first) {
            for range in find_in_line(line, &query) {
                out.push(make_match(index + 1, line, line_start, range));
            }
        }
        line_start += line.len() + 1;
    }
    out
}

/// Byte ranges of every non-overlapping occurrence of `query` in `text` (in editor coordinates:
/// LF line ends, no BOM). An empty query matches nothing.
pub fn find_in_text(text: &str, query: &str, case_sensitive: bool) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    if case_sensitive {
        return text
            .match_indices(query)
            .map(|(i, s)| i..i + s.len())
            .collect();
    }
    let folded: Vec<char> = query.chars().map(fold).collect();
    if query.contains('\n') {
        return find_in_line(text, &folded);
    }
    let first = folded[0];
    let mut out = Vec::new();
    let mut line_start = 0;
    for line in text.split('\n') {
        if line.chars().any(|c| fold(c) == first) {
            for r in find_in_line(line, &folded) {
                out.push(line_start + r.start..line_start + r.end);
            }
        }
        line_start += line.len() + 1;
    }
    out
}

/// Byte ranges (in `line`) of the non-overlapping occurrences of `query` (already folded).
fn find_in_line(line: &str, query: &[char]) -> Vec<Range<usize>> {
    let chars: Vec<(usize, char)> = line.char_indices().map(|(i, c)| (i, fold(c))).collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i + query.len() <= chars.len() {
        if chars[i..i + query.len()]
            .iter()
            .map(|(_, c)| c)
            .eq(query.iter())
        {
            let last = chars[i + query.len() - 1].0;
            let end = last + line[last..].chars().next().map_or(0, char::len_utf8);
            found.push(chars[i].0..end);
            i += query.len();
        } else {
            i += 1;
        }
    }
    found
}

fn make_match(number: usize, line: &str, line_start: usize, range: Range<usize>) -> Match {
    // leading spaces are noise in a snippet; a long line is cut around the match
    let indent = line.len() - line.trim_start().len();
    let from = line[..range.start]
        .char_indices()
        .rev()
        .nth(CONTEXT_BEFORE - 1)
        .map_or(0, |(i, _)| i)
        .max(indent.min(range.start));
    let to = line[range.end..]
        .char_indices()
        .nth(CONTEXT_AFTER)
        .map_or(line.len(), |(i, _)| range.end + i);
    let (head, tail) = (from > indent.min(range.start), to < line.len());
    let mut snippet = String::new();
    if head {
        snippet.push('…');
    }
    let offset = snippet.len();
    snippet.push_str(line[from..to].trim_end());
    if tail {
        snippet.push('…');
    }
    let start = offset + range.start - from;
    Match {
        line: number,
        range: line_start + range.start..line_start + range.end,
        highlight: start..start + (range.end - range.start),
        snippet,
    }
}

/// Searches every note of `vault` for `query` (case-insensitive). Checks `cancel` between
/// notes and returns what it has when it is set.
pub fn search_vault(
    vault: &Vault,
    query: &str,
    cancel: &AtomicBool,
) -> Result<SearchResults, VaultError> {
    let mut results = SearchResults::default();
    if query.trim().is_empty() {
        return Ok(results);
    }
    for note in vault.list_notes()? {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(text) = read_text(&note) else {
            results.skipped += 1;
            continue;
        };
        let mut matches = search_text(&text, query);
        if matches.is_empty() {
            continue;
        }
        let room = MAX_MATCHES - results.total;
        if matches.len() >= room {
            matches.truncate(room);
            results.truncated = true;
        }
        results.total += matches.len();
        let total = matches.len();
        matches.truncate(MAX_PER_NOTE);
        results.notes.push(NoteMatches {
            note,
            matches,
            total,
        });
        if results.truncated {
            break;
        }
    }
    Ok(results)
}

/// The note's text as the editor would hold it, or `None` when it is too big or not UTF-8.
fn read_text(note: &Note) -> Option<String> {
    if fs::metadata(&note.path).ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(&note.path).ok()?;
    let body = bytes
        .strip_prefix(&[0xEF, 0xBB, 0xBF][..])
        .unwrap_or(&bytes);
    let raw = std::str::from_utf8(body).ok()?;
    Some(raw.replace("\r\n", "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str, query: &str) -> Vec<(usize, String)> {
        search_text(text, query)
            .into_iter()
            .map(|m| (m.line, text[m.range].to_owned()))
            .collect()
    }

    #[test]
    fn finds_every_occurrence_ignoring_case() {
        let text = "Rust is fun\nI like rust\nnothing here\nRUSTy rust";
        assert_eq!(
            found(text, "rust"),
            [
                (1, "Rust".into()),
                (2, "rust".into()),
                (4, "RUST".into()),
                (4, "rust".into())
            ]
        );
        assert_eq!(found(text, "  RuSt "), found(text, "rust"));
    }

    #[test]
    fn blank_queries_and_misses_give_nothing() {
        assert!(search_text("abc", "").is_empty());
        assert!(search_text("abc", "   ").is_empty());
        assert!(search_text("abc", "x").is_empty());
        assert!(search_text("", "x").is_empty());
    }

    #[test]
    fn matches_do_not_overlap_and_ranges_are_exact() {
        let text = "aaaa";
        assert_eq!(search_text(text, "aa").len(), 2);
        let text = "x\nfoo bar foo";
        let all = search_text(text, "foo");
        assert_eq!(all[0].range, 2..5);
        assert_eq!(all[1].range, 10..13);
        assert!(all.iter().all(|m| m.line == 2));
    }

    #[test]
    fn works_with_non_ascii_text_and_case_folding() {
        let text = "你好，世界\nÄpfel und äpfel\nİstanbul";
        assert_eq!(found(text, "世界"), [(1, "世界".into())]);
        assert_eq!(found(text, "äpfel").len(), 2);
        let m = &search_text(text, "ÄPFEL")[1];
        assert_eq!(&text[m.range.clone()], "äpfel");
        // a character whose lower case is another size must not shift the offsets
        let m = &search_text(text, "stanbul")[0];
        assert_eq!(&text[m.range.clone()], "stanbul");
    }

    #[test]
    fn snippets_hold_the_line_with_the_match_marked() {
        let m = &search_text("   indented needle here", "needle")[0];
        assert_eq!(m.snippet, "indented needle here");
        assert_eq!(&m.snippet[m.highlight.clone()], "needle");
        assert_eq!(m.line, 1);
    }

    #[test]
    fn long_lines_are_cut_around_the_match() {
        let line = format!("{}needle{}", "a".repeat(200), "b".repeat(300));
        let m = &search_text(&line, "needle")[0];
        assert!(m.snippet.starts_with('…') && m.snippet.ends_with('…'));
        assert_eq!(&m.snippet[m.highlight.clone()], "needle");
        assert!(m.snippet.chars().count() < 200);
        assert_eq!(m.range, 200..206);
        // multi-byte text is cut on character boundaries
        let line = format!("{}needle{}", "中".repeat(100), "文".repeat(300));
        let m = &search_text(&line, "needle")[0];
        assert_eq!(&m.snippet[m.highlight.clone()], "needle");
    }

    fn vault_with(files: &[(&str, &[u8])]) -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in files {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let vault = Vault::open(dir.path()).unwrap();
        (dir, vault)
    }

    fn no_cancel() -> AtomicBool {
        AtomicBool::new(false)
    }

    #[test]
    fn searches_all_notes_in_vault_order() {
        let (_dir, vault) = vault_with(&[
            ("b.md", b"nothing"),
            ("a.md", b"has Needle"),
            ("sub/c.md", b"needle\nneedle"),
            ("d.txt", b"needle"),
        ]);
        let r = search_vault(&vault, "needle", &no_cancel()).unwrap();
        let titles: Vec<_> = r.notes.iter().map(|n| n.note.title.as_str()).collect();
        assert_eq!(titles, ["a", "c"]);
        assert_eq!(r.total, 3);
        assert_eq!(r.notes[1].total, 2);
        assert!(!r.truncated && r.skipped == 0);
        assert!(
            search_vault(&vault, "  ", &no_cancel())
                .unwrap()
                .notes
                .is_empty()
        );
    }

    #[test]
    fn offsets_match_the_editors_text_for_bom_and_crlf() {
        let (_dir, vault) = vault_with(&[("a.md", b"\xEF\xBB\xBFone\r\ntwo needle\r\nthree")]);
        let r = search_vault(&vault, "needle", &no_cancel()).unwrap();
        let m = &r.notes[0].matches[0];
        let doc =
            crate::Document::from_bytes(&std::fs::read(&r.notes[0].note.path).unwrap()).unwrap();
        assert_eq!(&doc.text()[m.range.clone()], "needle");
        assert_eq!(m.line, 2);
    }

    #[test]
    fn unreadable_notes_are_counted_not_fatal() {
        let (_dir, vault) = vault_with(&[("bad.md", b"\xFF\xFEneedle"), ("ok.md", b"needle")]);
        let r = search_vault(&vault, "needle", &no_cancel()).unwrap();
        assert_eq!(r.notes.len(), 1);
        assert_eq!(r.skipped, 1);
    }

    #[test]
    fn the_total_is_capped_and_a_note_keeps_few_matches() {
        let many = "x\n".repeat(MAX_MATCHES + 50);
        let (_dir, vault) = vault_with(&[("a.md", many.as_bytes()), ("b.md", b"x")]);
        let r = search_vault(&vault, "x", &no_cancel()).unwrap();
        assert!(r.truncated);
        assert_eq!(r.total, MAX_MATCHES);
        assert_eq!(r.notes.len(), 1, "stops after the note that hit the limit");
        assert_eq!(r.notes[0].total, MAX_MATCHES);
        assert_eq!(r.notes[0].matches.len(), MAX_PER_NOTE);
    }

    #[test]
    fn cancelling_stops_the_search() {
        let (_dir, vault) = vault_with(&[("a.md", b"needle")]);
        let cancel = AtomicBool::new(true);
        let r = search_vault(&vault, "needle", &cancel).unwrap();
        assert!(r.notes.is_empty());
    }

    #[test]
    fn find_in_text_respects_case_and_spaces() {
        let text = "Hello hello\nHELLO world";
        assert!(find_in_text(text, "", false).is_empty());
        assert_eq!(
            find_in_text(text, "hello", false),
            vec![0..5, 6..11, 12..17]
        );
        assert_eq!(find_in_text(text, "hello", true), vec![6..11]);
        assert_eq!(find_in_text(text, "o ", false), vec![4..6, 16..18]);
    }
}
