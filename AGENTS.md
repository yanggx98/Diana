# AGENTS.md

Guidance for AI coding agents working on **Diana**, a Markdown note-taking desktop app written in Rust.

## Project overview

- **Diana**: local-first Markdown notes app (notes are plain `.md` files in a user-chosen folder/vault).
- **UI**: [gpui](https://www.gpui.rs) (Zed's GPU-accelerated UI framework) with **gpui-kit** / `gpui-component` (shadcn-style components and theme).
- **Language**: Rust (stable toolchain, edition 2024 unless Cargo.toml says otherwise).
- **Platform**: developed on Windows 11; keep code cross-platform (use `std::path`, no hard-coded separators).

> Status: the repository is currently empty (no `Cargo.toml` yet). When scaffolding, follow the layout below and update this file with real versions.

## Dependencies

- **gpui-kit `0.11`** (crates.io) is the one UI dependency: it re-exports GPUI and brings `gpui-component` (shadcn-style components, theme, `TitleBar`, `Button`, `Icon`) and `gpui-kit-assets` (Lucide icons). It pins GPUI to the `gpui-pre` snapshot **`=0.3.14`**, so `Cargo.toml` names that package as `gpui` (`gpui = { package = "gpui-pre", version = "=0.3.14" }`) and the code keeps writing `use gpui::...`. Never mix it with `gpui 0.2.2`.
- App startup: `gpui_kit::application().with_assets(gpui_kit::assets::Assets)`, then `gpui_kit::init(cx)` before opening windows, and `gpui_kit::open_window(...)` (it mounts the `Root` the components need). The window uses `TitleBar::window_options()`.
- Components come from `gpui_kit::component::*` (`Button` with `ButtonVariants`, `Icon`, `TitleBar`, `h_flex`/`v_flex`, `ActiveTheme` for `cx.theme()`), icons from `gpui_kit::assets::IconName` (the full Lucide catalog). Theme tokens are fields of `cx.theme()` (`background`, `foreground`, `muted`, `muted_foreground`, `border`, `primary`, `sidebar`, `sidebar_accent`, `popover`, `list_hover`, `selection`, ...).
- The old `material-for-gpui` library was removed from this branch. It still exists on `main` and `editor-step1` (and in `D:\Workspaces\coding\material-rust`), where it needs gpui 0.2.2.
- Known gpui 0.3 differences already handled: `KeyBinding::new` takes a `&'static str` and has no `secondary-` modifier (use the `command!` macro), `Window::focus` takes `cx`, `Modifiers::secondary` takes `cx`, `WrappedLine` is not `Clone` (the editor shares it as `Rc`), `paint_image` takes the image bounds as well.
- `gpui-component` has no floating toolbar and no folder tree; the sidebar rows and the toolbar are plain `div`s styled with theme tokens in `workspace.rs`.

### Library limitations that matter for a notes app

- gpui-component's `Input` is not used for note text: the Markdown surface is Diana's own `Editor`.
- The conflict dialog is a plain overlay in `workspace.rs`, not gpui-component's `Dialog`.
- The collapsed-sidebar mode no longer animates and keeps the title bar.

## Planned layout

```
Diana/
├── Cargo.toml            # workspace root
├── AGENTS.md
├── crates/
│   ├── diana-core/       # UI-free logic: vault, note model, markdown parsing, search, file watching
│   │                     #   editing model: buffer (text, edits, selection), motion (grapheme/word/line,
│   │                     #   UTF-16), history (undo/redo), document (BOM/EOL, saved state, editing commands),
│   │                     #   markdown (spans), display (live display lines + offset map), format (toolbar edits),
│   │                     #   list_edit (Enter/Tab/Shift+Tab in lists and quotes)
│   └── diana-app/        # gpui app: windows, views, actions, theme, key bindings
│                         #   editor/ (Editor entity, layout cache, element, IME input, style, table, image), save.rs, workspace.rs
├── docs/
│   ├── markdown-format.md   # note file format spec (plain CommonMark + GFM, no custom syntax); parsing/saving must follow it
│   └── extensions-draft.md  # shelved extension ideas (wikilinks, highlight, colour, callouts); not part of the format
└── assets/               # icons, fonts, bundled resources
```

Keep `diana-core` free of any gpui dependency so it can be unit-tested headlessly. `diana-app` depends on `diana-core`, never the reverse.

## Commands

```powershell
cargo check --workspace            # fast compile check
cargo run -p diana-app             # run the app; it opens the folder used last time, else asks for one
cargo run -p diana-app -- <folder> # open this folder for one run (or set DIANA_VAULT); it is not remembered
cargo test --workspace             # tests
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

Before declaring work done: `cargo fmt --all`, clippy clean, tests pass. If you could not run something (e.g. the GUI), say so explicitly.

`cargo clippy --workspace --all-targets -- -D warnings` is clean on this branch.

## Architecture guidelines

- **gpui model**: state lives in `Entity<T>` (models/views); update via `cx.update`/`entity.update(cx, ...)` and call `cx.notify()` after mutating state that affects rendering. Views implement `Render`; keep `render` cheap and side-effect free.
- **Actions & keybindings**: define user commands with gpui `actions!`/`Action` and register key bindings centrally; don't handle raw key events in views when an action fits.
- **Async/IO**: never block the UI thread. Use `cx.background_executor().spawn` for file IO, indexing and parsing large notes; return to the UI with `cx.spawn`/`update`.
- **Markdown**: parse with `pulldown-cmark` (or `comrak` if GFM/AST needs outgrow it). Treat the `.md` file as the single source of truth; do not introduce a proprietary on-disk format. Preserve unknown front matter and unrecognised syntax on save (round-trip safe).
- **Editor vs. preview**: keep text buffer, parsing, and rendering as separate layers so the preview can re-render incrementally.
- **Editor (step 1 done: Source editing and saving)**: all editing logic is in `diana_core::Document` (headless, tested); `diana-app/src/editor/` only shapes, paints, hit-tests and forwards input. The buffer holds `\n` only; BOM and CRLF are restored on save, and a note that was not modified is never written. Saves go through `Vault::write_checked` (hash of the file at load time) and never overwrite a file changed on disk; autosave runs 1 s after the last edit and on note switch, window blur, Ctrl+S and close. The editor sits inside the note pane's scroll container and keeps the caret visible through its `ScrollHandle`. Steps 2 (inline rendering) and 3 (block elements) are in `docs/superpowers/specs/2026-11-26-editor-design.md`; layout already allows a different height per line for them.
- **Live rendering (editor step 2 done)**: in Live mode `diana_core::markdown::parse` gives spans per text version (cached in the editor); `display::display_line_for` turns one source line, the spans and the selection into a display line (hidden markers, replaced checkbox, runs, heading level) with a source/display offset map; the layout shapes display lines (headings get their own font size and line height) and converts every offset, so caret, selection, mouse, IME and clipboard stay in source offsets. Reveal rule: an element shows its markers while the selection touches its range (headings: while the caret is on the line). Source mode is the same editor with no spans. Moving the caret inside one element does not rebuild the layout (`reveal_signature`). A line holding an IME composition is shown as source. Toolbar buttons call `Document::apply_format`; a plain click on a task checkbox toggles it, Ctrl/Cmd+click on an http(s) link opens it (a Ctrl/Cmd+click on a link to a local `.md` file opens that note, see Note links).
- **Block rendering (editor step 3 done)**: `markdown::parse` also gives list items, quotes, rules, table rows (with `cells`), images and fence markers; `LineDisplay.block` (`LineBlock`) says per line what block it is in as plain data (list indent level and gutter text, quote depth, code line kind, rule, table cells, image). The layout turns that into geometry (`x`, `wrap_width`, code padding, quote bars, gutters, rules, column widths from the shaped cells of the whole table, images) and `element.rs` paints it. Reveal is per line: the line the selection touches shows its source and no block decoration, the other lines of the block stay rendered (except table rows, below). Code blocks are never parsed for inline Markdown; their fence lines are hidden while the selection is outside the block (see Code block look); a table with more than 200 rows is shown as source. Tables are edited in place: rows always stay cells (never revealed as source), the caret lives inside a cell, left/right/Tab jump between cells, the `|---|` row takes no space, and columns fill the editor width; typing changes only the typed bytes (no structural editing, no `|` escaping). List indent unit is the first indentation found in the file (2 spaces if none); Enter continues lists and quotes, Tab/Shift+Tab indent and outdent list lines (`list_edit`). Images load from local files only (relative to the note's folder, `%20` decoded) through gpui's asset loader, never from the network; a missing, loading or failed image shows its alt text; the asset cache remembers failures until restart.
- **Keep the editor independent of the UI component library**: the UI library (today `gpui-kit`) may be replaced. `diana-core` has no UI at all; `diana-app/src/editor/` depends only on `gpui` and `diana-core`, takes its colors through `editor::Palette` and its text color from the text style it is placed in, and a test fails if a file in that folder mentions the component library. `workspace.rs` is the glue: it builds the `Palette` from the theme and hosts the editor. If the editor outgrows this module it can move to its own crate unchanged.
- **GUI tests**: `diana-app` has `gpui` `test-support` as a dev-dependency; editor and workspace behaviour is tested headlessly with `#[gpui::test]`. Painting, mouse and a real IME are not covered by them; check those by running the app.
- **Rename and delete**: right-click a note in the sidebar for Rename / Move to trash (`workspace.rs` menu, rename dialog, delete confirmation). `Vault::rename_note` keeps the folder, adds `.md`, validates the name and never overwrites; `Vault::trash_note` uses the `trash` crate (system trash, never a hard delete). Renaming the open note saves it first, then closes and reopens it under the new name. Folders: see Folder operations.
- **Folder operations**: `Vault::create_folder` / `rename_folder` / `trash_folder` (system trash) never overwrite, refuse the vault root and anything outside it, and use the note name rules plus "no leading dot" (such folders are hidden). `VaultDb::rename_folder` / `remove_folder` move or drop the icons of every note below a folder (plain-text prefix compare, not LIKE). In `workspace.rs` the sidebar's folder button and a folder row's right-click menu (New note, New folder, Rename, Move to trash) use the same name dialog as note rename (`RenameTarget::{Note, Folder, NewFolder}`); renaming a folder that holds the open note saves it, renames, remaps `expanded` and reopens the note at its new path; deleting asks first (`delete_folder`, shows the note count) and closes the open note if it was inside.
- **Note links**: `diana_core::link` (`has_scheme`, `percent_decode`, `resolve_note_link`) turns a link address into a note path: relative to the open note's folder, `/x.md` from the vault root, `#fragment`/`?query` dropped, `%20` decoded, only `.md`, never outside the vault. A Ctrl/Cmd+click on such a link makes the editor emit `EditorEvent::NoteLink` (address via `Editor::take_note_link`); `Workspace::open_note_link` opens the note if the tree has it, else says so in the status line. Not done: heading anchors (`note.md#heading`), link completion, backlinks.
- **Emoji (picker and note icons)**: `diana_core::emoji` (on the `emojis` crate) gives the groups, search, `split_icon` and `with_icon`. A note's icon is the emoji at the start of its file name (`📚 Reading.md`, one emoji, then a space, then more text); nothing is stored in the note or in `config.json`, and setting an icon is a rename (`Workspace::perform_rename`). `diana-app/src/emoji_picker.rs` is a view that only emits `PickerEvent`; `workspace.rs` opens it from the toolbar button (Ctrl+Shift+;) to insert at the caret (`Editor::insert_text`, its own undo step) and from the note's right-click menu to set or remove the icon. Recent emojis are in `config.json` (`recent_emoji`, 24 at most). Emojis are drawn with the system font for now; bundled/downloadable emoji image packs (Fluent first) are planned in `docs/superpowers/plans/2026-11-26-emoji.md`. The picker highlights one emoji (`cursor`, a row and column): Up/Down always move it, Left/Right only while the search box is empty (otherwise they edit the query), Enter picks it, Esc closes; the keys are taken in the capture phase because the search input would consume them. Not checked in a real window.
- **Code highlighting**: `diana_core::highlight` runs syntect's parser (`parsing` + bundled syntaxes + pure-Rust `fancy-regex`, no themes) over a fenced block's code and gives sorted `(range, Token)` pairs (`Keyword`, `String`, `Comment`, `Number`, `Constant`, `Function`, `Type`, `Operator`, `Punctuation`; the quotes of a string and a comment's marks stay part of those tokens); results are cached by (language, code) so editing elsewhere does not re-highlight, and blocks over 100 KB / 3000 lines stay plain. `markdown::parse` stores them in `Span::tokens` (absolute offsets) for fenced blocks only whose fence is not prefixed (quotes and deep list indents are left plain); `display_line_for` turns them into `RunStyle::token`; `editor/style.rs` maps tokens to the `syntax_*` colors of `Palette`; comments are italic. The syntax colors are a fixed code theme (after One Light / One Dark) set by `Palette::with_syntax(dark)`, not the UI theme's accent colors; `workspace.rs` only passes `theme.is_dark()`.
- **Code block look**: a fenced block is one rounded box (`BlockMetrics`: `code_padding_x` 1 em, `code_padding_y` 0.75 em, `code_margin` 0.4 em of empty space above and below, `code_radius` 8 px) with a 1 px `Palette::code_block_border` and a background that is a faint veil of the text color (4.5 % light, 7 % dark). Its lines are shaped at `CODE_SCALE` (0.9) of the body font size and line height (`TextSetup::metrics` takes the line's display). The margin is part of the first and last line's `pad_top`/`pad_bottom`; `element.rs` paints the box inset by it. Fence lines: when the selection does not touch a closed fenced block (`is_revealed` on the whole span, so any caret or selection inside it counts), `display_line_for` gives both fences `CodeLine::HiddenFence` with empty text (`LineBlock::code_label` holds the language on the opening one) and the layout gives them zero row height, so they only carry the block's padding; with the selection in the block they are `CodeLine::Fence`, shown as source. An empty block (fences with nothing between) and indented or quoted blocks keep showing their fences. `element.rs` paints the label small in the box's top left corner, in line with the code (the top right is the copy button's). The layout lists the boxes (`EditorLayout::code_boxes`, `CodeBox`, content space, margin left out; `code_box_at`, `code_text`). Hovering a box shows a copy button at its top right (`Editor::hovered_code`, set from mouse moves; drawn by `paint_copy_button` with plain quads and a path, no icon library); pressing it (`Editor::copy_code_at`, taken before the caret is placed) copies the block's code lines without the fences and shows a tick for 1.5 s (`copied_code`). Not done: a different mono font (Cascadia Mono with fallbacks). The language is the first word of the fence's info string, with a few aliases (`jsx`/`mjs` use JavaScript, `bash`/`zsh` use Shell). The syntax set is `two_face::syntax::extra_newlines()` (bat's definitions, which add TypeScript, TOML, Kotlin, Swift, Dockerfile and more to syntect's old default set); a new language means a newer two-face or an extra `.sublime-syntax`. The syntax set loads on a background thread at start-up (`highlight::warm_up`). Source mode has no spans, so no highlighting.
- **Vault search**: `diana_core::search` searches the text of every note (substring, case-insensitive unless `SearchOptions::case_sensitive`, or a `regex` per line with `SearchOptions::regex`, a bad expression is `SearchError::Regex`; no fuzzy; notes over 2 MB or not UTF-8 are skipped and counted). Matches carry a line number, a snippet and a byte range in the text *as the editor holds it* (BOM stripped, CRLF read as LF), so a result can be selected directly. At most 1000 matches in all and 30 kept per note. It reads the files on disk, except that `search_vault_with` takes the text of open notes with unsaved edits (`unsaved`, by path) and searches that instead; the panel gets it from the workspace when it opens. `diana-app/src/search_panel.rs` (with "Aa" and ".*" toggle buttons) is a view that debounces typing (200 ms), runs `search_vault` on the background executor (a newer keystroke cancels the older search) and only emits `SearchEvent`; `workspace.rs` opens it with Ctrl+Space (a toggle; Ctrl, not Cmd, on every platform) or the sidebar's search button, and `jump_to` opens the note and selects the range (`Editor::select_range`; `pending_jump` bridges the note loading). The sidebar's own search box still filters by note and folder names only.
- **Slash menu**: typing `/` in Live mode opens a command menu under the caret (headings, lists, task, quote, code block, table, divider, image, link, emoji). `diana_core::slash` holds the logic: `trigger` (a `/` at the line start or after whitespace, no whitespace up to the caret, at most 20 query characters, not inside code, front matter, a table or inline code), the command table, `filter` (title and keywords, English and Chinese) and `apply` (a `FormatEdit`; block commands only on a line with nothing but indentation and quote markers around the `/query`). The menu is derived state: the editor recomputes it after every text or caret change (`refresh_slash`, never while a selection or an IME composition exists, and only if a command matches), emits `EditorEvent::Slash`, and while it is open takes Up/Down/Enter/Tab/Escape as `EditorEvent::SlashKey` instead of acting on them (Escape without a menu propagates). Escape closes it for that `/` only. `Editor::run_slash` replaces the `/query` as one undo step; the Emoji command only removes it and the workspace opens the picker on the next frame (`pending_emoji`). `diana-app/src/slash_menu.rs` is a view that never takes the focus and only emits `SlashMenuEvent::Picked`; `workspace.rs` creates it, feeds it keys and places it under `Editor::slash_anchor` (flipped above near the window bottom, hidden while an overlay covers the note or the note is not focused). Block commands also work right after a list marker (`- /`, `1. /`, `- [ ] /`; `SlashTrigger::in_list`/`in_task`, the text goes after the marker, further lines of a code block or table stay inside the item, no divider there, Task only adds the box); `、` and `／` open the menu like `/`; losing the window focus closes it (`Editor::close_slash`, same as Escape for that `/`; menu entries come from `slash::filter_for`).
- **Persistence**: notes → files in the vault; app settings → `config.json` in the platform config dir (`<config dir>/Diana/`, see `config.rs`; so far only the last opened folder, chosen with the sidebar's folder button). Write files atomically (temp file + rename) to avoid data loss.
- **Theming**: use `cx.theme()` tokens from `gpui-component` (colors, `radius`, font sizes) rather than hard-coded colors/sizes. Support light and dark.
- **Errors**: `thiserror` for library crates (`diana-core`), `anyhow` at the app boundary. No `unwrap()`/`expect()` on user-data paths; surface failures to the user (toast/dialog) and log them.
- **Logging**: use `tracing`/`log`, not `println!`.

## Code style

- Follow `rustfmt` defaults; no `#[allow(...)]` to silence clippy without a comment explaining why.
- Prefer small modules and explicit types at public boundaries; document public items with `///`.
- Avoid `unsafe`; if unavoidable, isolate it and add a `// SAFETY:` comment.
- Add dependencies sparingly; justify any new crate in the PR/commit description.

## Testing

- Unit-test `diana-core` thoroughly (parsing, round-trip save, vault scanning, search) with `tempfile` for filesystem cases.
- UI: use gpui's test support (`#[gpui::test]`, `TestAppContext`) for view logic where feasible; otherwise keep logic out of views so it is testable in core.

## Agent working rules

- Read existing code and the `gpui-component` / gpui 0.3 sources (`~/.cargo/registry/src`) before adding UI; don't invent APIs from memory.
- Make focused changes; don't refactor unrelated code or add features that weren't requested.
- Never delete or overwrite user notes in tests or dev runs; use temp directories or a throw-away folder such as `./dev-vault/` (git-ignored) passed on the command line.
- Don't commit build output (`target/`), local vaults, or secrets.
- Update this file when you change the layout, commands, or conventions above.
