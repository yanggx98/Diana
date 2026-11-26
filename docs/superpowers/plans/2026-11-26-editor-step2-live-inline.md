# Editor Step 2: Live Inline Rendering — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In Live mode, render headings, bold, italic, strikethrough, inline code, links and task checkboxes in place, hiding their Markdown markers except where the caret is, and make the toolbar buttons edit the text.

**Architecture:** `diana-core` parses the buffer into spans with byte ranges (`markdown`), turns one source line plus the spans and the selection into a display line with hidden markers and a source/display offset map (`display`), and implements the toolbar edits (`format`). In `diana-app` the editor's layout shapes display lines (variable font size and line height per line) and converts every offset through the map, so caret, selection, mouse and IME keep working in source offsets. Source mode is the same editor with no spans.

**Tech Stack:** Rust 2024, gpui 0.2.2, `pulldown-cmark` 0.13 (new dependency of `diana-core`; read the docs of the version that gets installed for exact names), existing `unicode-segmentation`.

**Spec:** [docs/superpowers/specs/2026-11-26-editor-design.md](../specs/2026-11-26-editor-design.md) sections 5.5 and 5.6 (step 2 of 5.7), and [docs/markdown-format.md](../../markdown-format.md). Builds on [step 1](2026-11-26-editor-step1-source-editor.md), which is done.

**Commits:** the steps end in a commit. Commit only if the user has authorized commits in the session; otherwise leave the work uncommitted and say so.

## Global Constraints

