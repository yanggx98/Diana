# Editor Step 3: Block Elements — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In Live mode render code blocks, lists, block quotes, horizontal rules, tables and images in place, and make Enter, Tab and Shift+Tab behave well in lists.

**Architecture:** As in step 2, `diana-core` knows the structure and says what each line looks like as plain data (indent level, gutter text, quote depth, code block, rule, table cells, image), with no pixels and no UI. The editor layout turns that data into geometry (indent, bars, backgrounds, column widths, image boxes) and paints it. Editing stays on the source text: the line holding the caret shows its source, every other line shows its rendered form.

**Tech Stack:** Rust 2024, gpui 0.2.2, `pulldown-cmark` 0.13 (already a dependency), `unicode-segmentation`. Images load through gpui's asset loader.

**Spec:** [docs/superpowers/specs/2026-11-26-editor-design.md](../specs/2026-11-26-editor-design.md) section 5.7 step 3, and [docs/markdown-format.md](../../markdown-format.md). Builds on [step 1](2026-11-26-editor-step1-source-editor.md) and [step 2](2026-11-26-editor-step2-live-inline.md), both done.

**Commits:** the steps end in a commit. Commit only if the user has authorized commits in the session; otherwise leave the work uncommitted and say so.

## Global Constraints

- gpui `0.2.2`; read gpui sources and `crates/diana-app/src/editor/` before changing them. For images read gpui's `elements/img.rs` (`ImageAssetLoader`, `ImageSource`), `Window::use_asset` and `Window::paint_image`; do not invent APIs from memory.
- `diana-core` has no gpui dependency and speaks in levels and strings, never pixels. `diana-app/src/editor/` depends only on `gpui` and `diana-core` (a test enforces that it does not name the UI component library); new colors go through `editor::Palette`, set by `workspace.rs`.
- The buffer is the only source of truth. Rendering, caret moves, clicks and mode switches never change the text; only an explicit edit does. Copy and cut use source text.
- Reveal rule (extends step 2): a line shows its source (all markers, no gutter, no cells, no image) while the selection touches it; every other line of the same block shows its rendered form. Code block content is always source; its fence lines are always shown, dimmed.
- Code blocks (fenced and indented) and raw HTML are never parsed for inline Markdown. Lines that are not recognised blocks render exactly as in step 2.
- Never hide text that is not part of a recognised block: `-text`, `1.5 meters`, `|` outside a real table stay as typed (a `>` directly followed by text is a valid CommonMark quote and is rendered as one).
- List indentation unit: the width of the first indentation found in the file (2 spaces if there is none), as `docs/markdown-format.md` section 8.2 says. Ordered lists keep the numbers as written; Enter continues with the next number.
- Table cells are edited as source on the line holding the caret. No structural table editing and no automatic column alignment of the source, so only bytes the user typed change.
- Images: only local files, resolved against the folder of the note (`%20` decoded), never fetched from the network. Loading is asynchronous, never blocks the UI, and a missing, unreadable or invalid image shows its alt text as a placeholder.
- Layout cost stays proportional to what is on screen (lazy shaping from steps 1-2); block structure is parsed once per text version.
- Before done: `cargo fmt --all`, `cargo clippy -p diana-core -p diana-app --all-targets` clean, `cargo test --workspace` passes. Say what was verified only by hand. Dev runs use a temp vault, never real notes.

## Review Focus

1. Text that only looks like a block stays visible and unstyled: `-text`, `1.5 meters`, `#tag`, a `|` in a paragraph, a `---` line directly under a paragraph (a setext heading, not a rule) (Tasks 1, 2).
2. Enter on an empty list item leaves the list (no stray marker), continues nested, ordered and task items with the right marker, and does nothing special inside a code block (Task 3).
3. Tab and Shift+Tab never change non-list lines, never go below column 0, and handle a selection that mixes list and non-list lines (Task 3).
4. Tables with CJK or emoji cells, rows with missing or extra cells, escaped pipes (`\|`) and pipes inside code spans neither crash nor change the source (Tasks 1, 6).
5. A missing, unreadable, empty or huge image, a path with spaces (`%20`) and an `http` address show a placeholder or nothing, never panic, never stall the UI and never touch the network (Task 7).

