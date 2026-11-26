# Editor Step 1: Source Editor and Saving — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make the note pane an editable text editor with undo, selection, IME, mouse, autosave and conflict-safe saving (step 1 of the editor design).

**Architecture:** All editing logic (buffer, selection, motion, undo, file format, save checks) lives in `diana-core` with no gpui dependency and is unit-tested. `diana-app` gets an `editor` module: an `Editor` entity that owns a core `Document`, plus a custom `Element` that shapes, paints and hit-tests the text. `Workspace` owns the open note, the editor and the save state.

**Tech Stack:** Rust 2024, gpui 0.2.2, `unicode-segmentation` (new dependency of `diana-core`, same version the library already uses), `thiserror`, `tempfile` (tests).

**Spec:** [docs/superpowers/specs/2026-11-26-editor-design.md](../specs/2026-11-26-editor-design.md), and [docs/markdown-format.md](../../markdown-format.md) for the file rules. This plan covers step 1 only (spec 5.7). Steps 2 and 3 get their own plans after this one ships.

**Commits:** the steps below end in a commit. Commit only if the user has authorized commits in the session; otherwise leave the work uncommitted and say so. Commit messages end with the attribution line the session gives.

## Global Constraints

- gpui `0.2.2` only; read `material-for-gpui/src/components/text_field/` (`mod.rs`, `element.rs`, `model.rs`) and the gpui 0.2.2 sources before writing editor code. Do not invent APIs from memory.
- `diana-core` must not depend on gpui. `diana-app` depends on `diana-core`, never the reverse.
- The editor lives in `crates/diana-app/`. Do not put it in `material-for-gpui/`.
- Never block the UI thread: file reads, writes and hashing go through `cx.background_executor().spawn`.
- No `unwrap()` / `expect()` on user-data paths. `thiserror` in `diana-core`, `anyhow` at the app edge. Log with `tracing`/`log`, not `println!`.
- Internal buffer text uses `\n` only. BOM and CRLF are restored on save. A note that is not modified is never written to disk.
- Writes are atomic (temp file, then rename). Saving never overwrites a file changed on disk since it was opened; it reports a conflict.
- Theme tokens from `cx.theme()` only; light and dark both work.
- Autosave debounce 1000 ms; undo coalescing window 1000 ms (same as `TextField`'s `COALESCE`); undo depth 200 entries.
- Before done: `cargo fmt --all`, `cargo clippy -p diana-core -p diana-app` clean, `cargo test --workspace` passes. Say explicitly what could not be run (GUI, mouse, IME).
- Never touch real notes in tests or dev runs: use `tempfile` directories, or a temp vault passed as `cargo run -p diana-app -- <dir>`.

## Review Focus

1. A CRLF file with a BOM: type one character, save. Only that character changes; BOM and CRLF stay (Task 4, Task 9).
2. Pasting text containing `\r\n` or lone `\r` into a CRLF file: line endings must not double or leak into the buffer (Task 1).
3. Undo back to the saved text must show "saved", and undo after a save must show "unsaved" (Task 5).
4. Switching notes within the autosave debounce must flush the edit to the old note, never the newly opened one (Task 9).
5. Emoji, combining marks and Chinese text: backspace removes one grapheme, and IME offsets (UTF-16) round-trip with byte offsets (Task 2).

---

## File structure

```
crates/diana-core/src/
  buffer.rs      Selection, Edit, Buffer                    (Task 1)
  motion.rs      grapheme/word/line moves, UTF-16 offsets    (Task 2)
  history.rs     EditKind, History (undo/redo, coalescing)   (Task 3)
  document.rs    Document: file format, editing commands, saved state (Tasks 4, 5)
  vault.rs       + read_bytes, current_hash, write_checked, create_note (Task 6)
  lib.rs         exports
crates/diana-app/src/
  editor/mod.rs      Editor entity, actions, key bindings, events        (Tasks 7, 8)
  editor/layout.rs   shaping cache, hit testing, visual-line moves       (Task 7)
  editor/element.rs  EditorElement: prepaint/paint, scroll, caret        (Task 7)
  editor/input.rs    EntityInputHandler (typing, IME)                    (Task 8)
  workspace.rs       owns open note + editor + save state                (Tasks 7, 10, 11, 12)
```

---

### Task 1: Selection, Edit, Buffer

**Files:**
- Create: `crates/diana-core/src/buffer.rs`
- Modify: `crates/diana-core/src/lib.rs` (add `mod buffer;` and `pub use buffer::{Buffer, Edit, Selection};`)

**Interfaces:**
- Produces:
  - `pub struct Selection { pub anchor: usize, pub head: usize }` (byte offsets), `Selection::caret(at: usize) -> Selection`, `range(&self) -> Range<usize>`, `is_empty(&self) -> bool`, `reversed(&self) -> bool`.
  - `pub struct Edit { pub range: Range<usize>, pub old: String, pub new: String }`; `range` is in pre-edit coordinates; `Edit::inverse(&self) -> Edit` has range `start..start + new.len()` with `old` and `new` swapped.
  - `pub struct Buffer`; `Buffer::new(text: impl Into<String>) -> Buffer` (stores text as given), `as_str(&self) -> &str`, `len(&self) -> usize`, `replace(&mut self, range: Range<usize>, new: &str) -> Edit`, `apply(&mut self, edit: &Edit)`.

- [ ] **Step 1: Write the failing tests** in `buffer.rs`:
  - `replace_inserts_and_returns_edit`: `Buffer::new("abc").replace(1..1, "X")` leaves `"aXbc"` and returns `Edit { range: 1..1, old: "", new: "X" }`.
  - `replace_deletes_range`: `replace(0..2, "")` on `"abc"` leaves `"c"`, edit `old == "ab"`.
  - `replace_normalizes_newlines_in_new_text`: replacing with `"a\r\nb\rc"` stores `"a\nb\nc"`, and `edit.new == "a\nb\nc"`.
  - `inverse_restores_text`: apply `edit.inverse()` after a replace and the buffer text equals the original.
  - `selection_helpers`: `Selection { anchor: 5, head: 2 }` has `range() == 2..5`, `reversed() == true`, `is_empty() == false`; `Selection::caret(3).is_empty()`.
- [ ] **Step 2: Run** `cargo test -p diana-core buffer` — expect FAIL (items not defined).
- [ ] **Step 3: Implement** the interface above. `replace` normalizes `\r\n` and lone `\r` to `\n` in `new` before applying; ranges must be on char boundaries (`debug_assert!`).
- [ ] **Step 4: Run** `cargo test -p diana-core buffer` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): text buffer with edits and selection`.

---

### Task 2: Motion and UTF-16 offsets

**Files:**
- Create: `crates/diana-core/src/motion.rs`
- Modify: `crates/diana-core/Cargo.toml` (add `unicode-segmentation = "1.13.3"`), `lib.rs` (`pub mod motion;`)

**Interfaces:**
- Produces (free functions, byte offsets in `&str`, all clamp to `0..=text.len()`):
  `prev_grapheme(text, idx) -> usize`, `next_grapheme(text, idx) -> usize`, `prev_word(text, idx) -> usize`, `next_word(text, idx) -> usize`, `word_range_at(text, idx) -> Range<usize>`, `line_range(text, idx) -> Range<usize>` (hard line without its `\n`), `utf16_from_byte(text, byte) -> usize`, `byte_from_utf16(text, utf16) -> usize`.
- Word rules: use `split_word_bound_indices`; `prev_word`/`next_word` skip segments with no alphanumeric char and land on a segment boundary; `word_range_at` returns the segment containing `idx` (for whitespace or punctuation, that run).

- [ ] **Step 1: Write the failing tests**:
  - `grapheme_moves_over_emoji_and_combining`: with `"a👍🏽é"` (where `é` is `e` + U+0301), `next_grapheme` from 1 returns the end of the emoji with its skin-tone modifier, and `prev_grapheme` from the end returns the start of `é` cluster.
  - `word_moves_ascii`: `next_word("hello  world", 0) == 5`, `next_word("hello  world", 5) == 12`, `prev_word("hello  world", 12) == 7`, `prev_word("hello  world", 7) == 0`.
  - `word_moves_cjk_make_progress`: for `"你好，世界"`, repeated `next_word` from 0 strictly increases, lands only on char boundaries, and reaches `len()`; likewise `prev_word` back to 0. (If unicode-segmentation 1.13 segments differently than one-ideograph-per-word, keep this property-style assertion.)
  - `word_range_at_selects_word_and_gap`: `word_range_at("foo bar", 5) == 4..7`, `word_range_at("foo  bar", 4) == 3..5`.
  - `line_range_excludes_newline`: `line_range("ab\ncd\n", 4) == 3..5`; at `len()` of `"ab\n"` returns `3..3`.
  - `utf16_round_trip`: for `"a😀b"` (😀 is 2 UTF-16 units, 4 bytes), `utf16_from_byte(t, 5) == 3`, `byte_from_utf16(t, 3) == 5`; an offset in the middle of the surrogate pair maps back to the char start.
- [ ] **Step 2: Run** `cargo test -p diana-core motion` — expect FAIL.
- [ ] **Step 3: Implement** with `unicode-segmentation`'s `grapheme_indices(true)` and `split_word_bound_indices()`.
- [ ] **Step 4: Run** `cargo test -p diana-core motion` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): grapheme, word and UTF-16 motion helpers`.

