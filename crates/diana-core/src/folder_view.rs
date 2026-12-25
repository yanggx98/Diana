//! UI-free directory overview model: builds instant skeletons and background-scanned metadata
//! snapshots (previews, word counts, tags, modification times, README / folder-note summaries)
//! for any folder in a vault, including the vault root.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use chrono::{DateTime, Local, TimeZone as _};

use crate::{Folder, Note, canvas::extract_note_preview, emoji, tags, word_count};

/// Only the preview is truncated. Counts and filters must agree with the editor.
const MAX_PREVIEW_BYTES: usize = 64 * 1024;

/// Display layout for notes inside a folder page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FolderLayout {
    #[default]
    Grid,
    List,
}

impl FolderLayout {
    pub const ALL: &'static [Self] = &[Self::Grid, Self::List];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Grid => "grid",
            Self::List => "list",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|l| l.id() == id)
    }
}

/// Sort order for entries inside a folder page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FolderSort {
    #[default]
    NameAsc,
    NameDesc,
    ModifiedDesc,
    ModifiedAsc,
}

impl FolderSort {
    pub const ALL: &'static [Self] = &[
        Self::NameAsc,
        Self::NameDesc,
        Self::ModifiedDesc,
        Self::ModifiedAsc,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::NameAsc => "name_asc",
            Self::NameDesc => "name_desc",
            Self::ModifiedDesc => "modified_desc",
            Self::ModifiedAsc => "modified_asc",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|s| s.id() == id)
    }
}

/// Whether the folder view lists only direct children or recursively includes nested folders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FolderScope {
    #[default]
    Direct,
    Recursive,
}

/// One direct child subfolder shown in the Subfolders section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubfolderItem {
    pub name: String,
    pub path: PathBuf,
    /// Total notes and boards inside this subfolder (recursively).
    pub note_count: usize,
    /// Direct child subfolder count.
    pub subfolder_count: usize,
}

/// One Markdown note entry inside a folder view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderNoteItem {
    pub note: Note,
    /// Relative subfolder path under the opened folder (`None` for direct children).
    pub rel_dir: Option<String>,
    pub preview: String,
    pub tags: Vec<String>,
    pub words: usize,
    pub modified_secs: Option<i64>,
    /// Whether this note is also rendered as the folder's top README / index introduction.
    pub is_index: bool,
}

/// One standalone `.svg` whiteboard entry inside a folder view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderBoardItem {
    pub board: Note,
    /// Relative subfolder path under the opened folder (`None` for direct children).
    pub rel_dir: Option<String>,
    pub modified_secs: Option<i64>,
}

/// Directory introduction extracted from `README.md` or `<FolderName>.md`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderReadme {
    pub note: Note,
    pub preview: String,
    pub words: usize,
}

/// Aggregated tag pill inside the current folder scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderTagCount {
    pub tag: String,
    pub count: usize,
}

/// Complete view model for a rendered folder page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderSnapshot {
    pub path: PathBuf,
    pub name: String,
    pub is_root: bool,
    pub scope: FolderScope,
    /// `(label, path)` from the vault root down to `path` inclusive.
    pub breadcrumbs: Vec<(String, PathBuf)>,
    pub subfolders: Vec<SubfolderItem>,
    pub readme: Option<FolderReadme>,
    pub notes: Vec<FolderNoteItem>,
    pub boards: Vec<FolderBoardItem>,
    pub tags: Vec<FolderTagCount>,
    /// `false` for an instant skeleton built from the in-memory tree; `true` once disk metadata
    /// and previews have been scanned.
    pub loaded_meta: bool,
}

/// Recognizes a folder's index/introduction note:
/// 1. `README.md` (case-insensitive) directly inside `folder`.
/// 2. For non-root folders, `<FolderName>.md` matching the folder name (case-insensitive,
///    ignoring any leading emoji icon on either name).
pub fn find_index_note(folder: &Folder, is_root: bool) -> Option<&Note> {
    if let Some(readme) = folder
        .notes
        .iter()
        .find(|n| n.title.eq_ignore_ascii_case("readme"))
    {
        return Some(readme);
    }
    if is_root {
        return None;
    }
    let (_, folder_clean) = emoji::split_icon(&folder.name);
    if folder_clean.is_empty() {
        return None;
    }
    folder.notes.iter().find(|n| {
        let (_, title_clean) = emoji::split_icon(&n.title);
        title_clean.eq_ignore_ascii_case(folder_clean)
    })
}