- gpui `0.2.2`; read gpui sources and `crates/diana-app/src/editor/` (`layout.rs`, `element.rs`, `mod.rs`, `input.rs`) before changing them. Do not invent APIs from memory.
- `diana-core` has no gpui dependency. The editor stays in `crates/diana-app/`.
- The buffer is the only source of truth: switching Live/Source, moving the caret, clicking or rendering never changes the text (only an explicit edit does). Copy and cut always use the source text, markers included.
- Parse with `pulldown-cmark` using offsets (`into_offset_iter`); enable tables, strikethrough and task lists. Parse the frontmatter separately (first line `---` to the next `---`/`...`, as `docs/markdown-format.md` section 4 says) and never interpret it.
- Reveal rule: an inline element shows its markers while the caret or selection touches its source range (the range's two ends included); a heading shows its `#` markers while the caret or selection is on its line. Frontmatter, fenced and indented code blocks, raw HTML and anything not listed render as source.
- Never hide text that is not part of a recognised element: an unmatched `**`, `snake_case_words`, `2 * 3 * 4` and an escaped `\*` stay visible exactly as typed.
- Heading scale: H1 1.75, H2 1.45, H3 1.25, H4 1.1, H5 and H6 1.0 times the body font size, all bold; line height scales the same. Inline code and code blocks use `Consolas` (the same family as Source mode). Colors come from `cx.theme().colors` (link `primary`, code background `surface_container_highest`, revealed markers and frontmatter `on_surface_variant`).
- Layout cost stays proportional to what is on screen: parse once per text version, shape only lines near the viewport (existing lazy layout), and do not allocate per line for lines without spans.
- Before done: `cargo fmt --all`, `cargo clippy -p diana-core -p diana-app --all-targets` clean, `cargo test --workspace` passes. Say what was verified only by hand.
- Dev runs use a temp vault (`cargo run -p diana-app -- <dir>`), never real notes.

## Review Focus

1. Unmatched or ambiguous markers (`**` never closed, `snake_case_name`, `2 * 3 * 4`, `\*escaped\*`, a lone `#tag`) stay visible and unstyled (Tasks 1, 2).
2. Typing `**bold**` one character at a time never loses or jumps the caret: after the closing `**` the markers are revealed because the caret touches the span (Task 5).
3. Chinese text and emoji inside bold, links and headings: source and display offsets convert correctly in both directions, including at the edges of hidden markers (Task 2).
4. A selection covering hidden markers copies the source text, and Select all then Copy gives the file text exactly (Task 5).
5. Toggling Live/Source, clicking in the note and moving the caret never mark the note as modified, and a CRLF/BOM file saves byte-identically after only such actions (Task 5).

---

## File structure

```
crates/diana-core/src/
  markdown.rs   parse(text) -> Vec<Span>, frontmatter_len       (Task 1)
  display.rs    RunStyle, StyledRun, LineDisplay, display_line, reveal helpers (Task 2)
  format.rs     Format, apply_format, toggle_task                (Task 3)
  document.rs   + apply_format                                   (Task 3)
crates/diana-app/src/editor/
  style.rs      Palette, run/metrics building from RunStyle      (Task 4)
  layout.rs     display lines, per-line metrics, offset mapping  (Task 5)
  element.rs, mod.rs, input.rs   live flag, spans cache, reveal key, painting (Task 5)
  mod.rs        task toggle click, link click, format commands   (Task 6)
crates/diana-app/src/workspace.rs   mode switch, toolbar buttons (Tasks 5, 6)
```

---

### Task 1: Markdown spans

**Files:**
- Create: `crates/diana-core/src/markdown.rs`
- Modify: `crates/diana-core/Cargo.toml` (add `pulldown-cmark = "0.13"`), `lib.rs` (`pub mod markdown;`)

**Interfaces:**
- Produces:
  - `pub enum SpanKind { Heading(u8), Strong, Emphasis, Strikethrough, Code, Link, CodeBlock, FrontMatter, Task { checked: bool } }` (`Clone, Copy, Debug, PartialEq, Eq, Hash`).
  - `pub struct Marker { pub range: Range<usize>, pub replacement: Option<&'static str> }`: a source range the display hides, or shows as `replacement` instead.
  - `pub struct Span { pub kind: SpanKind, pub range: Range<usize>, pub markers: Vec<Marker> }`: `range` is the whole element, markers included (used for the reveal rule).
  - `pub fn parse(text: &str) -> Vec<Span>`, sorted by `range.start`, outer elements before inner ones at the same start.
  - `pub fn frontmatter_len(text: &str) -> Option<usize>`: byte length of the frontmatter block including its closing line and newline, `None` when the text does not start with one.
- Span rules: `Heading(n)`: ATX only; `range` is the line from `#` to the end of the line (no newline); markers are the opening `#`s plus following spaces and an optional closing run of `#`s with the spaces before it; setext headings give no span. `Strong`/`Emphasis`/`Strikethrough`: one marker at each end (`**` or `__`, `*` or `_`, `~~` or `~`, whatever length is in the source). `Code`: one marker of the backtick run at each end. `Link`: markers are everything before the link text and everything after it (`[`, then `](url "title")`; for `<url>` autolinks the angle brackets); no span when the link has no text. `CodeBlock`: the whole block, no markers. `FrontMatter`: the whole block, no markers; the rest of the text is parsed after it with offsets shifted. `Task`: `range` is the `[ ]`/`[x]` (three bytes); one marker over it with replacement `"☐"` (unchecked) or `"☑"` (checked); `[X]` counts as checked.

- [ ] **Step 1: Write the failing tests** in `markdown.rs` (assert `kind`, `range` and `markers` ranges with literal offsets):
  - `strong_emphasis_strikethrough_and_code`: `"a **b** *c* ~~d~~ `e`"` gives four spans, each with two markers of the right length.
  - `underscore_markers_and_nesting`: `"__a *b*__"` gives a Strong span containing an Emphasis span (outer first in the result).
  - `atx_heading_markers`: `"## Title ##"` gives `Heading(2)` with markers for `"## "` and `" ##"`; `"#tag"` and `"####### x"` give no span.
  - `setext_heading_is_not_a_span`.
  - `link_markers`: `"[text](https://x.y \"t\")"` has markers `0..1` and `5..` to the end; `"<https://x.y>"` has the two angle brackets as markers.
  - `task_markers`: `"- [ ] a\n- [X] b"` gives `Task{checked:false}` and `Task{checked:true}` with the `☐`/`☑` replacement.
  - `unmatched_and_escaped_markers_give_no_span`: `"**open"`, `"snake_case_name"`, `"2 * 3 * 4"`, `"\\*not\\*"` give an empty result.
  - `code_block_content_is_not_styled`: a fenced block containing `**x**` gives one `CodeBlock` span and no `Strong`.
  - `frontmatter_is_one_span_and_offsets_stay_absolute`: `"---\ntitle: **x**\n---\n**b**"` gives `FrontMatter` for `0..24` (adjust to the real length) and a `Strong` span at the right absolute offsets.
  - `frontmatter_len`: with and without a closing line, `...` closing, not at the start.
  - `multibyte_offsets`: `"你好 **世界** 😀"` gives byte ranges on char boundaries.
- [ ] **Step 2: Run** `cargo test -p diana-core markdown` — expect FAIL (items missing).
- [ ] **Step 3: Implement** `parse` and `frontmatter_len`. Build spans from `Parser::new_ext(rest, options).into_offset_iter()`: for inline containers take the start and end events' ranges and derive the markers from the first and last child ranges (or from the source text for the marker length); for `Event::Code` count the backtick run at each end; for `Event::TaskListMarker` use its range. Drop spans whose markers would overlap or fall outside their range.
- [ ] **Step 4: Run** `cargo test -p diana-core markdown` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): markdown spans for live rendering`.

---

### Task 2: Display lines

**Files:**
- Create: `crates/diana-core/src/display.rs`
- Modify: `lib.rs` (`pub mod display;`)

**Interfaces:**
- Consumes: `markdown::{Span, SpanKind, Marker}`.
- Produces:
  - `pub struct RunStyle { pub heading: u8, pub bold: bool, pub italic: bool, pub strike: bool, pub code: bool, pub link: bool, pub block_code: bool, pub front_matter: bool, pub marker: bool }` (`Clone, Copy, Debug, Default, PartialEq, Eq, Hash`; `heading` 0 means none; `marker` marks a revealed marker, shown dimmed).
  - `pub struct StyledRun { pub range: Range<usize>, pub style: RunStyle }` (display byte offsets, runs cover the whole display text without gaps).
  - `pub struct LineDisplay { pub text: String, pub runs: Vec<StyledRun>, pub heading: u8 }` with `pub fn plain(line: &str) -> LineDisplay` (one default run; empty line gives no runs), `pub fn display_from_source(&self, local: usize) -> usize` and `pub fn source_from_display(&self, display: usize) -> usize` (offsets relative to the line start).
  - `pub fn display_line(line: &str, line_start: usize, spans: &[Span], selection: &Range<usize>) -> LineDisplay`: `line` is one hard line without its `\n`, `line_start` its byte offset in the text, `spans` any spans that may overlap it.
  - `pub fn is_revealed(span: &Span, selection: &Range<usize>) -> bool`: `span.range.start <= selection.end && selection.start <= span.range.end`.
  - `pub fn reveal_signature(spans: &[Span], selection: &Range<usize>) -> u64`: hash of which spans are revealed; equal signatures mean equal display for every line (the editor uses it to know when to relayout after the caret moved).
- Rules: markers of a revealed span are shown as source with `marker: true`; markers of an unrevealed span are removed (or replaced by their `replacement`, styled with the span's style). Content of a span gets its style combined with the styles of every span containing it (bold inside italic is bold and italic). A heading span sets `heading` on the whole line (also when revealed). Mapping: inside a kept chunk the offset moves one to one; inside a replacement it maps to the replacement's start (end when at the source end); inside a hidden marker it maps to the display position where the marker was; going back, a display offset on a boundary between chunks maps to the start of the next chunk, and the end of the line maps to the end of the last chunk. Spans that cross lines are clipped to the line.

- [ ] **Step 1: Write the failing tests** (build spans with `markdown::parse`):
  - `unrevealed_markers_are_removed`: `"a **b** c"`, selection far away (`8..8` on a longer text, or after the span): text `"a b c"`, runs: plain, bold, plain.
  - `markers_show_when_the_caret_touches`: selection `2..2` (at the span's start), `4..4` (inside), `7..7` (at its end) all give `"a **b** c"` with the marker runs `marker: true`; `1..1` (before the space) gives the hidden version.
  - `nested_styles_combine`: `"*a **b***"` unrevealed: the `b` run is bold and italic, the `a` run italic only.
  - `heading_hides_hashes_unless_the_caret_is_on_the_line`: `"# Hi"` with selection elsewhere: text `"Hi"`, `heading == 1`; with the caret on it: text `"# Hi"`, `heading == 1`.
  - `task_marker_is_replaced`: `"- [ ] x"` unrevealed: text `"- ☐ x"`; revealed: `"- [ ] x"`.
  - `link_shows_only_its_text`: `"[a](b)"` unrevealed: `"a"` with `link: true`; revealed: whole source.
  - `unmatched_markers_stay`: `"**open"` gives text `"**open"` and one default run.
  - `multi_line_span_is_clipped`: a Strong span across two lines gives each line its part, markers only on the lines that hold them.
  - `offset_mapping_round_trip`: for `"你好 **世界** 😀"` unrevealed, `display_from_source` and `source_from_display` agree at every char boundary inside kept text, a source offset inside the hidden `**` maps to the display offset where the marker was, a display offset on the boundary maps to the next chunk's source start, and the end of the line maps to the end of the source line.
  - `reveal_signature_changes_only_across_spans`: moving the caret inside the same span keeps the signature, moving out of it changes it.
  - `empty_line`: `display_line("", 0, &[], &(0..0))` gives empty text and no runs.
- [ ] **Step 2: Run** `cargo test -p diana-core display` — expect FAIL.
- [ ] **Step 3: Implement** by cutting the line at marker and span boundaries into chunks `(display range, source range, style)`; compute each chunk's style by combining the spans that cover it. Lines without any overlapping span must return `LineDisplay::plain` without scanning markers.
- [ ] **Step 4: Run** `cargo test -p diana-core display` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): display lines with hidden markers and offset mapping`.