---

### Task 3: History

**Files:**
- Create: `crates/diana-core/src/history.rs`
- Modify: `lib.rs` (`mod history; pub use history::{EditKind, History};`)

**Interfaces:**
- Consumes: `Buffer`, `Edit`, `Selection` (Task 1).
- Produces:
  - `pub enum EditKind { Insert, Delete, Other }`.
  - `History::new() -> History`.
  - `record(&mut self, edit: Edit, before: Selection, after: Selection, kind: EditKind, now: Instant)`: starts a new entry, unless `kind` is `Insert`/`Delete`, equals the previous entry's kind, is within 1000 ms of the previous record, and the previous entry's `after` is `before` (adjacent typing); then it joins that entry. `Other` always starts a new entry. Recording clears redo. Keeps at most 200 entries.
  - `extend_last(&mut self, edit: Edit, after: Selection)`: append an edit to the last entry (used for one IME composition). No-op when empty.
  - `break_group(&mut self)`: the next `record` starts a new entry (call on cursor moves).
  - `undo(&mut self, buffer: &mut Buffer) -> Option<Selection>`, `redo(...) -> Option<Selection>`: apply an entry's inverses in reverse order (forward on redo) and return the selection before (after) the entry.
  - `can_undo(&self) -> bool`, `can_redo(&self) -> bool`, `clear(&mut self)`.