---

## File structure

```
crates/diana-core/src/
  markdown.rs    + block spans (list item, quote, rule, table, image, fences), helpers  (Task 1)
  display.rs     + LineBlock data on LineDisplay                                          (Task 2)
  list_edit.rs   Enter continuation, indent/outdent                                       (Task 3)
  document.rs    + Document::enter, Document::indent                                      (Task 3)
crates/diana-app/src/editor/
  style.rs       + palette colors and block metrics                                       (Task 4)
  layout.rs      per-line x offset and wrap width, block decorations, geometry            (Task 5)
  element.rs     paints gutters, bars, backgrounds, rules                                 (Task 5)
  mod.rs         Enter/Tab/Shift+Tab actions                                              (Task 5)
  table.rs       cell layout and hit testing                                              (Task 6)
  image.rs       image loading and painting                                               (Task 7)
crates/diana-app/src/workspace.rs   palette additions, note folder for images             (Tasks 4, 7)
```

---

### Task 1: Block spans

**Files:**
- Modify: `crates/diana-core/src/markdown.rs`

**Interfaces:**
- Produces (additions to the step-2 API; existing kinds, markers and rules unchanged):
  - `SpanKind` gains `ListItem { ordered: bool, depth: u8 }`, `BlockQuote { depth: u8 }`, `Rule`, `TableRow { header: bool }`, `TableDelimiter`, `Image`.
  - `Span` gains `pub cells: Vec<Range<usize>>` (empty except for `TableRow`; one range per cell, without the pipes and without the padding spaces around the text).
  - `ListItem`: `range` is the whole item (all its lines); `markers` holds one marker over the first line's indentation, bullet or number and the spaces after it, `replacement: None` (the display hides it and draws a gutter instead). `depth` is the nesting level, 0 at the top.
  - `BlockQuote`: `range` the whole quote; one marker per quoted line over all its `>` signs and spaces; `depth` 1 for `>`, 2 for `> >`.
  - `Rule`: `range` the line (`---`, `***` or `___`, spaces allowed), no markers. A `---` under a paragraph is a setext heading, not a rule; frontmatter is not a rule.
  - `TableRow`/`TableDelimiter`: `range` the line without its newline; the delimiter row is `|---|:--:|`. `cells` ranges are on char boundaries; a row with escaped pipes (`\|`) or pipes inside code spans keeps them inside the cell.
  - `Image`: `range` is `![alt](src "title")`; markers `![` and `](src "title")` like a link.
  - `CodeBlock` gains markers for its fence lines when fenced (the opening and closing fence line, without newline); none for an indented block or an unclosed fence's missing closing line.
  - `pub fn table_alignments(text: &str, delimiter: &Span) -> Vec<Align>` with `pub enum Align { Left, Center, Right }` (`:--` left, `:-:` center, `--:` right, plain `---` left).
  - `pub fn image_source(text: &str, span: &Span) -> Option<String>`: the address of an `Image` (same rules as `link_destination` in the editor, which can move here; keep a thin wrapper there).
  - `pub fn indent_unit(text: &str) -> usize`: width of the first indentation of a list line in `text`, 2 if none; tabs count as 4.
- Parse with `Options` plus tables (already on); use `Tag::List`, `Tag::Item`, `Tag::BlockQuote`, `Event::Rule`, `Tag::Table`/`TableHead`/`TableRow`/`TableCell`, `Tag::Image`; read the docs of the installed `pulldown-cmark` for the exact variants.