---

### Task 3: Toolbar formatting

**Files:**
- Create: `crates/diana-core/src/format.rs`
- Modify: `crates/diana-core/src/document.rs`, `lib.rs` (`mod format; pub use format::{Format, FormatEdit, apply_format, toggle_task};`)

**Interfaces:**
- Consumes: `Selection`, `markdown::parse`.
- Produces:
  - `pub enum Format { Bold, Italic, Strike, Code, Heading, List, Task, Link }`.
  - `pub struct FormatEdit { pub range: Range<usize>, pub replacement: String, pub selection: Selection }`.
  - `pub fn apply_format(text: &str, selection: Selection, format: Format) -> FormatEdit`.
  - `pub fn toggle_task(text: &str, marker: Range<usize>) -> (Range<usize>, &'static str)`: the replacement for a `[ ]`/`[x]` marker (`"[x]"` for unchecked, `"[ ]"` for checked or `[X]`).
  - `Document::apply_format(&mut self, format: Format, now: Instant)`: applies the edit through `replace` (kind `Other`) and sets the selection to `edit.selection`.
- Rules: Bold `**`, Italic `*`, Strike `~~`, Code `` ` `` toggle: non-empty selection that already starts and ends with the marker, or is directly surrounded by it, is unwrapped; otherwise it is wrapped and stays selected without the markers; an empty selection inserts the marker pair with the caret between. Heading cycles the first selected line: no heading to `# `, `# ` to `## `, `## ` to `### `, `### ` and deeper to none. List toggles `- ` on every selected line (removed when all have it). Task toggles `- [ ] ` on every selected line: a line with `- [ ] ` or `- [x] ` loses the whole prefix, a line with `- ` gains `[ ] `, others gain `- [ ] `. Link wraps a non-empty selection as `[selection](url)` with `url` selected; an empty selection inserts `[text](url)` with `text` selected.