- [ ] **Step 1: Write the failing tests** (helper that applies `buffer.replace` and records):
  - `undo_redo_round_trip`: type "a", "b" (500 ms apart) → one undo restores `""`; redo gives `"ab"`.
  - `typing_after_gap_is_new_entry`: two inserts 1500 ms apart need two undos.
  - `other_kind_never_joins`: two `Other` edits need two undos.
  - `break_group_splits_typing`.
  - `non_adjacent_typing_is_new_entry`: second insert not at the previous `after` caret.
  - `new_edit_clears_redo`.
  - `extend_last_undoes_as_one`: record + `extend_last` undone together.
  - `depth_is_capped_at_200`: 250 `Other` edits allow exactly 200 undos.
  - `undo_returns_selection_before`.
- [ ] **Step 2: Run** `cargo test -p diana-core history` — expect FAIL.
- [ ] **Step 3: Implement** with entries `{ edits: Vec<Edit>, before: Selection, after: Selection, kind, at: Instant }`.
- [ ] **Step 4: Run** `cargo test -p diana-core history` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): undo history with coalescing`.

---

### Task 4: Document — file format and saved state

**Files:**
- Create: `crates/diana-core/src/document.rs`
- Modify: `lib.rs` (`mod document; pub use document::{Document, DocumentError, Eol, content_hash};`)

**Interfaces:**
- Consumes: `Buffer`, `Selection`, `History`.
- Produces:
  - `pub enum Eol { Lf, CrLf }`; `pub enum DocumentError { InvalidUtf8 }` (`thiserror`).
  - `pub fn content_hash(bytes: &[u8]) -> u64` (stable within a run; `std::hash::DefaultHasher`).
  - `Document::from_bytes(bytes: &[u8]) -> Result<Document, DocumentError>`: strips a UTF-8 BOM, picks `Eol::CrLf` when CRLF occurs at least as often as lone LF (mixed files: majority wins, ties go to CrLf only if CRLF count > 0), normalizes the buffer to `\n`, records `disk_hash = content_hash(bytes)` and the saved text. Starts with `Selection::caret(0)`.
  - `Document::new_empty() -> Document` (LF, no BOM, hash of empty bytes).
  - `text(&self) -> &str`, `selection(&self) -> Selection`, `eol(&self) -> Eol`, `has_bom(&self) -> bool`.
  - `to_bytes(&self) -> Vec<u8>`: BOM + text with `\n` expanded to the file's EOL. If `!is_modified()` this returns the **original bytes** (kept in the struct), so an unmodified file is byte-identical even when its endings were mixed.
  - `is_modified(&self) -> bool`: current text differs from the saved text.
  - `disk_hash(&self) -> u64`; `mark_saved(&mut self, bytes_written: &[u8], new_hash: u64)`: sets saved text to the current text, remembers `bytes_written` as the new original bytes and `new_hash`.

- [ ] **Step 1: Write the failing tests**:
  - `plain_lf_file`: `from_bytes(b"a\nb\n")` → text `"a\nb\n"`, `Eol::Lf`, no BOM, `to_bytes() == b"a\nb\n"`, not modified.
  - `bom_and_crlf_are_stripped_and_restored`: bytes `EF BB BF` + `"a\r\nb"`: buffer text `"a\nb"`, `has_bom()`, `Eol::CrLf`; after replacing `1..1` with `"X"` (use `Buffer` via a test-only helper or the Task 5 API once available; in this task use a `#[cfg(test)] fn set_text_for_test`), `to_bytes()` is BOM + `"aX\r\nb"`.
  - `unmodified_mixed_endings_round_trip`: `b"a\r\nb\nc"` loads and `to_bytes()` returns identical bytes.
  - `invalid_utf8_is_an_error`: `from_bytes(&[0xFF, 0xFE, 0x41])` → `DocumentError::InvalidUtf8`.
  - `empty_file`: `from_bytes(b"")` → text `""`, `to_bytes() == b""`.
  - `no_trailing_newline_is_preserved`.
  - `mark_saved_updates_state`: after `mark_saved`, `disk_hash()` is the new hash and `is_modified()` is false.
