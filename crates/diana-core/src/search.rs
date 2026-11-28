//! Full-text search over the notes of a vault. No UI here; callers run it on a background
//! thread.

use std::{
    collections::HashMap,
    fs,
    ops::Range,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use regex::{Regex, RegexBuilder};
use thiserror::Error;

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

/// How a query is read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    /// Upper and lower case letters are different (off: they are the same).
    pub case_sensitive: bool,
    /// The query is a regular expression, matched within one line at a time.
    pub regex: bool,
}

/// Why a search could not run.
#[derive(Debug, Error)]
pub enum SearchError {
    #[error(transparent)]
    Vault(#[from] VaultError),
    /// The query is not a valid regular expression; this says what is wrong with it.
    #[error("Invalid regular expression: {0}")]
    Regex(String),
}

/// A query ready to look for, built once for a whole search.
pub struct Matcher(Kind);

enum Kind {
    /// Case-insensitive text, already folded.
    Folded(Vec<char>),
    Exact(String),
    Regex(Regex),
}

impl Matcher {
    /// `None` for an empty (or blank) query, which matches nothing. A plain query is trimmed.
    pub fn new(query: &str, options: SearchOptions) -> Result<Option<Self>, SearchError> {
        if query.trim().is_empty() {
            return Ok(None);
        }
        let kind = if options.regex {
            let regex = RegexBuilder::new(query)
                .case_insensitive(!options.case_sensitive)
                .build()
                .map_err(|e| {
                    // the library's message spans several lines; the last one says what is wrong
                    let text = e.to_string();
                    SearchError::Regex(text.lines().last().unwrap_or_default().trim().to_owned())
                })?;
            Kind::Regex(regex)
        } else if options.case_sensitive {
            Kind::Exact(query.trim().to_owned())
        } else {
            Kind::Folded(query.trim().chars().map(fold).collect())
        };
        Ok(Some(Self(kind)))
    }

    /// Every match in `text`, the note as the editor holds it (LF line ends).
    pub fn find(&self, text: &str) -> Vec<Match> {
        let mut out = Vec::new();
        let mut line_start = 0;
        for (index, line) in text.split('\n').enumerate() {
            for range in self.in_line(line) {
                out.push(make_match(index + 1, line, line_start, range));
            }
            line_start += line.len() + 1;
        }
        out
    }

    fn in_line(&self, line: &str) -> Vec<Range<usize>> {
        match &self.0 {
            // cheap test first: most lines do not even hold the first character
            Kind::Folded(query) => {
                if line.chars().any(|c| fold(c) == query[0]) {
                    find_in_line(line, query)
                } else {
                    Vec::new()
                }
            }
            Kind::Exact(query) => line
                .match_indices(query.as_str())
                .map(|(i, s)| i..i + s.len())
                .collect(),
            Kind::Regex(regex) => regex
                .find_iter(line)
                .filter(|m| !m.is_empty())
                .map(|m| m.range())
                .collect(),
        }
    }
}

/// Every place `query` occurs in `text`, ignoring case. `text` is the note as the editor holds
/// it (LF line ends). An empty (or blank) query matches nothing.
pub fn search_text(text: &str, query: &str) -> Vec<Match> {
    Matcher::new(query, SearchOptions::default())
        .ok()
        .flatten()
        .map_or_else(Vec::new, |m| m.find(text))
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
) -> Result<SearchResults, SearchError> {
    search_vault_with(
        vault,
        query,
        SearchOptions::default(),
        &HashMap::new(),
        cancel,
    )
}

/// Like [`search_vault`], reading the query as `options` say. `unsaved` holds the text of notes
/// open with edits that are not on disk yet (by note path, in the editor's form); it is searched
/// in place of the file, whatever its size. A bad regular expression is
/// [`SearchError::Regex`].
pub fn search_vault_with(
    vault: &Vault,
    query: &str,
    options: SearchOptions,
    unsaved: &HashMap<PathBuf, String>,
    cancel: &AtomicBool,
) -> Result<SearchResults, SearchError> {
    let mut results = SearchResults::default();
    let Some(matcher) = Matcher::new(query, options)? else {
        return Ok(results);
    };
    for note in vault.list_notes()? {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(text) = unsaved
            .get(&note.path)
            .cloned()
            .or_else(|| read_text(&note))
        else {
            results.skipped += 1;
            continue;
        };
        let mut matches = matcher.find(&text);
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
    read_note_text(&note.path)
}

/// The text of the note file at `path` as the editor would hold it (no BOM, LF line ends), or
/// `None` when it cannot be read, is too big to be searched or indexed, or is not UTF-8.
pub(crate) fn read_note_text(path: &Path) -> Option<String> {
    if fs::metadata(path).ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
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
    fn case_sensitive_and_regex_searches() {
        let text = "Rust rust RUST\nr1 r22 rx";
        let n = |query: &str, o: SearchOptions| {
            Matcher::new(query, o)
                .unwrap()
                .map_or(0, |m| m.find(text).len())
        };
        let plain = SearchOptions::default();
        let case = SearchOptions {
            case_sensitive: true,
            regex: false,
        };
        let re = SearchOptions {
            case_sensitive: false,
            regex: true,
        };
        let re_case = SearchOptions {
            case_sensitive: true,
            regex: true,
        };
        assert_eq!(n("rust", plain), 3);
        assert_eq!(n("rust", case), 1);
        assert_eq!(n("Rust", case), 1);
        assert_eq!(n(r"r\d+", re), 2);
        assert_eq!(n("rust", re), 3);
        assert_eq!(n("rust", re_case), 1);
        // an empty match (`x*`) is not a hit, and `^`/`$` work per line
        assert_eq!(n("x*", re), 1);
        assert_eq!(n("^r1", re), 1);
        assert_eq!(n(r"RUST$", re_case), 1);
        assert_eq!(n("  ", re), 0);
    }

    #[test]
    fn a_bad_regex_says_what_is_wrong() {
        let err = Matcher::new(
            "a(",
            SearchOptions {
                case_sensitive: false,
                regex: true,
            },
        )
        .err()
        .expect("an error");
        assert!(
            matches!(&err, SearchError::Regex(m) if !m.is_empty()),
            "{err}"
        );
        // the same text is fine as plain text
        assert!(
            Matcher::new("a(", SearchOptions::default())
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn unsaved_text_is_searched_instead_of_the_file() {
        let (dir, vault) = vault_with(&[("a.md", b"old needle"), ("b.md", b"nothing")]);
        let unsaved = HashMap::from([
            (dir.path().join("a.md"), "no more".to_owned()),
            (dir.path().join("b.md"), "typed needle".to_owned()),
        ]);
        let r = search_vault_with(
            &vault,
            "needle",
            SearchOptions::default(),
            &unsaved,
            &no_cancel(),
        )
        .unwrap();
        let titles: Vec<_> = r.notes.iter().map(|n| n.note.title.as_str()).collect();
        assert_eq!(titles, ["b"]);
        assert_eq!(
            &"typed needle"[r.notes[0].matches[0].range.clone()],
            "needle"
        );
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