- [ ] **Step 1: Write the failing tests** (assert the resulting text after applying the edit, and the selection):
  - `bold_wraps_and_unwraps`: `"a word b"` with `word` selected → `"a **word** b"`, selection still on `word`; applying again unwraps back; selecting `**word**` including markers also unwraps.
  - `empty_selection_inserts_a_pair`: caret in `"ab"` at 1 → `"a****b"` caret at 3; Italic gives `"a**b"` caret 2.
  - `italic_strike_code_use_their_markers`.
  - `heading_cycles`: `"x"` → `"# x"` → `"## x"` → `"### x"` → `"x"`; only the first selected line changes; works on the last line without a newline.
  - `list_toggles_every_selected_line`: three lines, two already listed → all three listed; all listed → none.
  - `task_converts_and_removes`: `"a"` → `"- [ ] a"`; `"- a"` → `"- [ ] a"`; `"- [x] a"` → `"a"`.
  - `link_selects_the_url`: `"see site"` with `site` selected → `"see [site](url)"`, selection on `url`; empty selection → `"[text](url)"` with `text` selected.
  - `toggle_task_flips`: `[ ]` → `[x]`, `[x]` and `[X]` → `[ ]`.
  - `format_edit_is_one_undo_step`: through `Document::apply_format`, one `undo()` restores text and selection; works on a multibyte selection (`你好`).