- [ ] **Step 2: Run** `cargo test -p diana-core document` — expect FAIL.
- [ ] **Step 3: Implement** as specified. Keep `original_bytes: Vec<u8>` for the unmodified fast path.
- [ ] **Step 4: Run** `cargo test -p diana-core document` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): document with BOM and line-ending preservation`.

---

### Task 5: Document — editing commands

**Files:**
- Modify: `crates/diana-core/src/document.rs`

**Interfaces:**
- Consumes: `motion::*`, `History`, `EditKind`.
- Produces (all on `Document`; `now: Instant` is a parameter so tests control time):
  - `set_selection(&mut self, s: Selection)` (also `history.break_group()`); `select_all(&mut self)`.
  - `replace(&mut self, range: Range<usize>, text: &str, kind: EditKind, now: Instant)`: edit, record with `before` = current selection and `after` = caret after the inserted (normalized) text; selection becomes `after`.
  - `insert(&mut self, text: &str, now: Instant)`: replaces the selection, kind `Insert` for plain typing text without a newline and for a single character, `Other` for anything containing `\n` or longer than one grapheme (paste).
  - `backspace(&mut self, now)`, `delete_forward(&mut self, now)`, `delete_word_backward(&mut self, now)`, `delete_word_forward(&mut self, now)`: delete the selection when non-empty; otherwise one grapheme or one word; kind `Delete`.
  - Moves, each with `extend: bool` (extend keeps the anchor): `move_left`, `move_right`, `move_word_left`, `move_word_right`, `move_line_start`, `move_line_end`, `move_doc_start`, `move_doc_end`. With a non-empty selection and `extend == false`, left/right collapse to the selection's start/end.
  - `undo(&mut self) -> bool`, `redo(&mut self) -> bool` (restore text and selection).
  - IME support: `replace_marked(&mut self, range: Range<usize>, text: &str, now: Instant, first: bool)`: when `first` records a new `Other` entry, otherwise `extend_last`.
- Selected text for copy/cut is `text()[selection().range()]`; the app does the clipboard work.

- [ ] **Step 1: Write the failing tests**:
  - `typing_and_backspace`; `backspace_removes_whole_grapheme` (emoji with modifier and `e`+U+0301 each go in one press); `delete_forward_at_end_is_noop`.
  - `backspace_with_selection_deletes_selection`.
  - `word_delete_and_move`: `"hello world"` caret at end, `delete_word_backward` → `"hello "`.
  - `left_right_collapse_selection`; `extend_keeps_anchor`; `line_start_end_use_hard_lines`.
  - `paste_with_crlf_is_normalized`: `insert("a\r\nb", now)` into a CRLF document gives buffer `"a\nb"`, and `to_bytes()` writes `"a\r\nb"` (no `\r\r\n`).
  - `modified_tracks_text_not_history` (Review Focus 3): edit → `is_modified()`; `mark_saved`; `is_modified()` false; edit → true; `undo()` → false again (text equals saved); `undo()` past the saved point → true.
  - `undo_redo_restore_selection`.
  - `ime_composition_is_one_undo_step`: `replace_marked(first = true)` then two updates with `first = false`, one `undo()` restores the pre-composition text.
- [ ] **Step 2: Run** `cargo test -p diana-core document` — expect FAIL.
- [ ] **Step 3: Implement** on top of `Buffer::replace`, `History::record` and the `motion` functions.
- [ ] **Step 4: Run** `cargo test -p diana-core` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): document editing commands`.