- [ ] **Step 1: Write the failing tests** (literal offsets):
  - `bullet_and_ordered_items`: `"- a\n  - b\n1. c"` gives three `ListItem`s with depths 0, 1, 0, `ordered` false/false/true, markers over `"- "`, `"  - "`, `"1. "`.
  - `list_item_range_covers_continuation_lines`: `"- a\n  more"` has one item spanning both lines.
  - `task_item_keeps_its_task_span`: `"- [ ] a"` gives both a `ListItem` and the step-2 `Task`.
  - `quote_markers_per_line_and_depth`: `"> a\n> b"` one quote, markers `0..2` and `4..6`; `"> > a"` depth 2 with one marker `0..4`.
  - `rule_is_not_a_setext_heading_or_frontmatter`: `"***"` and `"a\n\n---"` give `Rule`; `"a\n---"` gives none; `"---\nx\n---\ny"` gives `FrontMatter` and no `Rule`.
  - `table_rows_and_cells`: `"| a | b |\n|---|:-:|\n| 1 | 2 |"` gives `TableRow{header:true}`, `TableDelimiter`, `TableRow{header:false}` with cell ranges for `a`, `b`, `1`, `2`; `table_alignments` gives `[Left, Center]`.
  - `table_edge_cases`: a row with a missing cell, a row with an extra cell, `\|` and a `|` inside backticks keep the pipe inside its cell; CJK and emoji cells have char-boundary ranges.
  - `fenced_code_block_markers`: `"```rust\nlet x;\n```"` gives markers over the two fence lines; an indented block and an unclosed fence give the markers they have.
  - `image_span_and_source`: `"![alt](a%20b.png \"t\")"` gives an `Image` with two markers and `image_source == Some("a%20b.png")`.
  - `lookalikes_are_not_blocks`: `"-text"`, `"1.5 meters"`, `"| a |"` alone and `"#tag"` give no list, rule or table spans.
  - `indent_unit_reads_the_first_indentation`: `"- a\n    - b"` gives 4; `"- a"` gives 2; a tab gives 4.
- [ ] **Step 2: Run** `cargo test -p diana-core markdown` — expect FAIL.
- [ ] **Step 3: Implement** the new kinds, the `cells` field (default empty in every existing constructor), the helpers, and update the step-2 code paths that match on `SpanKind` exhaustively.
- [ ] **Step 4: Run** `cargo test -p diana-core` — expect PASS (the step-2 tests must still pass unchanged).
- [ ] **Step 5: Commit** `feat(core): block spans for live rendering`.

---

### Task 2: Block data on display lines

**Files:**
- Modify: `crates/diana-core/src/display.rs`