- [ ] **Step 2: Run** `cargo test -p diana-core format` — expect FAIL.
- [ ] **Step 3: Implement** `apply_format`, `toggle_task` and `Document::apply_format`.
- [ ] **Step 4: Run** `cargo test -p diana-core` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): toolbar formatting edits`.

---

### Task 4: Styles for display runs

**Files:**
- Create: `crates/diana-app/src/editor/style.rs`
- Modify: `crates/diana-app/src/editor/mod.rs` (`mod style;`)

**Interfaces:**
- Consumes: `diana_core::display::{RunStyle, StyledRun}`.
- Produces:
  - `pub struct Palette { pub link: Hsla, pub code_background: Hsla, pub marker: Hsla, pub front_matter: Hsla }` with `Palette::from_theme(colors: &material_for_gpui theme colors) -> Palette` (link `primary`, code background `surface_container_highest`, marker and front matter `on_surface_variant`; check the type and field names in `material-for-gpui/src/theme/`).
  - `pub fn heading_scale(level: u8) -> f32` (the table in Global Constraints; 1.0 for 0).
  - `pub fn run_for(style: RunStyle, len: usize, base: &Font, mono: &Font, color: Hsla, palette: &Palette) -> TextRun`: bold sets the font weight to bold (headings are always bold), italic the font style to italic, strike a strikethrough, link the link color plus underline, `code`, `block_code` and `front_matter` the mono font (`code` also the code background; `front_matter` the front matter color), `marker` the marker color.
  - `TextSetup` (in `layout.rs`) gains `mono_font: Font` and `palette: Palette`, both included in its cache key.

- [ ] **Step 1: Write the failing tests** (pure, no window): `heading_scales` (values per level, `0` and `7+` give 1.0), `bold_sets_weight` and `heading_is_bold` (compare `run.font.weight`), `italic_sets_style`, `link_has_color_and_underline`, `code_uses_mono_and_background`, `marker_is_dimmed`, `run_length_is_kept`.
- [ ] **Step 2: Run** `cargo test -p diana-app style` — expect FAIL.
- [ ] **Step 3: Implement** with gpui `Font`, `FontWeight`, `FontStyle`, `UnderlineStyle`, `StrikethroughStyle` (verify the exact names in gpui 0.2.2).
- [ ] **Step 4: Run** `cargo test -p diana-app style` — expect PASS.
- [ ] **Step 5: Commit** `feat(app): styles for live display runs`.

---

### Task 5: Live layout, geometry and mode switch

**Files:**
- Modify: `crates/diana-app/src/editor/layout.rs`, `element.rs`, `mod.rs`, `input.rs`, `crates/diana-app/src/workspace.rs`

**Interfaces:**
- Consumes: `markdown::parse`, `display::{display_line, reveal_signature, LineDisplay}`, `style::{run_for, heading_scale, Palette}`.
- Produces:
  - `Editor::set_live(&mut self, live: bool, cx: &mut Context<Self>)`; `Editor::new` starts with `live = false`. Field `spans: Option<(u64, Rc<Vec<Span>>)>` caches the parse per text `version`. In Source mode there are no spans.
  - Layout key: the existing `version` plus `live` plus `reveal_signature(spans, selection)`; the layout is rebuilt when any of them changes (moving the caret inside the same span does not).
  - `LineLayout` gains `display: Rc<LineDisplay>` and `line_height: Pixels` (own height per line; headings use `base * heading_scale`); `shaped` is shaped from `display.text` with one `TextRun` per `StyledRun` and the heading's font size. `EditorLayout` methods keep their signatures and take and return **source** offsets, converting with the line's `LineDisplay`. `EditorLayout::line_height` stays as the base height for estimates.
  - Skeleton height estimates use the line's heading scale (a line with a heading span estimates `base * scale`); lines without spans still allocate nothing.
  - Geometry that used the uniform line height now uses the line's own: caret height, row steps, `index_above/below`, `selection_rects`, `row_range`, painting.
  - Workspace: the segmented button's `on_select` and `open_editor` call `set_live(view == ViewMode::Live)`.
- Ruling to keep: copy, cut and `text_for_range` use source text only; `bounds_for_range` and `character_index_for_point` go through the same conversions.

- [ ] **Step 1: Write the failing tests** with `#[gpui::test]` (assert on `editor.layout` lines' `display.text` and `shaped.is_some()`, not on pixels):
  - `live_hides_markers_until_the_caret_touches`: text `"x\n**b** y"`, live, caret at 0: line 1 display `"b y"`; move to offset 3 (inside): `"**b** y"`; move back: `"b y"`.
  - `source_mode_shows_everything`: same text with `live = false`: display equals source.
  - `typing_a_closing_marker_keeps_the_caret`: start with `"**bold*"` and caret at the end, type `*`: text `"**bold**"`, caret at 8, line shows markers.
  - `heading_line_is_taller`: in live, `"# T\nbody"`: line 0 `line_height` is `base * 1.75`, line 1 is `base`; `total_height` is their sum.
  - `select_all_copy_gives_the_source_text` and `cut_removes_source_markers`: markers included, through the clipboard.
  - `moving_between_modes_never_modifies_the_note`: toggle `set_live` twice, click and move the caret: `doc().is_modified()` is false and `to_bytes()` equals the original (use a BOM + CRLF fixture).
  - `chinese_and_emoji_inside_bold`: `"**你好😀**"` live: caret moves with Right across it, offsets stay on char boundaries, typing inserts at the right source position.
  - `a_long_note_still_shapes_only_the_screen`: the existing laziness test with `live = true` and 3000 lines containing markers.
  - `layout_is_reused_while_the_caret_stays_in_one_span`: the whole layout `Rc` is the same (`Rc::ptr_eq`) after moving inside a span, and differs after leaving it.