---

### Task 6: Vault — byte I/O, checked write, create note

**Files:**
- Modify: `crates/diana-core/src/vault.rs`; tests in the same file using `tempfile`.

**Interfaces:**
- Consumes: `content_hash` (Task 4).
- Produces:
  - `VaultError::Conflict(PathBuf)` (message: "file changed on disk: {path}").
  - `Vault::read_bytes(&self, note: &Note) -> Result<Vec<u8>, VaultError>`.
  - `Vault::current_hash(&self, note: &Note) -> Result<u64, VaultError>` (hash of the file now on disk).
  - `Vault::write_checked(&self, note: &Note, bytes: &[u8], expected_hash: u64) -> Result<u64, VaultError>`: if the file's current hash differs from `expected_hash`, return `Conflict` without writing; otherwise atomic write (temp file `*.md.tmp` + rename) and return `content_hash(bytes)`. A missing file counts as a conflict.
  - `Vault::create_note(&self, folder: &Path) -> Result<Note, VaultError>`: creates an empty `Untitled.md`, or `Untitled 2.md`, `Untitled 3.md`… using `OpenOptions::create_new` so it never overwrites; returns the `Note` (title is the stem). `folder` must be inside the vault root, else `VaultError::Missing(folder)`.
  - The existing `read` and `write` stay.

- [ ] **Step 1: Write the failing tests** (temp dir vault):
  - `write_checked_writes_when_hash_matches`: returns the new hash; file bytes equal.
  - `write_checked_rejects_external_change`: modify the file between read and write → `Conflict`, file unchanged, no `.tmp` left.
  - `write_checked_missing_file_is_conflict`.
  - `current_hash_matches_content_hash_of_read_bytes`.
  - `create_note_picks_unused_names`: first `Untitled`, then `Untitled 2`, existing user file untouched; file is empty.
  - `create_note_outside_vault_is_rejected`.