fn build_breadcrumbs(vault_root: &Path, folder_path: &Path) -> Vec<(String, PathBuf)> {
    let root_name = vault_root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| vault_root.to_string_lossy().into_owned());
    let mut crumbs = vec![(root_name, vault_root.to_path_buf())];
    if let Ok(rel) = folder_path.strip_prefix(vault_root) {
        let mut cur = vault_root.to_path_buf();
        for comp in rel.components() {
            cur.push(comp.as_os_str());
            let label = comp.as_os_str().to_string_lossy().into_owned();
            crumbs.push((label, cur.clone()));
        }
    }
    crumbs
}

fn relative_subdir(folder_path: &Path, entry_path: &Path) -> Option<String> {
    let parent = entry_path.parent()?;
    let rel = parent.strip_prefix(folder_path).ok()?;
    let text = rel.to_string_lossy().replace('\\', "/");
    (!text.is_empty()).then_some(text)
}

fn collect_entries(folder: &Folder, scope: FolderScope) -> (Vec<Note>, Vec<Note>) {
    match scope {
        FolderScope::Direct => (folder.notes.clone(), folder.boards.clone()),
        FolderScope::Recursive => (folder.all_notes(), folder.all_boards()),
    }
}

fn subfolder_items(folder: &Folder) -> Vec<SubfolderItem> {
    folder
        .folders
        .iter()
        .map(|sub| SubfolderItem {
            name: sub.name.clone(),
            path: sub.path.clone(),
            note_count: sub.note_count(),
            subfolder_count: sub.folders.len(),
        })
        .collect()
}

/// Builds an immediate 0ms skeleton from the in-memory [`Folder`] tree without touching the disk.
pub fn skeleton(vault_root: &Path, folder: &Folder, scope: FolderScope) -> FolderSnapshot {
    let is_root = folder.path == vault_root;
    let index_path = find_index_note(folder, is_root).map(|n| n.path.clone());
    let (raw_notes, raw_boards) = collect_entries(folder, scope);

    let notes = raw_notes
        .into_iter()
        .map(|note| {
            let is_index = index_path.as_deref() == Some(note.path.as_path());
            let rel_dir = relative_subdir(&folder.path, &note.path);
            FolderNoteItem {
                note,
                rel_dir,
                preview: String::new(),
                tags: Vec::new(),
                words: 0,
                modified_secs: None,
                is_index,
            }
        })
        .collect();

    let boards = raw_boards
        .into_iter()
        .map(|board| {
            let rel_dir = relative_subdir(&folder.path, &board.path);
            FolderBoardItem {
                board,
                rel_dir,
                modified_secs: None,
            }
        })
        .collect();

    let readme = find_index_note(folder, is_root).map(|n| FolderReadme {
        note: n.clone(),
        preview: String::new(),
        words: 0,
    });

    FolderSnapshot {
        path: folder.path.clone(),
        name: folder.name.clone(),
        is_root,
        scope,
        breadcrumbs: build_breadcrumbs(vault_root, &folder.path),
        subfolders: subfolder_items(folder),
        readme,
        notes,
        boards,
        tags: Vec::new(),
        loaded_meta: false,
    }
}

fn file_modified_secs(path: &Path) -> Option<i64> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let dur = modified.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(dur.as_secs()).ok()
}

fn aggregate_tags(notes: &[FolderNoteItem]) -> Vec<FolderTagCount> {
    let mut map: HashMap<String, (String, usize)> = HashMap::new();
    for item in notes {
        for tag in &item.tags {
            let key = tag.to_lowercase();
            map.entry(key)
                .and_modify(|(_, count)| *count += 1)
                .or_insert_with(|| (tag.clone(), 1));
        }
    }
    let mut out: Vec<FolderTagCount> = map
        .into_values()
        .map(|(tag, count)| FolderTagCount { tag, count })
        .collect();
    out.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.tag.to_lowercase().cmp(&b.tag.to_lowercase()))
    });
    out
}

