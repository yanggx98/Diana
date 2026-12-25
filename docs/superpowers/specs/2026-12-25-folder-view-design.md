# Folder View (Directory Rendering Page) Design

> Date: 2026-12-25
> Status: Phase 1 Approved & In Progress

## 1. Overview

Folder View provides a dedicated overview page for any folder in a vault—including the vault root—without creating any proprietary metadata files on disk (adhering strictly to `docs/markdown-format.md`).

### Goals
- **First-class session**: opens in the main pane as `NotePhase::OpenFolder` alongside notes (`Open`) and standalone boards (`OpenBoard`), inheriting unsaved-edit save guards, rename/move relocation, deletion fallback, and external file-watcher refresh.
- **Zero-latency opening**: renders an instant skeleton from the in-memory `Folder` tree, then enriches entries asynchronously on the background executor (mtime, clean text previews, word counts, tags, and README summary).
- **Clear sidebar interaction**: clicking the chevron expands/collapses the subtree; clicking the folder icon/label opens its Folder View and highlights it in the sidebar. Clicking the vault name in the sidebar header opens the vault root overview (with a dedicated adjacent button to switch vaults).
- **Rich yet focused browsing**:
  - Breadcrumb navigation up to the vault root.
  - Folder hero with clickable Emoji icon, aggregate counts, quick create actions (New Note / New Board / New Folder), in-folder filter input, recursive scope toggle (`Direct` vs `Recursive`), sort picker (`NameAsc`, `NameDesc`, `ModifiedDesc`, `ModifiedAsc`), and dual layout switcher (`Grid` default / `List`).
  - Automatic directory introduction card when `README.md` (case-insensitive) or `<FolderName>.md` (non-root, ignoring leading emoji) exists, collapsible and editable with one click.
  - Interactive folder tag filter pills aggregated from notes in the active scope.
  - Subfolder cards (supporting drag-and-drop moves and right-click menus), standalone board cards, and note cards/rows.

## 2. Architecture & Module Boundaries

- **`diana-core`** (`crates/diana-core/src/folder_view.rs`, UI-free):
  - `FolderLayout` (`Grid`, `List`), `FolderSort` (`NameAsc`, `NameDesc`, `ModifiedDesc`, `ModifiedAsc`), `FolderScope` (`Direct`, `Recursive`).
  - `FolderSnapshot`, `SubfolderItem`, `FolderNoteItem`, `FolderBoardItem`, `FolderReadme`, `FolderTagCount`.
  - `find_index_note`, `skeleton`, `scan`, `filter_notes`, `filter_boards`, `filter_subfolders`, `format_relative_time`.
  - Reuses `canvas::extract_note_preview`, `tags::note_tags`, `outline::word_count`, and `emoji::split_icon`.
- **`diana-app`**:
  - `crates/diana-app/src/folder_view.rs`: `FolderView` entity emitting `FolderViewEvent` (`OpenNote`, `OpenFolder`, `CreateNote`, `CreateBoard`, `CreateFolder`, `PickFolderIcon`, `NoteMenu`, `FolderMenu`, `LayoutChanged`, `SortChanged`, `ScopeChanged`, `DropItems`).
  - `crates/diana-app/src/workspace/folder.rs`: `Workspace` orchestration for opening folders, background scanning with stale-request cancellation, icon/tree/watcher refreshes, and handling `FolderViewEvent`.
  - `crates/diana-app/src/workspace/session.rs`: `NotePhase::OpenFolder` and `PendingTarget` (`Note` | `Folder`) so switching from dirty notes saves first before opening the target folder.
  - `crates/diana-app/src/config.rs`: persists `folder_view_layout` and `folder_view_sort`.

## 3. Future Phase 2 Enhancements
- SQLite metadata/preview cache in `<vault>/.diana/cache/diana.db` keyed by `(rel_path, mtime, size)` for multi-thousand-note folders.
- Per-folder remembered layout/sort/scope preferences.
- First-image cover thumbnails on note cards and SVG thumbnails on board cards.
- Multi-select batch move/trash inside Folder View.