- [ ] **Step 2: Run** `cargo test -p diana-core vault` — expect FAIL.
- [ ] **Step 3: Implement**. Compare-then-rename has a small race window; note that in a doc comment.
- [ ] **Step 4: Run** `cargo test -p diana-core` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): checked writes and note creation`.

---

### Task 7: Editor display — layout, paint, caret, scroll, wired into the note pane

**Files:**
- Create: `crates/diana-app/src/editor/mod.rs`, `layout.rs`, `element.rs`
- Modify: `crates/diana-app/src/main.rs` (`mod editor;`, call `editor::init(cx)`), `crates/diana-app/src/workspace.rs`

**Interfaces:**
- Consumes: `Document`, `Selection`, `motion::line_range`.
- Produces:
  - `pub struct Editor` (gpui entity): fields `doc: Document`, `mono: bool`, `focus: FocusHandle`, scroll offset, cached layout, `last_bounds`. `Editor::new(doc: Document, mono: bool, cx: &mut Context<Self>) -> Editor`; `doc(&self) -> &Document`; `set_mono(&mut self, mono: bool, cx)`. Implements `Render`, `Focusable`, `EventEmitter<EditorEvent>` with `pub enum EditorEvent { Changed }` (emitted in Task 8).
  - `pub fn init(cx: &mut App)` registers key bindings (filled in Task 8).
  - `layout.rs`: `EditorLayout` built from `(text, width, font, mono)`: per hard line, a cached shaped `WrappedLine` keyed by the line's text, wrap width and font; only the lines that changed are re-shaped. Methods: `position_for_index(byte) -> Point<Pixels>`, `index_for_position(Point<Pixels>) -> usize`, `index_above(byte, x) -> usize`, `index_below(byte, x) -> usize` (visual lines, wrapped rows count), `total_height()`. Each line carries its own `line_height`, always the same value in step 1; the structure must allow different heights per line (step 2 headings).
  - `element.rs`: `EditorElement` paints only lines intersecting the viewport, the selection as filled quads, the caret (visible when focused), and scrolls to keep the caret visible after edits. Follow `text_field/element.rs` for `shape_text`, painting and `PaintQuad` use.
  - Workspace: replace `text: Option<String>` with `open: Option<OpenNote { note: Note, editor: Entity<Editor> }>`. `select_note` reads with `vault.read_bytes` on the background executor, builds `Document::from_bytes`, then creates the editor entity (stale loads are discarded as today). Load failures (including `InvalidUtf8`) go to `status`. The note pane shows the editor inside the existing scroll column area; Source mode: Consolas 13 px, line height 21 px (current values); Live mode: `type_scale::BODY_LARGE`, `mono = false`. The outline and word count read `editor.doc().text()`.

- [ ] **Step 1: Implement** the three editor files and the workspace wiring as above; scrolling uses the mouse wheel and the note area's existing scroll behaviour replaced by the editor's own scroll offset (no nested scroll containers).
- [ ] **Step 2: Add unit tests** for any pure helpers you extract (for example clamping scroll, row/column math) with `#[test]`; layout needing a `Window` is checked in Step 3.
- [ ] **Step 3: Verify manually**: create a temp vault with a short note, a 2000-line note and a note with one 5000-character line; run `cargo run -p diana-app -- <temp dir>`. Expected: each note shows its text; wrapping works; wheel scroll is smooth on the long note; with a click-less focus (Tab or programmatic focus) the caret is visible; resizing the window re-wraps. Also confirm the 2000-line note scrolls without noticeable lag (only visible lines are shaped and painted).
- [ ] **Step 4: Run** `cargo fmt --all && cargo clippy -p diana-core -p diana-app && cargo test --workspace` — expect clean.
- [ ] **Step 5: Commit** `feat(app): editor display with caret and scrolling`.

---

### Task 8: Keyboard, typing and IME

**Files:**
- Create: `crates/diana-app/src/editor/input.rs`
- Modify: `crates/diana-app/src/editor/mod.rs`, `element.rs`

**Interfaces:**
- Consumes: `Document` commands (Task 5), `EditorLayout::index_above/index_below`.
- Produces: `actions!(diana_editor, [...])` and `editor::init` bindings for: Backspace, Delete, Left, Right, Up, Down, SelectLeft/Right/Up/Down, WordLeft/Right, SelectWordLeft/Right, DeleteWordBackward/Forward, Home, End, SelectHome, SelectEnd (display rows), DocStart, DocEnd, SelectDocStart/End, PageUp/PageDown (+ select variants), SelectAll, Enter (inserts `\n`), Tab (inserts two spaces), Copy, Cut, Paste (clipboard text goes through `Document::insert`), Undo (Ctrl+Z), Redo (Ctrl+Y and Ctrl+Shift+Z). Bindings are scoped with the editor's key context so they do not clash with `TextField`.
  - `impl EntityInputHandler for Editor`: all five required methods plus `bounds_for_range` and `character_index_for_point`, converting between UTF-16 and bytes with `motion::utf16_from_byte` / `byte_from_utf16`; `replace_and_mark_text_in_range` uses `Document::replace_marked`; `marked_range: Option<Range<usize>>` is cleared on commit. Pattern: `text_field/mod.rs` lines 753-881.
  - Every edit calls `cx.emit(EditorEvent::Changed)` and `cx.notify()`; moves call `set_selection` and notify; the viewport scrolls to reveal the caret.
  - Up/Down keep a remembered x column across consecutive vertical moves.

