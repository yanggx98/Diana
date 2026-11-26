# AGENTS.md

Guidance for AI coding agents working on **Diana**, a Markdown note-taking desktop app written in Rust.

## Project overview

- **Diana**: local-first Markdown notes app (notes are plain `.md` files in a user-chosen folder/vault).
- **UI**: [gpui](https://www.gpui.rs) (Zed's GPU-accelerated UI framework) with the **Material for gpui** (`material-for-gpui`, Material You / M3 components and theme).
- **Language**: Rust (stable toolchain, edition 2024 unless Cargo.toml says otherwise).
- **Platform**: developed on Windows 11; keep code cross-platform (use `std::path`, no hard-coded separators).

> Status: the repository is currently empty (no `Cargo.toml` yet). When scaffolding, follow the layout below and update this file with real versions.

## Dependencies

- **gpui `0.2.2`** (crates.io release, not Zed's git main). Use the same version as the component library; never mix versions.
- **Material for gpui** = crate `material-for-gpui` 0.1.0, vendored in this repo at `./material-for-gpui/` (copied from `D:\Workspaces\coding\material-rust` without `.git`/`target`; early-stage, API may change). It is ours to modify. Depend on it by path:
  ```toml
  gpui = "0.2.2"
  material-for-gpui = { path = "material-for-gpui" }
  ```
  (Or, in a workspace, list it under `members` and use `{ path = "../../material-for-gpui" }` from `crates/*`.)
  It provides M3 theming (`init(cx, seed, ThemeMode)`, `cx.theme().colors`, `type_scale`, `shape`, `elevation`) and ~35 components (Button, IconButton, Fab, TextField, Card, ListItem, NavigationRail/Drawer, TopAppBar, Dialog, Menu, Snackbar, Tabs, ...). Read its `README.md` and `src/` before using anything; `examples/gallery.rs` there is the usage reference (`cargo run --example gallery` inside that repo).
- App startup must use `Application::new().with_assets(material_for_gpui::Assets)` and call `material_for_gpui::init(cx, seed, mode)` before opening windows.
- If a component or fix is missing from the library, change it in `material-for-gpui/` itself rather than hacking around it in Diana, following the maintenance rules below.

### Maintaining `material-for-gpui`

`material-for-gpui` is **a separate library, not part of the Diana app.** Diana is only its first user: the copy in this repo is vendored from `D:\Workspaces\coding\material-rust` and is meant to be synced back to it and used by other apps. Judge every change to it by whether the interface suits any application, not only Diana.

- **No app-specific code.** Nothing in the library may mention Diana, notes, vaults or this app's layout, or assume this app's screens. If a change only makes sense for Diana, it belongs in `crates/diana-app/`.
- **Design the interface first.** Before adding or changing a public item, ask what another app would need from it: name it for what it is (`corner`, `surface`, `footer`), not for where Diana uses it, and expect uses you have not seen.
- **Optional and backwards compatible.** Prefer a new builder method with a default that keeps today's look and behaviour (`Fab::corner`, `NavigationRail::surface`, `TreeItem::corner`). Do not remove or rename public items, or change a default silently. If a default really has to change (as with `Icon`'s default color, which used to draw nothing), call it out in your report and in the doc comment.
- **Follow Material 3 by default.** Defaults match the M3 spec; a different look is something the caller opts into. Take values from the theme tokens (`shape::*`, `type_scale::*`, `state::*`, `cx.theme().colors`), not literals. A literal is acceptable only for a spec size that is not on a scale (checkbox 2px corner, tab indicator 3px), with a comment saying so. Check the spec before claiming a component's default; the M3 spec pages need a rendered browser, since a plain fetch returns only the title.
- **Match the existing API style.** Controlled components take the current value and an `on_*` handler; stateful ones are entities; builders take `self` and return `Self`; ids are `impl Into<ElementId>`.
- **Keep the library's own checks green.** Add unit tests for pure logic (see `tree_item.rs`, `animation.rs`), add new components or options to `examples/gallery.rs`, and update the library `README.md` (component table, limitations) when you change what it offers. Run `cargo test -p material-for-gpui` and clippy; the 3 existing warnings listed under Commands are known.
- **Keep it syncable.** The copy here and `material-rust` diverge as soon as either is edited. Record every library-side change in the list below so it can be carried back, and say in your report when you changed the library.

Changes in `./material-for-gpui/` not yet in `material-rust` (add to this list when you change the library):

1. New icons and their SVGs: `Folder`, `FolderFilled`, `Description`, `ExpandMore`, `MenuOpen`, `Code`, `FormatListBulleted`, `FormatBold`, `FormatItalic`, `FormatStrikethrough`, `Title`, `CheckBox`, `Link`, `Tag`, `CalendarToday`, `Remove`, `CropSquare`.
2. New component `TreeItem` (indented row with chevron, icon, selected pill, `.corner`).
3. `NavigationRail`: `.footer()`, `.surface()`, `.top_inset()`.
4. `material_for_gpui::animate_value`, a public wrapper around the private transition helper.
5. `Icon` now defaults to `on_surface_variant` instead of drawing nothing (behaviour change).
6. `Fab::corner()`; the FAB's per-size radii now come from `shape::*` tokens instead of literals (values unchanged).
7. The literal `px(4.0)` corners in `dropdown`, `menu`, `snackbar`, `tooltip` and the text field are now `shape::EXTRA_SMALL` (values unchanged).
9. New component `FloatingToolbar` (M3 Expressive floating toolbar container, standard color scheme: pill, `surface_container`, 64dp, 8dp item gap, 16dp edge padding; `.corner()` override).
8. M3 Expressive buttons: `ButtonSize` (5 sizes) and `ButtonShape` (round / square) in the new `components/button_shape.rs`; `Button::size/shape/selected` and `IconButton::size/shape` (all opt-in, defaults unchanged); pressed-corner morph through `ripple::is_pressed`. Per-size padding, icon size and label style are unconfirmed against the spec (see the README section).
10. `SegmentedButton::compact(bool)` (32px high, tighter padding, smaller label/icon; default off) and `FloatingToolbar::height(f32)` (default 64).
11. `Fab::elevation(u8)` (shadow level, default 3).

### Library limitations that matter for a notes app

- `TextField` has **no word-level cursor movement (`Ctrl+Left/Right`), no double-click word select, no auto-scroll while drag-selecting**, `Home`/`End` move by hard line, and IME is only verified single-line. It is not a code editor: a good Markdown editing surface will likely need a custom gpui entity/element or improving `material-for-gpui`.
- No focus restoration after overlays close; `Menu` has no submenus; only ~20 outlined icons in its `assets/icons/` (add Diana's own SVGs under `assets/` if needed).
- Overlays (`Dialog`, `Snackbar`, drawers, sheets) must be children of a non-scrolling `relative()` ancestor; prefer always-render + `.open(bool)` for exit animations.
- GPUI draws an `svg()` only with a color set on the svg itself, never the parent's text color. `Icon` therefore defaults to `on_surface_variant`; to change an icon's color on hover, render a second icon (see `crates/diana-app/src/title_bar.rs`).
- Controlled components (`Switch`, `Checkbox`, `Tabs`, `Navigation*`): the app owns state. Entity components (`TextField`, `Slider`, `Dropdown`, pickers): create with `cx.new`, subscribe to their events, read with `.read(cx)`.

## Planned layout

```
Diana/
├── Cargo.toml            # workspace root
├── AGENTS.md
├── material-for-gpui/    # vendored M3 component library (workspace member)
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
cargo run -p diana-app             # run the app on ./dev-vault (created with demo notes if missing)
cargo run -p diana-app -- <folder> # run on another vault (or set DIANA_VAULT)
cargo test --workspace             # tests
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

Before declaring work done: `cargo fmt --all`, clippy clean, tests pass. If you could not run something (e.g. the GUI), say so explicitly.

Known: `cargo clippy --workspace -- -D warnings` currently fails on 3 old warnings inside `material-for-gpui` (`from_*` self convention, `is_multiple_of` in `time_picker.rs`, `type_complexity` in `interaction.rs`). `cargo clippy -p diana-core -p diana-app` reports nothing for Diana's own crates.

## Architecture guidelines

- **gpui model**: state lives in `Entity<T>` (models/views); update via `cx.update`/`entity.update(cx, ...)` and call `cx.notify()` after mutating state that affects rendering. Views implement `Render`; keep `render` cheap and side-effect free.
- **Actions & keybindings**: define user commands with gpui `actions!`/`Action` and register key bindings centrally; don't handle raw key events in views when an action fits.
- **Async/IO**: never block the UI thread. Use `cx.background_executor().spawn` for file IO, indexing and parsing large notes; return to the UI with `cx.spawn`/`update`.
- **Markdown**: parse with `pulldown-cmark` (or `comrak` if GFM/AST needs outgrow it). Treat the `.md` file as the single source of truth; do not introduce a proprietary on-disk format. Preserve unknown front matter and unrecognised syntax on save (round-trip safe).
- **Editor vs. preview**: keep text buffer, parsing, and rendering as separate layers so the preview can re-render incrementally.
- **Editor (step 1 done: Source editing and saving)**: all editing logic is in `diana_core::Document` (headless, tested); `diana-app/src/editor/` only shapes, paints, hit-tests and forwards input. The buffer holds `\n` only; BOM and CRLF are restored on save, and a note that was not modified is never written. Saves go through `Vault::write_checked` (hash of the file at load time) and never overwrite a file changed on disk; autosave runs 1 s after the last edit and on note switch, window blur, Ctrl+S and close. The editor sits inside the note pane's scroll container and keeps the caret visible through its `ScrollHandle`. Steps 2 (inline rendering) and 3 (block elements) are in `docs/superpowers/specs/2026-11-26-editor-design.md`; layout already allows a different height per line for them.
- **Live rendering (editor step 2 done)**: in Live mode `diana_core::markdown::parse` gives spans per text version (cached in the editor); `display::display_line_for` turns one source line, the spans and the selection into a display line (hidden markers, replaced checkbox, runs, heading level) with a source/display offset map; the layout shapes display lines (headings get their own font size and line height) and converts every offset, so caret, selection, mouse, IME and clipboard stay in source offsets. Reveal rule: an element shows its markers while the selection touches its range (headings: while the caret is on the line). Source mode is the same editor with no spans. Moving the caret inside one element does not rebuild the layout (`reveal_signature`). A line holding an IME composition is shown as source. Toolbar buttons call `Document::apply_format`; a plain click on a task checkbox toggles it, Ctrl/Cmd+click on an http(s) link opens it (in-app note links are not done).
- **Block rendering (editor step 3 done)**: `markdown::parse` also gives list items, quotes, rules, table rows (with `cells`), images and fence markers; `LineDisplay.block` (`LineBlock`) says per line what block it is in as plain data (list indent level and gutter text, quote depth, code line kind, rule, table cells, image). The layout turns that into geometry (`x`, `wrap_width`, code padding, quote bars, gutters, rules, column widths from the shaped cells of the whole table, images) and `element.rs` paints it. Reveal is per line: the line the selection touches shows its source and no block decoration, the other lines of the block stay rendered (except table rows, below). Code blocks are never parsed for inline Markdown and always keep their fence lines; a table with more than 200 rows is shown as source. Tables are edited in place: rows always stay cells (never revealed as source), the caret lives inside a cell, left/right/Tab jump between cells, the `|---|` row takes no space, and columns fill the editor width; typing changes only the typed bytes (no structural editing, no `|` escaping). List indent unit is the first indentation found in the file (2 spaces if none); Enter continues lists and quotes, Tab/Shift+Tab indent and outdent list lines (`list_edit`). Images load from local files only (relative to the note's folder, `%20` decoded) through gpui's asset loader, never from the network; a missing, loading or failed image shows its alt text; the asset cache remembers failures until restart.
- **Keep the editor independent of the UI component library**: the UI library (today `material-for-gpui`) may be replaced. `diana-core` has no UI at all; `diana-app/src/editor/` depends only on `gpui` and `diana-core`, takes its colors through `editor::Palette` and its text color from the text style it is placed in, and a test fails if a file in that folder mentions the component library. `workspace.rs` is the glue: it builds the `Palette` from the theme and hosts the editor. If the editor outgrows this module it can move to its own crate unchanged.
- **GUI tests**: `diana-app` has `gpui` `test-support` as a dev-dependency; editor and workspace behaviour is tested headlessly with `#[gpui::test]`. Painting, mouse and a real IME are not covered by them; check those by running the app.
- **Persistence**: notes → files in the vault; app settings → a TOML/JSON file in the platform config dir (`dirs`/`directories` crate). Write files atomically (temp file + rename) to avoid data loss.
- **Theming**: use `cx.theme()` tokens from `material-for-gpui` (colors, `type_scale`, `shape`, `elevation`) rather than hard-coded colors/sizes. Support light and dark.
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

- Read existing code and the `material-for-gpui/` and gpui 0.2.2 sources before adding UI; don't invent APIs from memory.
- Make focused changes; don't refactor unrelated code or add features that weren't requested.
- Never delete or overwrite user notes in tests or dev runs; use temp directories or a dedicated `./dev-vault/` (git-ignored).
- Don't commit build output (`target/`), local vaults, or secrets.
- Update this file when you change the layout, commands, or conventions above.