/// Scans disk metadata, text previews, word counts, tags, and the optional README / folder-note
/// introduction. Run on a background thread.
pub fn scan(vault_root: &Path, folder: &Folder, scope: FolderScope) -> FolderSnapshot {
    let is_root = folder.path == vault_root;
    let index_note = find_index_note(folder, is_root).cloned();
    let index_path = index_note.as_ref().map(|n| n.path.clone());
    let (raw_notes, raw_boards) = collect_entries(folder, scope);

    let mut readme = None;
    let notes: Vec<FolderNoteItem> = raw_notes
        .into_iter()
        .map(|note| {
            let is_index = index_path.as_deref() == Some(note.path.as_path());
            let rel_dir = relative_subdir(&folder.path, &note.path);
            let modified_secs = file_modified_secs(&note.path);
            let raw = fs::read_to_string(&note.path).unwrap_or_default();
            let text = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n");
            let preview_source = &text[..text.floor_char_boundary(MAX_PREVIEW_BYTES)];
            let preview = extract_note_preview(preview_source, 3);
            let words = word_count(&text);
            let note_tags = tags::note_tags(&text);
            if is_index {
                readme = Some(FolderReadme {
                    note: note.clone(),
                    preview: extract_note_preview(preview_source, 6),
                    words,
                });
            }
            FolderNoteItem {
                note,
                rel_dir,
                preview,
                tags: note_tags,
                words,
                modified_secs,
                is_index,
            }
        })
        .collect();

    let boards = raw_boards
        .into_iter()
        .map(|board| {
            let rel_dir = relative_subdir(&folder.path, &board.path);
            let modified_secs = file_modified_secs(&board.path);
            FolderBoardItem {
                board,
                rel_dir,
                modified_secs,
            }
        })
        .collect();

    let tag_counts = aggregate_tags(&notes);

    FolderSnapshot {
        path: folder.path.clone(),
        name: folder.name.clone(),
        is_root,
        scope,
        breadcrumbs: build_breadcrumbs(vault_root, &folder.path),
        subfolders: subfolder_items(folder),
        readme,
        notes,
        boards,
        tags: tag_counts,
        loaded_meta: true,
    }
}

fn cmp_name(a: &str, b: &str) -> std::cmp::Ordering {
    let (_, a_clean) = emoji::split_icon(a);
    let (_, b_clean) = emoji::split_icon(b);
    a_clean
        .to_lowercase()
        .cmp(&b_clean.to_lowercase())
        .then_with(|| a.cmp(b))
}

fn cmp_modified(a: Option<i64>, b: Option<i64>, desc: bool) -> std::cmp::Ordering {
    match (a, b) {
        (Some(ta), Some(tb)) => {
            if desc {
                tb.cmp(&ta)
            } else {
                ta.cmp(&tb)
            }
        }
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

/// Filters and sorts notes by free-text `query` (matches title, preview, relative path, and tags),
/// optional `active_tag` (case-insensitive, supports nested tags `a/b`), and `sort`.
pub fn filter_notes<'a>(
    notes: &'a [FolderNoteItem],
    query: &str,
    active_tag: Option<&str>,
    sort: FolderSort,
) -> Vec<&'a FolderNoteItem> {
    let q = query.trim().to_lowercase();
    let tag_q = active_tag.map(str::to_lowercase);

    let mut out: Vec<&FolderNoteItem> = notes
        .iter()
        .filter(|item| {
            if let Some(tq) = &tag_q {
                let prefix = format!("{tq}/");
                let has_tag = item.tags.iter().any(|t| {
                    let tl = t.to_lowercase();
                    tl == *tq || tl.starts_with(&prefix)
                });
                if !has_tag {
                    return false;
                }
            }
            if q.is_empty() {
                return true;
            }
            item.note.title.to_lowercase().contains(&q)
                || item.preview.to_lowercase().contains(&q)
                || item
                    .rel_dir
                    .as_deref()
                    .is_some_and(|d| d.to_lowercase().contains(&q))
                || item.tags.iter().any(|t| t.to_lowercase().contains(&q))
        })
        .collect();

    out.sort_by(|a, b| match sort {
        FolderSort::NameAsc => cmp_name(&a.note.title, &b.note.title),
        FolderSort::NameDesc => cmp_name(&b.note.title, &a.note.title),
        FolderSort::ModifiedDesc => cmp_modified(a.modified_secs, b.modified_secs, true)
            .then_with(|| cmp_name(&a.note.title, &b.note.title)),
        FolderSort::ModifiedAsc => cmp_modified(a.modified_secs, b.modified_secs, false)
            .then_with(|| cmp_name(&a.note.title, &b.note.title)),
    });
    out
}