- [ ] **Step 1: Write failing tests** with `#[gpui::test]` and `TestAppContext` for action logic that does not need layout: typing via `replace_text_in_range`, Backspace, Undo/Redo, SelectAll, Copy/Cut/Paste through the test clipboard, `EditorEvent::Changed` emitted on edits and not on moves. If gpui 0.2.2's test support cannot construct the entity headlessly, record that in the report and cover the same behaviour in `diana-core` (already done in Task 5) plus Step 4.
- [ ] **Step 2: Run** `cargo test -p diana-app editor` — expect FAIL.
- [ ] **Step 3: Implement** actions, bindings and the input handler.
- [ ] **Step 4: Verify manually** in a temp vault: type English and Chinese (system IME: composition underline shows, commit works, one Ctrl+Z undoes the whole composition); Ctrl+Left/Right move by word; Up/Down across wrapped rows keep the column; Home/End use display rows; PageUp/PageDown scroll; Ctrl+Z/Ctrl+Y; copy/cut/paste with CRLF text from another app; Backspace deletes an emoji in one press.
- [ ] **Step 5: Run** `cargo fmt --all && cargo clippy -p diana-core -p diana-app && cargo test --workspace` — expect clean.
- [ ] **Step 6: Commit** `feat(app): editor keyboard, typing and IME`.

---

### Task 9: Saving — autosave, flush, status

**Files:**
- Modify: `crates/diana-app/src/workspace.rs`, `crates/diana-app/src/editor/mod.rs` (expose nothing new beyond events)

**Interfaces:**
- Consumes: `Vault::write_checked`, `Document::{to_bytes, is_modified, disk_hash, mark_saved}`, `EditorEvent::Changed`.
- Produces in `Workspace`: `SaveState { Saved, Dirty, Saving, Failed(SharedString), Conflict }` stored with `OpenNote`; `fn schedule_save(&mut self, cx)` (debounce 1000 ms; each `Changed` restarts the timer); `fn flush_save(&mut self, cx)` (cancels the timer and saves now); `fn save_now(&mut self, cx)`.
  - Saving: copy `to_bytes()` and `disk_hash()` on the UI thread, run `write_checked` on the background executor with the note's own `Note` and `Vault` clone captured at call time, then on return `mark_saved` only if the editor is still the same entity and its bytes still equal what was written; otherwise stay `Dirty` and save again.
  - `Conflict` is set when `write_checked` returns `VaultError::Conflict`; other errors set `Failed(message)` and show in `status`; `Failed` retries on the next change or flush.
  - Flush points: `select_note` (before replacing the open note), window deactivation, window close (`on_window_closed` / quit path), and Ctrl+S (bind `Save`, same as flush).
  - The title area shows a small state label: "Saved", "Unsaved", "Saving…", "Save failed", "File changed on disk" (use existing text styles; no new library component).
  - An unmodified note is never written (`is_modified()` false → state stays `Saved`, no write).

- [ ] **Step 1: Write failing tests** for the save state machine as a pure type if extracted (for example `SaveState::on_changed`, `on_saved(matched: bool)`) in `diana-app`, covering: change while saving ends `Dirty`; saved with matching bytes ends `Saved`; conflict is sticky until resolved. Anything not extractable is verified in Step 3.
- [ ] **Step 2: Run** `cargo test -p diana-app` — expect FAIL.
- [ ] **Step 3: Implement**, then verify manually in a temp vault: edit then wait 1 s → file on disk updated and label shows "Saved"; edit and immediately click another note → the old note's file contains the edit, the new note is unchanged (Review Focus 4); open a CRLF+BOM file, type one character, wait, compare bytes with the original: only that character differs (Review Focus 1); open a note and close the window without editing → the file's modified time is unchanged; edit a note and close the window within 1 s → edit saved.
- [ ] **Step 4: Run** `cargo fmt --all && cargo clippy -p diana-core -p diana-app && cargo test --workspace` — expect clean.
- [ ] **Step 5: Commit** `feat(app): autosave with flush on switch, blur and close`.

---

### Task 10: External changes and the conflict dialog

**Files:**
- Modify: `crates/diana-app/src/workspace.rs`

**Interfaces:**
- Consumes: `Vault::current_hash`, `Vault::read_bytes`, `Document::{disk_hash, is_modified}`, the library's `Dialog` (read `material-for-gpui/src/components/dialog.rs` and `examples/gallery.rs` for usage; it must live in a non-scrolling `relative()` ancestor).
- Produces: `fn check_external(&mut self, cx)`, run when the window becomes active and when a note is selected: compare `current_hash` with `disk_hash()` in the background.
  - Hash differs and the document is **not** modified: silently reload (`read_bytes` → `Document::from_bytes`, keep the caret offset clamped to the new length).
  - Hash differs and the document **is** modified: `SaveState::Conflict`, open the dialog "File changed on disk" with two actions: **Reload from disk** (discard the unsaved edits) and **Keep editing** (dialog closes; the state stays `Conflict` and autosave stays paused). No overwrite option. In `Conflict`, the title label says "File changed on disk"; choosing **Reload from disk** reloads and returns to `Saved`.
  - A `write_checked` conflict (Task 9) opens the same dialog.
  - If the file was deleted, show the dialog text "The file was removed from disk" with the same two actions, where **Reload** is replaced by **Close note**.