- [ ] **Step 2: Run** `cargo test -p diana-app editor` — expect FAIL.
- [ ] **Step 3: Implement** the spans cache (parse when `version` changed and `live`), the display-line construction in `skeleton`/`fill`, the cache key (include the `LineDisplay` runs and heading in the per-line key, so a revealed and a hidden version of a line are separate entries), the offset conversions in `EditorLayout`, per-line metrics in the geometry functions and in `element.rs` painting (caret height from its line), and the workspace wiring. The Live body style in `workspace.rs` already sets the base font; keep it.
- [ ] **Step 4: Run** `cargo test --workspace` and the smoke run `cargo run -p diana-app -- <temp vault>`; verify by hand in Live mode: headings are larger, bold/italic/strike/code/links render, markers appear only at the caret, the caret does not jump while typing a bold span, clicking places the caret on the right character in hidden-marker lines and on chinese text, selection highlights line up, the 3000-line note opens, scrolls and switches mode without lag.
- [ ] **Step 5: Run** `cargo fmt --all && cargo clippy -p diana-core -p diana-app --all-targets` — expect clean.
- [ ] **Step 6: Commit** `feat(app): live inline rendering`.

---

### Task 6: Checkbox click, link click, toolbar buttons

**Files:**
- Modify: `crates/diana-app/src/editor/mod.rs`, `crates/diana-app/src/workspace.rs`