/// Filters and sorts standalone boards by `query` and `sort`.
pub fn filter_boards<'a>(
    boards: &'a [FolderBoardItem],
    query: &str,
    sort: FolderSort,
) -> Vec<&'a FolderBoardItem> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<&FolderBoardItem> = boards
        .iter()
        .filter(|item| {
            if q.is_empty() {
                return true;
            }
            item.board.title.to_lowercase().contains(&q)
                || item
                    .rel_dir
                    .as_deref()
                    .is_some_and(|d| d.to_lowercase().contains(&q))
        })
        .collect();

    out.sort_by(|a, b| match sort {
        FolderSort::NameAsc => cmp_name(&a.board.title, &b.board.title),
        FolderSort::NameDesc => cmp_name(&b.board.title, &a.board.title),
        FolderSort::ModifiedDesc => cmp_modified(a.modified_secs, b.modified_secs, true)
            .then_with(|| cmp_name(&a.board.title, &b.board.title)),
        FolderSort::ModifiedAsc => cmp_modified(a.modified_secs, b.modified_secs, false)
            .then_with(|| cmp_name(&a.board.title, &b.board.title)),
    });
    out
}

/// Filters and sorts direct subfolders by `query` and name order.
pub fn filter_subfolders<'a>(
    subfolders: &'a [SubfolderItem],
    query: &str,
    sort: FolderSort,
) -> Vec<&'a SubfolderItem> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<&SubfolderItem> = subfolders
        .iter()
        .filter(|sub| q.is_empty() || sub.name.to_lowercase().contains(&q))
        .collect();
    out.sort_by(|a, b| match sort {
        FolderSort::NameDesc => cmp_name(&b.name, &a.name),
        _ => cmp_name(&a.name, &b.name),
    });
    out
}