- [ ] **Step 1: Implement** the above; extract the decision (`fn external_action(modified: bool, disk_changed: bool) -> ExternalAction`) as a pure function with unit tests for the four combinations.
- [ ] **Step 2: Run** `cargo test -p diana-app` — expect PASS.
- [ ] **Step 3: Verify manually**: open a note; edit it in another editor and save; return to Diana with no unsaved edits → text updates silently. Type in Diana, edit the file externally, return → dialog appears; **Keep editing** leaves text and stops autosave; **Reload from disk** loads the external text. Try to trigger a save into the conflict → file is never overwritten.
- [ ] **Step 4: Commit** `feat(app): external change detection and conflict dialog`.

---

### Task 11: Mouse — click, double and triple click, drag, auto-scroll

**Files:**
- Modify: `crates/diana-app/src/editor/mod.rs`, `element.rs`, `layout.rs`

**Interfaces:**
- Consumes: `EditorLayout::index_for_position`, `motion::{word_range_at, line_range}`, `Document::set_selection`.
- Produces: mouse handlers on the editor: mouse down sets the caret (shift extends), double click selects the word, triple click selects the hard line including its newline when present, drag extends from the anchor (word-wise after a double click, line-wise after a triple click), and while dragging past the top or bottom edge the view scrolls continuously (a timer or frame-driven task that stops on mouse up). Clicking focuses the editor. Mouse selection ends any undo coalescing group (`set_selection` does that).

- [ ] **Step 1: Extract and test** the pure click logic: `fn click_selection(text: &str, index: usize, click_count: usize, extend_from: Option<Selection>) -> Selection` with tests: count 1 → caret; count 2 on `"foo bar"` index 5 → `4..7`; count 3 → the whole line; shift-click keeps the anchor.
- [ ] **Step 2: Run** `cargo test -p diana-app click` — expect FAIL, then implement, then PASS.
- [ ] **Step 3: Verify manually** (temp vault, 2000-line note): click places the caret on the right character in wrapped and unwrapped lines and in Chinese text; double and triple click; drag-select within view; drag past the bottom edge scrolls and keeps selecting, and stops when the button is released.
- [ ] **Step 4: Run** `cargo fmt --all && cargo clippy -p diana-core -p diana-app && cargo test --workspace` — expect clean.
- [ ] **Step 5: Commit** `feat(app): editor mouse selection`.

---

### Task 12: New note button, docs, final check

**Files:**
- Modify: `crates/diana-app/src/workspace.rs`, `AGENTS.md`, `docs/markdown-format.md` (only if section 9 hints drift from the code)

**Interfaces:**
- Consumes: `Vault::create_note`, `Workspace::reload`, `select_note`.
- Produces: the **New** FAB creates a note in the folder of the selected note (the vault root when none is selected) via `create_note` on the background executor, reloads the tree, expands that folder, selects the new note and focuses the editor; a failure shows in `status`. The title area shows the note's file name, as today.

- [ ] **Step 1: Implement** the button handler. Test pure folder choice (`fn target_folder(selected: Option<&Note>, vault_root: &Path) -> PathBuf`) with unit tests: selected note in `Work/Projects` → that folder; none → root.
- [ ] **Step 2: Update `AGENTS.md`**: the planned layout lists `buffer`, `motion`, `history`, `document` in `diana-core` and the `editor/` module in `diana-app`; add the editor's key bindings and the "unmodified notes are not written; saves check the disk hash" rule to the architecture notes; mark step 1 of the editor as done.
- [ ] **Step 3: Verify manually**: New creates `Untitled.md`, then `Untitled 2.md`; the new note opens, is focused, typing saves; no existing file is touched.
- [ ] **Step 4: Run the full check**: `cargo fmt --all`, `cargo clippy -p diana-core -p diana-app`, `cargo test --workspace`. Report explicitly which behaviours were verified only by hand (mouse, IME, drag auto-scroll, painting) and which tests cover the rest.
- [ ] **Step 5: Commit** `feat(app): new note button and editor docs`.