**Interfaces:**
- Consumes: `format::{apply_format, toggle_task, Format}`, `Document::apply_format`, spans cache.
- Produces:
  - `Editor::apply_format(&mut self, format: Format, cx: &mut Context<Self>)` (calls `Document::apply_format`, emits `Changed`).
  - In Live mode a plain click (no shift) on a task checkbox toggles it through `toggle_task` (one edit, the caret stays where it was); a click with Ctrl (Cmd on macOS) on a link opens its destination with `cx.open_url` when it starts with `http://` or `https://`, and does nothing for other destinations (in-app note navigation is out of scope for this step). Clicks elsewhere behave as before.
  - Workspace: the eight toolbar buttons call `editor.apply_format(...)` with Bold, Italic, Strike, Heading, List, Task, Code, Link in the toolbar's current order, then refocus the editor; they do nothing when no note is open.
- Pure helper to test: `fn hit_span(spans: &[Span], index: usize) -> Option<&Span>` (the innermost span whose range contains the source offset, preferring `Task` and `Link`).

- [ ] **Step 1: Write the failing tests**: `hit_span` picks the checkbox and the link and the innermost nested span; gpui tests `clicking_a_checkbox_toggles_it` (text `"- [ ] a"`: the text becomes `"- [x] a"`, `is_modified()` is true, one `undo()` restores it), `shift_click_on_a_checkbox_only_selects`, `toolbar_bold_wraps_the_selection` (through the workspace: open a note, select a word, call the bold button's handler path, text contains `**word**`), and `format_buttons_do_nothing_without_a_note`.
- [ ] **Step 2: Run** `cargo test -p diana-app` — expect FAIL.
- [ ] **Step 3: Implement** the helper, the click handling in `on_mouse_down` (resolve the clicked source offset with the existing conversions, look up the span in the cached spans) and the button handlers.
- [ ] **Step 4: Verify by hand**: click `☐`/`☑` toggles; Ctrl+click on an https link opens the browser; each toolbar button edits the text and keeps the selection sensible; undo reverts each in one step.
- [ ] **Step 5: Run** `cargo fmt --all && cargo clippy -p diana-core -p diana-app --all-targets && cargo test --workspace` — expect clean.
- [ ] **Step 6: Commit** `feat(app): checkbox and link clicks, formatting toolbar`.

---

### Task 7: Docs and final check

**Files:**
- Modify: `AGENTS.md`, `docs/superpowers/specs/2026-11-26-editor-design.md` (mark step 2 done)

- [ ] **Step 1: Update `AGENTS.md`**: add `markdown`, `display`, `format` to the `diana-core` layout line, `style.rs` to the editor line, and a bullet for Live rendering (spans per text version, reveal rule, offsets always source, Source = no spans, heading scales, link click needs Ctrl, in-app note links not done).
- [ ] **Step 2: Run the full check**: `cargo fmt --all`, `cargo clippy -p diana-core -p diana-app --all-targets`, `cargo test --workspace`. Report which behaviours were verified only by hand (painting, real IME, mouse, scrolling feel) and which tests cover the rest.
- [ ] **Step 3: Commit** `docs: editor step 2`.