**Interfaces:**
- Consumes: the spans from Task 1.
- Produces: `LineDisplay` gains `pub block: LineBlock`, where `LineBlock` (`Clone, Debug, Default, PartialEq, Eq`) has:
  - `indent: u8` (list nesting level of the line, for every line of a list item, and for the continuation lines),
  - `gutter: Option<String>` (`"•"` for a bullet, the number with its dot for an ordered item such as `"3."`; only on the item's first line),
  - `quote: u8` (quote depth of the line),
  - `code: CodeLine` (`None`, `Fence`, `Content`),
  - `rule: bool`,
  - `table: Option<TableLine>` with `TableLine { header: bool, delimiter: bool, cells: Vec<LineDisplay> }` (each cell is the step-2 display of that cell's text; empty for the delimiter row),
  - `image: Option<ImageLine { alt: String, source: String }>` (only when the whole line is one image).
- Rules: a block line is *revealed* when the selection touches the line (the line's start and end included): then `block` is `LineBlock::default()` except `code` (still `Fence`/`Content`) and `quote`/`indent` are 0, the text is the source with step-2 inline rules, and markers show as in step 2. Unrevealed: list marker region hidden and `gutter` set; quote markers hidden and `quote` set; fence lines show their source with `marker: true` style, content lines are `block_code` style; a rule line has empty text and `rule: true`; table rows get `table` (their `text` is empty); an image alone on its line gets `image` and empty text, an image inside text shows its alt text in link style. Mapping functions keep working for every non-table line; for table lines they are not used (the line has no caret).
- `shape_key` includes the block data (a different gutter or quote depth is a different shaped line).

- [ ] **Step 1: Write the failing tests** (build spans with `markdown::parse`, call `display_line`):
  - `unrevealed_bullet_hides_the_marker_and_sets_the_gutter`: `"- a"` away from the caret: text `"a"`, gutter `"•"`, indent 0; nested `"  - b"`: indent 1; `"3. c"`: gutter `"3."`.
  - `revealed_item_shows_source`: caret on the line: text is the whole source, gutter `None`, indent 0.
  - `quote_lines`: `"> a"` away: text `"a"`, quote 1; `"> > b"`: quote 2; caret on it: source, quote 0.
  - `rule_line`: `"---"` after a blank line, away: empty text, `rule`; caret on it: `"---"`.
  - `code_block_lines`: fence lines show source with the marker style, content lines `Content` with `block_code` runs and the source text unchanged, even for `**x**` inside; the revealed state does not change them.
  - `table_row_cells`: unrevealed `"| **a** | b |"` gives two cell displays (`"a"` bold, `"b"`); the delimiter row gives `delimiter: true`; revealed row is plain source text with `table: None`.
  - `image_line`: `"![alt](a.png)"` alone: `image` set, empty text; `"see ![alt](a.png)"`: text `"see alt"` with the alt in link style and no `image`.
  - `lookalike_lines_are_plain`: `"-text"`, `"1.5 meters"`, `"a | b"` give the default block data.
  - `shape_key_differs_by_block_data`.
  - the step-2 display tests still pass.
- [ ] **Step 2: Run** `cargo test -p diana-core display` — expect FAIL.
- [ ] **Step 3: Implement** `LineBlock` and the rules; keep lines without block spans on the fast path (no allocation beyond step 2).
- [ ] **Step 4: Run** `cargo test -p diana-core` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): block data on display lines`.

---

### Task 3: List editing

**Files:**
- Create: `crates/diana-core/src/list_edit.rs`
- Modify: `crates/diana-core/src/document.rs`, `lib.rs` (`mod list_edit;`)

**Interfaces:**
- Consumes: `markdown::{parse, indent_unit, SpanKind}`, `Selection`.
- Produces:
  - `pub struct TextEdit { pub range: Range<usize>, pub replacement: String, pub selection: Selection }` (reuse `FormatEdit` from `format.rs` instead if its shape is identical; do not duplicate).
  - `pub fn enter_edit(text: &str, selection: Selection) -> Option<TextEdit>`: `None` means "insert a plain newline". In a list item with a non-empty caret line: inserts `"\n"` plus the indentation of the item plus the next marker (`- `, the next number with the same delimiter, `- [ ] ` after a task item). On an item whose content is empty (only the marker, a task marker counts as empty): removes the marker and leaves an empty line (exits the list), one nesting level at a time when nested (outdent first, exit at depth 0). With a non-empty selection the selection is replaced first. In a quote line: continues `> `; on an empty quote line removes the `> `. Inside a fenced code block, a table row or anywhere else: `None`.
  - `pub fn indent_edit(text: &str, selection: Selection, outdent: bool) -> Option<TextEdit>`: `Some` only when the caret or every selected line touched is a list item line (`- `, `* `, `+ `, `1. ` with optional task marker); each such line gains (or loses, for outdent) one indentation unit (`indent_unit`), keeping the selection on the same text; outdent never goes below column 0 and does nothing on a line without indentation. `None` for non-list lines (the editor then inserts spaces for Tab and does nothing for Shift+Tab).
  - `Document::enter(&mut self, now: Instant)` and `Document::indent(&mut self, outdent: bool, now: Instant)`: apply the edit through `replace` (kind `Other`, one undo step), falling back to `insert("\n")` for `enter`; `indent` returns whether it changed anything.

- [ ] **Step 1: Write the failing tests** (apply the edit to the text and check text and caret):
  - `enter_continues_bullets_numbers_and_tasks`: `"- a|"` → `"- a\n- |"`; `"1. a|"` → `"1. a\n2. |"`; `"9. a|"` → `"9. a\n10. |"`; `"- [x] a|"` → `"- a\n- [ ] |"` style (`"- [x] a\n- [ ] |"`); `"  - a|"` keeps the two spaces.
  - `enter_in_the_middle_of_an_item_splits_it`: `"- ab|cd"` caret between → `"- ab\n- |cd"`.
  - `enter_on_an_empty_item_exits_the_list`: `"- a\n- |"` → `"- a\n|"`; nested `"- a\n  - |"` → `"- a\n- |"`; `"- [ ] |"` exits.
  - `enter_continues_quotes`: `"> a|"` → `"> a\n> |"`; `"> a\n> |"` → `"> a\n|"`.
  - `enter_elsewhere_is_a_plain_newline`: paragraph, table row, inside a fenced block (even when a line there looks like `- x`), `"-text|"` give `None`.
  - `enter_with_a_selection_replaces_it_first`.
  - `tab_indents_list_lines_only`: `"- a|"` → `"  - a|"` (unit 2); with a file whose first indentation is 4 the unit is 4; non-list line gives `None`.
  - `selection_over_several_list_lines`: all three lines indented, selection kept; a selection mixing list and non-list lines gives `None`.
  - `shift_tab_outdents_and_stops_at_zero`: `"    - a"` (unit 2) → `"  - a"`; `"- a"` → `None`/no change.
  - `edits_are_one_undo_step_and_multibyte_safe`: `"- 你好|"` through `Document::enter`, one `undo()` restores text and selection.
- [ ] **Step 2: Run** `cargo test -p diana-core list_edit` — expect FAIL.
- [ ] **Step 3: Implement** `enter_edit`, `indent_edit`, `Document::enter`, `Document::indent`.
- [ ] **Step 4: Run** `cargo test -p diana-core` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): list continuation and indentation`.

---

### Task 4: Palette and block metrics

**Files:**
- Modify: `crates/diana-app/src/editor/style.rs`, `crates/diana-app/src/workspace.rs` (`editor_palette`)

**Interfaces:**
- Produces:
  - `Palette` gains `quote_bar: Hsla`, `code_block_background: Hsla`, `rule: Hsla`, `table_border: Hsla`, `table_header_background: Hsla`, `image_placeholder: Hsla`, all in `Default` and in `bits()` (so a palette change relayouts); `workspace::editor_palette` fills them from the theme (`outline_variant`, `surface_container_highest` at low alpha, `outline_variant`, `outline_variant`, `surface_container_high`, `on_surface_variant`; check names in the theme).
  - Metrics in one place, `pub struct BlockMetrics { pub indent_per_level: Pixels, pub gutter_width: Pixels, pub quote_indent: Pixels, pub quote_bar_width: Pixels, pub code_padding: Pixels, pub rule_thickness: Pixels, pub table_cell_padding: Pixels, pub image_max_height: Pixels }` with `BlockMetrics::new(font_size: Pixels)` scaling from the font size (indent 1.6em, gutter 1.4em, quote indent 1em with a 3px bar, code padding 0.5em, rule 1px, cell padding 0.6em, image max height 28em).
  - `run_for` already styles `block_code` with the mono font and no background; code blocks get their background from the layout (Task 5), so no change there.

- [ ] **Step 1: Write the failing tests**: `palette_bits_change_with_every_color` (changing each new color changes `bits()`), `metrics_scale_with_the_font_size`, the existing style tests unchanged. The guard test that `editor/` does not name the UI component library still passes.
- [ ] **Step 2: Run** `cargo test -p diana-app style` — expect FAIL.
- [ ] **Step 3: Implement** the fields, metrics and the workspace mapping.
- [ ] **Step 4: Run** `cargo test -p diana-app` — expect PASS.
- [ ] **Step 5: Commit** `feat(app): palette and metrics for block rendering`.

---

### Task 5: Block layout, painting and list keys

**Files:**
- Modify: `crates/diana-app/src/editor/layout.rs`, `element.rs`, `mod.rs`

**Interfaces:**
- Consumes: `LineBlock` (Task 2), `BlockMetrics` and the new palette colors (Task 4), `Document::{enter, indent}` (Task 3).
- Produces:
  - `LineLayout` gains `x: Pixels` (left offset of the text: list indent plus gutter plus quote indent), `wrap_width: Pixels` (the width the line is shaped at: editor width minus `x`, minus code padding on both sides for code lines), `pad_top`/`pad_bottom: Pixels` (code block padding on the first and last line of a block, 0 otherwise) and `decoration: Decoration { gutter: Option<WrappedLine>, quote: u8, code: CodeLine, rule: bool }`. A rule line has `height = line_height` and empty shaped text.
  - Geometry functions (`position_for_index`, `index_for_position`, `selection_rects`, `row_range`, `index_above/below`) add and subtract the line's `x` and `y + pad_top`; `selection_rects` keeps using each line's own row height.
  - Painting (`element.rs`): code block backgrounds (one rounded rect per run of consecutive code lines, `code_block_background`, behind the text and the selection), quote bars (`quote_bar`, one per depth, full line height), the gutter glyph at the line's first row (`palette.marker` color for bullets and numbers), rules (a `rule` colored line across the editor width in the middle of the row). Selection and caret are painted over backgrounds.
  - Estimates (`estimate_height`) subtract `x` from the width and add padding for lines that have block data.
  - Actions and keys in `mod.rs`: `Enter` calls `Document::enter` (replacing the plain `insert("\n")`); `Tab` calls `Document::indent(false)` and falls back to inserting the two spaces when it changed nothing; `Shift+Tab` calls `Document::indent(true)` (new `OutdentLine` action bound to `shift-tab`, no fallback). These apply in Live and Source mode alike (the edits work on the source).
- Keep `layout_is_reused_while_the_caret_stays_in_one_span` and the lazy-shaping tests green.

- [ ] **Step 1: Write the failing tests** (`#[gpui::test]`, assert on `layout.lines[i]` fields, `shown`, text and selections, not on pixels):
  - `list_lines_are_indented_and_get_a_gutter`: live `"- a\n  - b\nplain"`, caret on line 3: line 0 `x > 0` and gutter set, line 1 `x` larger than line 0's, line 2 `x == 0`; caret moved onto line 0: its `x == 0`, no gutter, text is the source.
  - `quote_and_code_and_rule_decorations`: `"> q\n\n```\nc\n```\n\n---"`: quote depth on line 0, `code` set on lines 2-4 with `pad_top` only on the first and `pad_bottom` only on the last, `rule` on the last line when the caret is elsewhere.
  - `code_block_text_is_never_hidden_or_restyled`: `"```\n**x**\n```"` shows `"**x**"` on the middle line wherever the caret is.
  - `hit_testing_uses_the_line_offset`: `index_for_position` of a point inside an indented list line's text returns an offset inside that line's source text (use the layout directly: take `position_for_index` of an offset and feed the returned point back).
  - `enter_continues_a_list_through_the_action`: dispatch `Enter` in `"- a"` at the end: text `"- a\n- "`; once more: `"- a\n"`; one `Undo` restores `"- a\n- "`.
  - `tab_and_shift_tab_on_list_and_plain_lines`: `Tab` on `"- a"` indents; on `"x"` inserts two spaces; `Shift+Tab` on `"  - a"` outdents and on `"x"` does nothing; selection over three list lines indents all three.
  - `block_rendering_never_modifies_the_note`: BOM+CRLF fixture with a list, a quote and a fence: toggle modes, move the caret across every line: `is_modified()` false, `to_bytes()` equal to the original.
  - `a_long_note_with_blocks_still_shapes_only_the_screen`.
- [ ] **Step 2: Run** `cargo test -p diana-app editor` — expect FAIL.
- [ ] **Step 3: Implement** the layout fields, geometry offsets, painting, estimates and the three key actions. Shape list lines at `wrap_width` and paint them at `x` so wrapped rows hang under the text; shape the gutter text separately.
- [ ] **Step 4: Run** `cargo test --workspace`, then run the app on a temp vault with a note holding nested lists, tasks, quotes, a fenced block, a rule and a long wrapped list item; verify by hand: bullets and numbers sit left of hanging text, quote bars and code backgrounds line up with the text, the rule spans the width, the caret line switches to source and back without the text jumping, Enter/Tab/Shift+Tab behave, the 3000-line note is still smooth.
- [ ] **Step 5: Run** `cargo fmt --all && cargo clippy -p diana-core -p diana-app --all-targets` — expect clean.
- [ ] **Step 6: Commit** `feat(app): lists, quotes, code blocks and rules in live mode`.

---

### Task 6: Tables

**Files:**
- Create: `crates/diana-app/src/editor/table.rs`
- Modify: `crates/diana-app/src/editor/layout.rs`, `element.rs`

**Interfaces:**
- Consumes: `TableLine` cells (Task 2), `markdown::{table_alignments, SpanKind::TableRow/TableDelimiter}`, the table palette colors and `table_cell_padding`.
- Produces:
  - `table.rs`: `pub struct TableLayout { pub columns: Vec<Pixels>, pub aligns: Vec<Align> }` and `pub fn column_widths(rows: &[Vec<Pixels>], padding: Pixels) -> Vec<Pixels>` (the width of each column is its widest cell plus padding on both sides, so rows with fewer cells still align, extra cells widen extra columns); pure and unit-tested.
  - `LineLayout` for an unrevealed table row holds `cells: Vec<CellLayout { shaped: WrappedLine, x: Pixels, width: Pixels, source: Range<usize> /* offsets in the note */ }>` instead of one shaped line. Cells do not wrap; a cell wider than the editor is clipped at the table's right edge. The line height is the tallest cell plus vertical padding. The delimiter row is drawn as a thin rule and is `line_height / 2` high.
  - The column widths of a table are computed from all the rows of that table, shaped (rows far from the screen are shaped too, tables are small; cap a table at 200 rows for this, beyond that its rows render as plain source).
  - Painting: the header row on `table_header_background`, bold cells (the display already says so), borders in `table_border` between rows and columns, cell text aligned by `Align`.
  - Hit testing: `index_for_position` on a table row finds the cell by x, then the closest index in that cell mapped to the note's source offset through the cell's `LineDisplay`; a click between cells snaps to the nearest cell's start. The caret is never in an unrevealed row, so `position_for_index` for such a line returns the line's top-left.
  - Reveal: a row is revealed (shown as source in the normal text style) when the selection touches it; moving between rows rebuilds only the rows involved.
- Leave the source untouched: there is no structural cell editing and no column auto-alignment.

- [ ] **Step 1: Write the failing tests**: pure tests for `column_widths` (widest cell wins, padding added, ragged rows, empty input) in `table.rs`; gpui tests: `table_rows_render_as_cells_until_the_caret_arrives` (`"| a | b |\n|---|---|\n| 1 | 2 |"` live: with the caret in a paragraph above, row 0 has two cells and row 2 has two cells; caret into row 2: row 2 has no cells and shows its source, row 0 keeps its cells), `delimiter_row_is_half_height`, `clicking_a_cell_places_the_caret_in_its_source` (use `index_for_position` with a point inside the second cell's `x` range: the offset falls in `b`'s source range), `ragged_and_cjk_tables_do_not_panic` (`"| a |\n|---|\n| 你好 | 😀 | extra |\n"`, escaped pipe, pipe in code span), `table_edits_change_only_typed_bytes` (type one character into a cell on the revealed row: the text differs from the original by exactly that character), `a_huge_table_falls_back_to_source` (300 rows: no cells).
- [ ] **Step 2: Run** `cargo test -p diana-app table` — expect FAIL.
- [ ] **Step 3: Implement** `column_widths`, the cell layout, painting and hit testing.
- [ ] **Step 4: Verify by hand**: tables with CJK, an emoji, a ragged row, alignment markers `:--`, `:-:`, `--:`; click into cells; arrow keys move the caret into the next row and that row switches to source; scrolling a note with many tables is smooth.
- [ ] **Step 5: Run** `cargo fmt --all && cargo clippy -p diana-core -p diana-app --all-targets && cargo test --workspace` — expect clean.
- [ ] **Step 6: Commit** `feat(app): tables in live mode`.

---

### Task 7: Images

**Files:**
- Create: `crates/diana-app/src/editor/image.rs`
- Modify: `crates/diana-app/src/editor/layout.rs`, `element.rs`, `mod.rs`, `crates/diana-app/src/workspace.rs`

**Interfaces:**
- Consumes: `ImageLine { alt, source }` (Task 2), `markdown::image_source`, gpui's asset loading for images.
- Produces:
  - `Editor::set_base_dir(&mut self, dir: Option<PathBuf>, cx)`; `workspace.rs` calls it with the note's folder when the editor is created.
  - `image.rs`: `pub fn resolve(base: &Path, source: &str) -> Option<PathBuf>` (decodes `%20` and other percent escapes, returns `None` for `http://`, `https://`, `data:` and any other URL scheme, and for empty sources; absolute local paths are allowed), `pub fn fit(natural: (f32, f32), max_width: Pixels, max_height: Pixels) -> (Pixels, Pixels)` (scale down to fit both limits, never up, keep the aspect ratio, non-zero result for non-zero input).
  - An unrevealed line with an `ImageLine` is laid out with `height` = the scaled image height once loaded, and one `line_height` row of placeholder text (the alt text in `image_placeholder` color, or `"image"` when the alt is empty) while loading, when the file is missing, unreadable or not an image, or when the address is not a local path. Loading goes through gpui's asset loader from `Resource::Path`; when a load finishes the editor relayouts (notify). The image is painted left aligned at the editor width at most. A revealed image line shows its source text like any line.
  - The layout cache keeps per-source results so scrolling does not reload; a failed load is remembered until the text version changes.
- No network access of any kind.

- [ ] **Step 1: Write the failing tests**: pure `resolve` tests (`"a b.png"`, `"a%20b.png"`, `"./img/x.png"`, `"../x.png"` joined to the base, `"http://x/y.png"`, `"https://x"`, `"data:image/png;base64,AAAA"`, `""` give the expected paths or `None`) and `fit` tests (smaller than limits unchanged, wider than limit scaled by width, taller than limit scaled by height, zero size gives zero); gpui tests: `a_missing_image_shows_the_alt_text_placeholder` (note `"![diagram](missing.png)"` in a temp folder: after `run_until_parked` the line is one `line_height` high and its display has the image data), `an_http_image_is_never_loaded` (no load attempted: assert through a counter or by the fact that the placeholder stays), `a_real_png_gets_its_scaled_height` (write a small PNG with the `image`-free approach, for example a hand-built 1x1 PNG byte array, into a temp folder and check the line height equals `fit` of its size once loaded; if gpui's test platform cannot decode images, keep this test as manual verification and say so), `an_image_inside_text_stays_text`.
- [ ] **Step 2: Run** `cargo test -p diana-app image` — expect FAIL.
- [ ] **Step 3: Implement** `resolve`, `fit`, the loading and painting (read gpui's `img.rs` first: `use_asset::<ImageAssetLoader>` and `paint_image`), the placeholder, and the `set_base_dir` wiring.
- [ ] **Step 4: Verify by hand**: a note with a PNG and a JPEG next to it (relative paths, one with `%20`), a missing file, a very large image, a `http` address; images show scaled, placeholders show alt text, the caret line shows source, nothing stalls while a large image loads, scrolling past images is smooth.
- [ ] **Step 5: Run** `cargo fmt --all && cargo clippy -p diana-core -p diana-app --all-targets && cargo test --workspace` — expect clean.
- [ ] **Step 6: Commit** `feat(app): local images in live mode`.

---

### Task 8: Docs and final check

**Files:**
- Modify: `AGENTS.md`, `docs/superpowers/specs/2026-11-26-editor-design.md` (mark step 3 done)

- [ ] **Step 1: Update `AGENTS.md`**: add `list_edit` to the `diana-core` layout line, `table.rs` and `image.rs` to the editor line, and a bullet "Block rendering (editor step 3 done)" covering: block data on `LineDisplay`, the reveal rule per line, list indent unit, Enter/Tab/Shift+Tab, tables edited as source on the caret line only, images local-only and loaded asynchronously, the editor's independence from the UI library.
- [ ] **Step 2: Run the full check**: `cargo fmt --all`, `cargo clippy -p diana-core -p diana-app --all-targets`, `cargo test --workspace`. Report which behaviours were verified only by hand (painting, mouse, scrolling feel, image decoding on the real platform) and which tests cover the rest.
- [ ] **Step 3: Commit** `docs: editor step 3`.