/// Formats `modified_secs` relative to `now_secs` as a compact localized label.
pub fn format_relative_time(modified_secs: i64, now_secs: i64, chinese: bool) -> String {
    let delta = now_secs - modified_secs;
    if delta < 60 {
        return if chinese { "刚刚" } else { "Just now" }.to_owned();
    }
    if delta < 3600 {
        let mins = delta / 60;
        return if chinese {
            format!("{mins} 分钟前")
        } else {
            format!("{mins}m ago")
        };
    }
    if delta < 86_400 {
        let hours = delta / 3600;
        return if chinese {
            format!("{hours} 小时前")
        } else {
            format!("{hours}h ago")
        };
    }
    if delta < 86_400 * 7 {
        let days = delta / 86_400;
        return if chinese {
            if days == 1 {
                "昨天".to_owned()
            } else {
                format!("{days} 天前")
            }
        } else if days == 1 {
            "Yesterday".to_owned()
        } else {
            format!("{days}d ago")
        };
    }
    match Local.timestamp_opt(modified_secs, 0).single() {
        Some(dt) => {
            let now_dt: Option<DateTime<Local>> = Local.timestamp_opt(now_secs, 0).single();
            if now_dt.is_some_and(|n| dt.format("%Y").to_string() == n.format("%Y").to_string()) {
                dt.format("%m-%d").to_string()
            } else {
                dt.format("%Y-%m-%d").to_string()
            }
        }
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Vault;

    #[test]
    fn finds_readme_before_folder_named_note_and_skips_root_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("Notes")).unwrap();
        fs::write(root.join("Notes/Notes.md"), "# Folder Note\nIntro").unwrap();

        let vault = Vault::open(root).unwrap();
        let tree = vault.tree().unwrap();
        let sub = tree.find_folder(&root.join("Notes")).unwrap();
        assert_eq!(find_index_note(sub, false).unwrap().title, "Notes");

        // Adding README.md takes precedence over Notes.md.
        fs::write(root.join("Notes/readme.md"), "# Readme\nOverview").unwrap();
        let tree = vault.tree().unwrap();
        let sub = tree.find_folder(&root.join("Notes")).unwrap();
        assert_eq!(find_index_note(sub, false).unwrap().title, "readme");

        // Vault root only matches README.md, not a note matching the root dir name.
        let root_name = root.file_name().unwrap().to_string_lossy().into_owned();
        fs::write(root.join(format!("{root_name}.md")), "# Root").unwrap();
        let tree = vault.tree().unwrap();
        assert!(find_index_note(&tree, true).is_none());
        fs::write(root.join("README.md"), "# Vault Home").unwrap();
        let tree = vault.tree().unwrap();
        assert_eq!(find_index_note(&tree, true).unwrap().title, "README");
    }

    #[test]
    fn scan_counts_words_and_tags_beyond_preview_limit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let text = format!("{}\n\n#尾部 end\n", "中文🌱 abc\n".repeat(6200));
        fs::write(
            root.join("README.md"),
            format!("\u{feff}{}", text.replace('\n', "\r\n")),
        )
        .unwrap();
        let tree = Vault::open(root).unwrap().tree().unwrap();
        let view = scan(root, &tree, FolderScope::Direct);
        assert_eq!(view.notes[0].words, word_count(&text));
        assert_eq!(view.readme.unwrap().words, word_count(&text));
        assert_eq!(view.notes[0].tags, ["尾部"]);
        assert_eq!(view.tags[0].count, 1);
    }

    #[test]
    fn scan_direct_and_recursive_builds_previews_tags_and_breadcrumbs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("Projects/Alpha")).unwrap();
        fs::write(
            root.join("Projects/README.md"),
            "---\ntags: [work]\n---\n# Projects\nOverview line here.\n",
        )
        .unwrap();
        fs::write(
            root.join("Projects/Alpha/Spec.md"),
            "Details about #rust and #work/spec.\n",
        )
        .unwrap();

        let vault = Vault::open(root).unwrap();
        let tree = vault.tree().unwrap();
        let projects = tree.find_folder(&root.join("Projects")).unwrap();

        // Direct scope only includes README.md.
        let direct = scan(root, projects, FolderScope::Direct);
        assert!(direct.loaded_meta);
        assert_eq!(direct.breadcrumbs.len(), 2);
        assert_eq!(direct.breadcrumbs[1].0, "Projects");
        assert_eq!(direct.subfolders.len(), 1);
        assert_eq!(direct.subfolders[0].note_count, 1);
        assert_eq!(direct.notes.len(), 1);
        assert!(direct.notes[0].is_index);
        assert_eq!(direct.readme.as_ref().unwrap().note.title, "README");
        assert!(direct.readme.as_ref().unwrap().preview.contains("Overview"));

        // Recursive scope includes nested Alpha/Spec.md with relative subdir and aggregated tags.
        let rec = scan(root, projects, FolderScope::Recursive);
        assert_eq!(rec.notes.len(), 2);
        let spec = rec.notes.iter().find(|n| n.note.title == "Spec").unwrap();
        assert_eq!(spec.rel_dir.as_deref(), Some("Alpha"));
        assert!(rec.tags.iter().any(|t| t.tag == "rust" && t.count == 1));
        assert!(rec.tags.iter().any(|t| t.tag == "work" && t.count == 1));

        // Tag filter supports nested tags (`work` matches both `work` and `work/spec`).
        let work_notes = filter_notes(&rec.notes, "", Some("work"), FolderSort::NameAsc);
        assert_eq!(work_notes.len(), 2);
        let rust_notes = filter_notes(&rec.notes, "", Some("rust"), FolderSort::NameAsc);
        assert_eq!(rust_notes.len(), 1);
        assert_eq!(rust_notes[0].note.title, "Spec");

        // Free-text query matches preview and relative subdir.
        let q_hits = filter_notes(&rec.notes, "alpha", None, FolderSort::NameAsc);
        assert_eq!(q_hits.len(), 1);
        assert_eq!(q_hits[0].note.title, "Spec");
    }

    #[test]
    fn sort_orders_and_relative_time_formatting() {
        let items = vec![
            FolderNoteItem {
                note: Note {
                    path: PathBuf::from("b.md"),
                    title: "Beta".into(),
                },
                rel_dir: None,
                preview: String::new(),
                tags: Vec::new(),
                words: 10,
                modified_secs: Some(200),
                is_index: false,
            },
            FolderNoteItem {
                note: Note {
                    path: PathBuf::from("a.md"),
                    title: "Alpha".into(),
                },
                rel_dir: None,
                preview: String::new(),
                tags: Vec::new(),
                words: 5,
                modified_secs: Some(100),
                is_index: false,
            },
        ];

        let asc = filter_notes(&items, "", None, FolderSort::NameAsc);
        assert_eq!(asc[0].note.title, "Alpha");
        let desc = filter_notes(&items, "", None, FolderSort::NameDesc);
        assert_eq!(desc[0].note.title, "Beta");
        let mod_desc = filter_notes(&items, "", None, FolderSort::ModifiedDesc);
        assert_eq!(mod_desc[0].note.title, "Beta");
        let mod_asc = filter_notes(&items, "", None, FolderSort::ModifiedAsc);
        assert_eq!(mod_asc[0].note.title, "Alpha");

        assert_eq!(format_relative_time(1_000, 1_020, true), "刚刚");
        assert_eq!(format_relative_time(1_000, 1_020, false), "Just now");
        assert_eq!(format_relative_time(1_000, 1_300, true), "5 分钟前");
        assert_eq!(format_relative_time(1_000, 8_200, false), "2h ago");
        assert_eq!(format_relative_time(1_000, 90_000, true), "昨天");
        assert_eq!(format_relative_time(1_000, 90_000, false), "Yesterday");
    }
}
