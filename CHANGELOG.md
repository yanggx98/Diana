# Changelog

All notable changes to Diana are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the versions follow
[Semantic Versioning](https://semver.org/) (while the major version is 0, a new minor version
may change behaviour).

## [Unreleased]

### Changed

- Remove the extra top header space from unlabeled fenced code blocks so top and bottom inner padding stay symmetric, while the copy button continues to float on hover and labeled code blocks keep their language header.

## [0.14.0] - 2026-12-25

### Added

- Add dedicated Folder View overview pages for any folder (including the vault root via the sidebar header), with clickable breadcrumbs, clickable folder Emoji icon, aggregate counts, quick create actions (New Note / New Board / New Folder), in-folder search, recursive subfolder toggle, Name/Modified sorting, Grid (default) and List views, automatic `README.md` / `<FolderName>.md` introduction cards, folder tag filter pills, drag-and-drop moves, and decoupled sidebar chevron expand/collapse vs. folder-name navigation.
- Add Quick Insert (`{date}`, `{time}`, `{datetime}`, `{yesterday}`, `{tomorrow}`, `{weekday}`, `{week}`, `{timestamp}`, `{title}`, `{filename}`, and date offsets like `{date+1d}` / `{date-7d}`) with closing-brace auto-expansion (including full-width `｛...｝`), single-`Ctrl+Z` undo back to the literal token, a `{` live completion popover with real-time value previews, Source-mode and YAML front matter support, `/date` `/time` `/datetime` slash commands, and date/time format settings.
- Add smooth expand/collapse transition animations (accordion reveal and rotating chevron) to sidebar file tree folders.
- Support Shift range and Ctrl/Cmd toggle multi-selection for notes in the sidebar file tree, including multi-note drag-and-drop (to folders or whiteboards) and batch move to trash.
- Automatically convert pasted tab-separated tabular text (TSV) into standard GFM Markdown tables on `Ctrl+V` in both Live and Source modes (with `Ctrl+Shift+V` remaining plain-text paste, and code blocks / front matter / existing tables left untouched).
- Support dragging blocks directly into list items by moving horizontally into the list item's content column (`DropTarget::InsideList`), with an indented drop indicator.
- Add progressive multi-level editor selection (`Alt+Shift+Right` to expand, `Alt+Shift+Left` to shrink) across words, paired ASCII/CJK brackets and quotes, two-step inline Markdown spans (inner content then full syntax), sentences, lines and table cells, code block bodies and blocks, nested list and callout/quote hierarchies, heading sections, and the document body in both Live and Source modes.

### Changed

- Refine the `[[` note-link completion popover layout with roomier two-line rows, clearer title/path typography hierarchy, aligned icon slots, wider width, and smooth keyboard-tracked scrolling.
- Redesign typing sounds with two 44.1 kHz CC0-1.0 real snow-crunch profiles (**Soft Snow** / 深闷软雪 as default and **Crisp Snow** / 真实踩雪), each with 6 key variants, 2 Space/Enter/Backspace variants, and 4 layered damped key-up tails.
- Upgrade the typing sound engine (`diana-app/src/sound.rs`) with pre-baked near-field stereo desk reflections, equal-power stereo panning, cadence-aware velocity dynamics, rapid Backspace attenuation, soft limiting, and a rhythmic multi-keystroke Preview phrase in Settings.
- Replace the sidebar file tree header shortcut icons with one-click Expand All and Collapse All folder buttons (root-level New Note / New Board / New Folder remain available via right-clicking empty space in the file tree).
- Start the sidebar file tree with only the active note's ancestor folder chain expanded instead of expanding all top-level folders by default.

### Fixed

- Preserve ordinary blockquotes and the final newline state when dragging blocks. Keep a tight heading gap when moving a paragraph away and restore original spacing on a direct return drag.
- Give separate paragraphs inside list items their own drag handles and move descendants with their parent item.
- Count words and tags across the entire note in Folder View, including content beyond the first 64 KiB.
- Stop unindented lines immediately following a list item (CommonMark lazy continuations) from inheriting list indentation in Live mode.
- Stop block drag-and-drop and block reordering from inserting extra blank lines above and below dropped blocks unless CommonMark/GFM syntax strictly requires a separator.
- Prevent two adjacent callouts placed back-to-back without a blank line from merging into a single callout card.
- Fix a panic on multi-byte UTF-8 characters when dragging a mouse selection immediately after an edit (such as CJK auto-spacing on leaving a line) before the next layout paint.
- Render GFM tables that immediately follow a paragraph without an intervening blank line (including after deleting the blank line above a table).
- Stop blockquotes and callouts from absorbing unquoted lazy continuation lines (such as a table or paragraph immediately following a quote without a blank line), preserving independent block handles and table spacing.

### Removed

- Remove the typing sound mute toggle button from the note header bar (typing sound remains configurable in Settings > Editor).
- Remove the insert drawing button from the note header bar (still accessible via `/draw`, `/canvas`, or `/画板`).

## [0.13.1] - 2026-12-23

### Changed

- Upgrade the outline panel to viewport scroll-spy tracking based on heading visual coordinates with an upper reading line, bottom-of-document fallback, subtle highlights for headings currently in view, click-jump locking until manual scroll, and automatic scrolling for long outlines.

### Fixed

- Parse CJK-friendly `**strong**`, `*emphasis*`, and `***both***` delimiters adjacent to CJK characters and smart/fullwidth punctuation (e.g. `说**“重点”**，`) in Live mode.

## [0.13.0] - 2026-12-22

### Added

- Add **Open in File Explorer** to the file tree right-click menus for notes, whiteboards, and folders.

### Fixed

- Prevent sidebar note and whiteboard icons from misaligning when long titles overflow the tree row width.

## [0.12.0] - 2026-12-20

### Added

- Add a native vector **Custom Canvas** drawing modal (`/draw`, `/canvas`, `/画板`, or the note header button) that saves standalone, single-file editable `.svg` drawings in `assets/` using standard `![](assets/...)` Markdown image syntax with embedded `diana-canvas-v1` metadata. Includes an infinite pan/zoom canvas (`25%`–`400%`) with dots/lines/blank guides, toggleable `20 px` grid snapping and live smart alignment guides (`Alt` bypass), 11 tools (Select with marquee, group-aware selection, 8 circular resize handles, and direct connector endpoint handles; Hand; smoothed Freehand Pen; translucent wide-stroke square-nib Highlighter; Rectangle with 4 corner radii; Ellipse; Diamond; Line and Arrow with 4 independent start/end arrowheads and magnetic shape edge/vertex snapping that follows moves and resizes; transparent inline Chinese IME Text; multi-line Text Card; and sweep Eraser), transparent inline double-click / `Enter` centered shape labels on fillable shapes, grouping/ungrouping (`Ctrl+G` / `Ctrl+Shift+G`), copy/paste/duplicate (`Ctrl+C`/`V`/`D`), 6-way alignment and horizontal/vertical distribution, OS clipboard screenshot paste and drag-and-drop local image annotation (stored safely as inline Base64 raster `<image>` inside the SVG), an 8-color light/dark semantic palette, 9 flat fill styles (`None`, `Tint`, `Card`, `Hatch`, `CrossHatch`, `Dots`, `Solid`, `Zigzag`, `Marker`), 3 stroke widths, solid/dashed lines, deterministic `Crisp` and `Sketch` stroke feels (`canvas_stroke_feel`) and 4 embedded drawing frame styles (`canvas_frame_style`: Paper card, Dotted card, Dotted flat, Subtle tint) in **Settings > Editor**, undo/redo, minimal floating pill controls with a contextual selection bar and fullscreen toggle, unsaved-changes confirmation, PNG clipboard export, theme-aware note previews, and conflict-safe in-place re-editing (via hover button or image right-click menu) without modifying the `.md` file.
- Add **Standalone Whiteboards** (`.svg` files managed alongside `.md` notes in the sidebar via the New Board button and folder context menu, excluding `assets/` inline drawings) that open directly in the main content pane with 1 s debounced conflict-checked autosave, minimal/focus mode support, and a unified spatial canvas combining all vector drawing tools with free-form multi-line **Text Cards** (`C`) and live-preview **Note Cards** (`N` searchable picker or drag-and-drop `.md` notes straight from the sidebar onto the board, with one-click / double-click jump to notes, magnetic connector snapping, live preview updates on note edits, and automatic relative-path rewriting when notes, folders, or boards are renamed or moved).
- Add a right-click style context menu on canvas shapes and direct edge-hover anchor snapping in Select mode to drag connectors straight from shape borders.

### Changed

- Give oil pastel strokes uneven edges and tapered streaks of pigment that follow the drawing direction.
- Give canvas crayon strokes broader, flat tips, denser pigment and fine, irregular gaps that reveal the paper.
- Move canvas shape style (`canvas_stroke_feel`) and embedded drawing frame style (`canvas_frame_style`) into **Settings > Rendering style** with a live preview, add a global canvas brush selector (`canvas_stroke_brush`: Default, Crayon, Oil pastel, Marker), and apply both shape style and brush globally to all existing drawings, boards, and embedded note previews.
- Upgrade `Sketch` canvas stroke rendering with cubic-Bézier lines, corner overshoots, primary/secondary pass weight and opacity differentiation, organic straight-plus-arc rounded rectangles, contour-matched solid fills, single-pass dashed strokes, and sketchy filled arrowheads.
- Treat unfilled canvas shapes (`FillStyle::None`) identically to filled shapes during hit testing so clicking anywhere inside them selects or drags them.

## [0.11.1] - 2026-12-17

### Changed

- Apply automatic CJK spacing when the caret leaves an edited line or table cell in Live mode, covering Enter as well as arrow, mouse, and Tab navigation without modifying unedited lines.
- Exit a table onto a new paragraph line when pressing Enter in its last cell instead of adding a new row.
- Remove the duplicate sync button from the bottom-left sidebar footer and left-align the Settings button.

### Fixed

- Keep table rows rendered as cells with composition underlines during IME input instead of reverting to raw Markdown source.
- Delete an empty table body row in a single Backspace and return the caret to the end of the previous cell, and step across cell boundaries on Backspace without breaking table pipes.
- Prevent plain text lines immediately below a table (with no unescaped `|`) from being rendered as table rows.
- Strip only the list marker on Backspace in an empty list item (`- `, `1. `, `- [ ] `) and stay on the line so plain text can be typed instead of jumping back to the previous list item.
- Align the note title in minimal (focus) mode with the Live editor content column.

## [0.11.0] - 2026-12-13

### Added

- Sync after pending saves finish. Review Git conflicts in Live mode with word highlights and keep the local, remote or both versions per section. Use Source for manual edits. Continue sync leaves unrelated files unstaged.
- Preview paired deletion in coral in Live mode. Backspace and Delete unwrap inline formatting or remove empty pairs in one undoable step. Toggle it in Settings > Editor.
- Choose Classic, Diamond, or Diamond with guides for unordered lists in Live mode using preview cards in Editor settings.
- Add an optional weather canvas behind the note editor with independent precipitation (`Clear`, `Rain`, `Storm`, `Snow`, `Petals`, `Leaves`) and wind (`Still`, `Breeze`, `Gusts`) layers, text-column fade, block-top interactions (rain splashes, snow caps blown into drifting dust by gusts, and resting petals/leaves lifted by gusts), toggleable storm lightning, `0 fps` dormancy when idle or unfocused, and persistence in `config.toml` (`weather_precip`, `weather_wind`, `weather_avoid_text`, `weather_lightning`) under **Settings > Editor**.

### Changed

- Unify Live mode spacing between paragraphs, headings, lists, quotes and rendered blocks. Adjacent cards and code blocks share a margin, and explicit blank lines keep their full height.
- Apply automatic CJK spacing only when Enter finishes a line in Live mode, leaving typing and IME commits untouched. Undo restores the line and its spacing together.
- Keep note and folder icons in a Git-friendly `.diana/icons.toml` file, and migrate existing SQLite icons with a local backup.
- Keep Diana's SQLite database and link-card caches local, removing previously tracked cache files from Git while preserving the local copies.
- Reuse a local SQLite link index when opening a vault, updating modified notes in the background and loading backlinks when needed.
- Group list, highlight, and link card appearance in Rendering Styles, with live list spacing and link card previews with abstract covers. Link card data controls are now in General.
- Refactor block drag-and-drop to use a free 2D `0.80×` scaled translucent floating preview card, a global indentation-aware horizontal drop indicator bar, smooth callout container expansion when targeting inside a callout (including its last position or an empty callout), and post-drop settle-in with neighbor FLIP transitions.

### Fixed

- Keep unsaved edits when retrying a vault switch, renaming or moving a note, and keep autosave running when other files change. Avoid false conflicts after a failed vault switch.
- Restore Windows sidebar icons when their saved paths use different capitalization from the vault.
- Wait for an in-progress save and any newer edits before switching notes, so rapid switches cannot start overlapping writes.
- Expand callout header selection lift, block menu bounds, and delete animation to cover the entire callout card rather than only its header line, and inset lifted child cards cleanly inside callouts.
- Avoid inserting spurious blank lines when dragging blocks into or out of callouts in tight single-newline notes, and clamp selection highlight rectangles inside nested code blocks.

## [0.10.0] - 2026-12-08

### Added

- Support nesting other blocks inside callouts (headings, bullet/numbered/task lists with `Enter`/`Tab`/`Shift+Tab`/`Backspace` editing, fenced code blocks with syntax highlighting and clean copying, tables with in-place editing, standalone images, horizontal rules, and nested blockquotes); nested callouts inside callouts remain unsupported.
- Upgrade the right-hand outline panel to show both backlinks (with line context snippets that jump directly to the link occurrence) and live outgoing links (with `#heading` anchors and missing/broken link indicators), and keep the panel available even on notes without headings.
- Enhance note-link completion with full-width `【【` trigger support, in-note (`[[#heading`) and cross-note (`[[note#heading`) heading anchor completion, custom display labels (`[[note|label`), and one-step "Create note" for missing targets.
- Automatically rewrite affected relative/root Markdown links across the vault (and in the open editor) when renaming a note or folder, preserving link text, `#anchor`, titles, `./`, `%20`, and `<...>` formatting while skipping code blocks, inline code, HTML comments, and front matter.
- Add an interactive Local (1-hop / 2-hop) and Global **Link Graph** (`Ctrl/Cmd+Shift+G` or title-bar button) with pan, zoom, node dragging, neighbor highlighting, orphan/broken-link filters, and click/double-click navigation.
- Support dragging and dropping notes and folders in the sidebar file tree to reorganize directory structure (into any folder, onto a sibling note's folder, or onto the root tree area), with automatic Markdown link rewriting, icon preservation, and cycle/overwrite protection.
- Support dragging blocks into, within, and out of callouts (automatically adding/removing `> ` prefixes while keeping callout headers moving the whole card and blocking callout-in-callout nesting) and dragging top-level blocks into list items.
- Automatically insert spaces between CJK characters and inline code spans (`` `code` ``) during both Live auto-spacing and `Alt+Shift+F` spacing formatting without modifying code contents.
- Indent and outdent selected lines on `Tab` / `Shift+Tab` in Source mode instead of replacing the selection with spaces.
- Add writing flow micro-interactions: single-line selection wrapping on delimiter keystrokes (keeping inner text selected for double-tap `**bold**` / `==highlight==`), smart paste (URL over selection turns into `[text](url)`, multi-line paste inherits blockquote prefixes and list indentation, plus `Ctrl/Cmd+Shift+V` for plain paste), `Tab` jump-out over closing inline delimiters, CJK punctuation shortcuts (`···` for fenced code blocks, `＝＝` for `==`, `》 ` for `> `), and subtle undo/redo range flash highlights.
- Allow desktop pets to perch and stroll on visible document blocks (horizontal rules, code blocks, callouts, images, diagrams, and link cards) via drag-and-drop or autonomous parabolic jumps, with gentle scroll-inertia hops, automatic dismount before scrolling out of view, cursor-block avoidance, and a toggle in **Settings > Pets** (`pet_roam_blocks`).

### Fixed

- Fix desktop pets failing to jump onto centered document blocks from the far left or right edges in wide/fullscreen windows by flying a drag-free parabolic arc with adaptive apex height and symplectic Euler velocity compensation.

## [0.9.0] - 2026-12-07

### Added

- Add **Sylphy** (**希露菲**) as a desktop pet companion with a `16 × 12` Mascot mini white-haired elf dumpling style and a `16 × 16` Chibi long-elf-ear & braided-belt style, with exported sprite sheets in `assets/pet/sylphy/` and `assets/pet/chibi/sylphy/`.
- Add **Eris** (**艾莉丝**) as a desktop pet companion with a dual-form `16 × 12` Mascot style (mini boxy dumpling when calm, transforming into a fiery "Mad Dog" crimson wildcat while typing, jumping happily, or being dragged) and a `16 × 16` Chibi swordswoman style, with exported sprite sheets in `assets/pet/eris/` and `assets/pet/chibi/eris/`.
- Automatically insert spaces between CJK characters and ASCII letters/digits while typing in Live mode (enabled by default, configurable as `auto_space` in Settings > Editor), and add a one-step formatting command via `Alt+Shift+F` or the editor right-click menu that skips code, URLs, images, tags, front matter, and math.
- Add syntax highlighting for `powershell` (`pwsh`, `ps`, `ps1`, `psm1`, `psd1`) fenced code blocks and case-insensitive syntax name fallback.

### Changed

- Default Tab and list indentation to 4 spaces (instead of 2) so a single Tab reliably nests ordered and unordered list items in CommonMark.
- Automatically renumber ordered list items (and affected siblings) on `Tab`, `Shift+Tab`, and `Enter` outdent.
- Split lists into individual list-item and nested-block handles (`block_edit`) so nested code blocks, link cards, diagrams, and individual list items can be deleted, copied, converted, or dragged across nesting levels with automatic re-indentation.
- Keep desktop pets visible in minimal (focus) mode when enabled.

### Fixed

- Hide leading indentation on list continuation lines and avoid applying list-item spacing between an item and its own continuation lines.
- Properly indent, highlight, and align fenced code blocks, link cards (`card`), and diagram blocks (`mermaid`, `plantuml`, `math`) nested inside list items, and preserve list indentation on `Enter` and single-press `Backspace` inside indented code blocks.
- Allow pressing `Backspace` right after a list marker or task box to remove the empty list row (or strip the marker) in one press.
- Reserve left padding for macOS traffic light window buttons in the sidebar header and minimal-mode note header so they no longer overlap UI controls.

## [0.8.0] - 2026-12-07

### Added

- Add optional multi-pet pixel-art desktop companions (**Gemini**, **Claude**, **DeepSeek**, and **GPT**, with clickable time-of-day habitat props) in the bottom-right corner of the note pane, supporting two switchable pixel styles (`16 × 12` boxy mascot and `16 × 16` big-head 9px-body chibi), co-presence, 4-high tower stacking (dragging a lower pet tumbles riders above), gentle autonomous strolling and bump/greet encounters, typing/save reactions, poke/pet/feed interactions, drag-and-bounce physics, automatic `0 fps` dormancy when idle or unfocused, automatic hiding in minimal mode, and a dedicated **Settings > Pets** tab with live pixel previews (`show_pet`, `enabled_pets`, `pet_prop`, and `pet_style` in `config.toml`), along with exported sprite sheets in `assets/pet/`.
- Double-tap `Ctrl` inside the editor to select the block under the caret and toggle its block action menu (with the paper-lift highlight), and navigate or confirm block menu items with arrow keys (`Up` / `Down` / `Right` / `Left`) and `Enter`.
- Support creating folders inline in the sidebar tree (including multi-level paths like `a/b/c`) and highlight the active note's direct parent folder subtree with a subtle background tint.
- Add optional mechanical keyboard typing sound effects in Settings > Editor (off by default, with volume control, preview, Chinese IME composition/commit feedback, and a quick mute toggle in the note header when enabled; persisted as `typing_sound`, `typing_sound_profile`, and `typing_sound_volume` in `config.toml`).
- Animate Callout card folding and unfolding with smooth height transitions, clipped body fading, downstream line sliding, and chevron rotation.
- Add paint-only block deletion animations (`Clip` and `Spring` styles, respecting the `block_anim` setting) with smooth downstream collapse across block handle deletion, cards, tables, pictures, empty Callouts, empty fenced code blocks, and multi-line selections; pressing Backspace inside an empty fenced code block now removes both opening and closing fences together.
- Smoothly glide the viewport when typing, wrapping, or pressing Enter with dynamic comfort margins and generous bottom overscroll (~40% viewport height), and add an optional Typewriter scrolling toggle in Settings > Editor (persisted as `typewriter_mode` in `config.toml`) with configurable unfocused-block dimming (`typewriter_dim`, `typewriter_dim_opacity`, `typewriter_dim_shade`, and `typewriter_dim_divider`) featuring crisp midpoint boundaries, tinted surface contrast, optional 1 px divider lines, and automatic fade-out while browsing with the wheel or touchpad.
- Smoothly scroll to headings when clicking the note outline with a subtle fade-out highlight pulse on the destination heading (centering the heading in Typewriter mode), and add an Outline jump scrolling selector (`Smart` / `Full` / `Instant`, persisted as `outline_scroll` in `config.toml`) in Settings > Editor.

### Changed

- Replace the flat block selection highlight (when opening a block handle menu) with a subtle paper-lift effect that raises the selected block and its handle by 2 px over a soft two-layer drop shadow and crisp 1 px border.
- Animate switching between the sidebar Notes tree and Tags view (as well as drilling into and back out of a tag's notes) with synchronized full-width horizontal slide transitions, smoothly blended tab labels, and preserved scroll positions.

### Fixed

- Prevent the editor from jumping vertically when toggling between minimal (focus) mode and normal mode by accounting for the collapsing header chrome in scroll compensation and matching minimal-mode top padding to the header plus normal top padding.
- Fix the dark mode window close button hover and active colors to use deep red with a white `×` icon instead of the component library's low-contrast red-on-pink default.
- Keep fenced code blocks rendered inside their box with monospace styling and IME underline while composing text with an input method (including on the opening fence line).
- Keep ATX heading font size, bold weight, and spacing stable while composing text with an input method after `# `.
- Allow Backspace at an empty Callout title (when the body is also empty) to delete the Callout block cleanly instead of getting stuck.
- Count CJK characters individually and strip YAML front matter, Markdown syntax markers, Callout headers, images, and `card` blocks in the note word counter.

## [0.7.0] - 2026-12-04

### Added

- Add configurable block creation animations in Settings > Editor (`off`, `clip`, `spring`, `wipe`, `stagger`, `pulse`, persisted as `block_anim` in `config.toml`) when inserting blocks via slash commands or adding images in Live mode.

## [0.6.0] - 2026-12-04

### Added

- Add a "Smooth cursor" setting in Settings > Editor (persisted in `config.toml`) to glide the text cursor smoothly as you type or move.

### Changed

- Add unified cubic ease-out entrance transitions across floating menus, toolbars, find bar, global search panel, modal dialogs, properties panel, note switching, and the image lightbox (including smooth zoom, reset, and prev/next slide transitions).
- Animate the right outline panel's expand/collapse and active heading indicator, add a scroll-driven hairline shadow under the note header, and add sliding selection indicators for the sidebar Notes/Tags switcher and note tree.
- Refine editor micro-interactions with smooth breathing caret blink, fade-in/out block drag handles, progressive checkbox checkmark strokes, and subtle breathing loading pulses for link cards and diagrams.

### Fixed

- Keep the background steady when hovering over an already-selected note in the sidebar tree or tag list.

## [0.5.0] - 2026-12-03

### Added

- Customize body (Live mode) and code/Source mode fonts with separate primary and fallback system font families, searchable font pickers, and live previews in Settings > Editor.
- Remember minimal mode between runs.
- Enhance the image lightbox with scroll-wheel/button zoom, drag-to-pan, double-click reset, keyboard shortcuts, and previous/next navigation across all images in a note.
- Add Callout conversion (both to and from Callout blocks) to the block handle's "Turn into" menu.
- Add note link completion triggered by `[[query` or `[label](query` that inserts standard relative Markdown links.
- Keep Mermaid, PlantUML and Math blocks rendered on focus and add a per-block segmented switcher (`Code` / `Both` / `View`) to toggle between source, split live preview, and rendered modes.
- Add an Attachments tab in Settings to scan `assets/` folders for unreferenced images, preview them, and move selected files to the system trash.
- Add Link Cards (```` ```card ```` fenced blocks) with five coexisting rendering styles (`classic`, `compact`, `banner`, `media`, `minimal`), `/card` slash command, SSRF-safe background webpage metadata/image fetching cached under `.diana/`, hover action bar, right-click menu, and Settings controls.

### Changed

- Move Callout settings and Link Card actions/style picker into the unified block handle menu, and edit Callout titles and blockquotes directly in Live mode without reverting to raw Markdown.
- Unify block controls for code, callouts, diagrams, math and link cards into matching compact icon buttons with hover, press and active-pill feedback, tooltips and shared click targets.
- Animate the Source/Live mode pill transition and select rendered Mermaid, PlantUML and Math blocks with an image-style selection ring instead of a blinking caret.
- Unify Settings sidebar selection styling with the file tree's rounded highlight row.
- Enforce single-instance startup so launching Diana while it is already running focuses the existing window instead of opening a second one.

### Fixed

- Restore full line height for blank lines in Live mode so the caret between blocks never shrinks.
- Respect system/environment HTTP(S) proxies and TUN Fake-IP (`198.18.0.0/15`) when fetching Link Card metadata and images, and crop card cover images with `object-fit: cover` instead of stretching them.
- Anchor the block handle menu cleanly above/below the block or viewport floor instead of floating high when space is tight.
- Keep fold and copy controls visible while clicking into rendered blocks to edit them.
- Keep Callout controls steady while editing the header and draw inline code backgrounds only on the wrapped rows that contain code.
- Keep code, diagram and math controls alongside the opening fence while editing source.
- Show only emojis actually present in the active emoji pack inside the emoji picker instead of mixing in system-font fallback glyphs.
- Rasterize SVG emojis and Lanczos3-resize PNG emojis to their exact on-screen physical pixel size (`logical_size * scale_factor`) so sidebar, title bar, picker, and editor emojis stay smooth without GPU downsampling aliasing.

## [0.4.0] - 2026-12-02

### Added

- Set or remove custom emoji icons on sidebar folders via the folder right-click menu, persisted in `.diana/diana.db` and preserved across folder renames.
- Bind `Ctrl+Shift+F` (`Cmd+Shift+F`) and `Ctrl+P` (`Cmd+P`) to global vault search alongside `Ctrl+Space` so global search opens reliably while typing in the editor with Windows IME active.

### Changed

- Redesign the Settings window with a lightweight left category rail (with accent indicator and footer version) and frameless hairline-divided sections, with compact pill-style segmented controls and a non-stretched sidebar Settings button.
- Add vertical breathing space between items in the sidebar file tree and tag lists.

### Fixed

- Rasterize SVG emoji packs at 128×128 (and fetch 128px Noto / SVG Twemoji assets) with aspect-preserving `ObjectFit::Contain` so emoji icons stay sharp on HiDPI displays.
- Render active emoji pack images inside editor note text and callout headers instead of falling back to the system emoji font.

## [0.3.0] - 2026-12-02

### Added

- Preview Mermaid flowcharts and sequence diagrams offline in Live mode and insert a starter diagram from the slash menu.
- Preview PlantUML (`plantuml`, `puml`, `uml`) diagrams offline in Live mode with light/dark theme styling and insert a starter diagram via `/plantuml`.
- Double-click rendered Mermaid or PlantUML diagrams to enlarge them in the lightbox, and render additional Mermaid diagram types (class, state, ER, Gantt, mindmap, pie).
- Edit front matter properties and tags inline from the Live-mode properties header without touching unrelated YAML keys or comments.
- Download, SHA-256 verify, and install Diana updates directly from Settings > About, with one-click restart.
- Convert blocks via a Turn into section in the block handle menu (paragraph, headings, lists, tasks, quote, code block).
- Jump to `#heading` and `note.md#heading` anchors on Ctrl/Cmd+click and browse Backlinks in the outline panel.
- Render `math`/`latex`/`tex`/`katex` fenced blocks offline in Live mode via `latex-rust`, with `/math` in the slash menu.
- Add Callout blocks (`> [!type|color=... icon=...][+-] title`) with theme-aware colors, custom emojis, folding, in-card Live editing, visual style/icon pickers, and `/callout` in the slash menu.
- Support uploading, dropping, linking, and opening non-image file attachments (`[name](assets/...)`) via drag-and-drop, toolbar button, or `/attachment`.
- Add `/properties` to the slash menu to quickly open the inline properties editor or insert front matter.
- Add a Line spacing (`line_height`) setting under Settings > Editor (saved in `config.toml`) to adjust vertical line spacing in Live and Source modes.
- Support `==highlight==` syntax in Live mode with toolbar button, `Ctrl/Cmd+Shift+H` shortcut, and 11 highlight styles (including hand-drawn brush, double underline, and circle) across 7 theme-aware colors in Settings > Editor.
- Add configurable editor typography and reading rhythm settings in Settings > Editor (font style preset, font size with `Ctrl/Cmd + =/-/0` zoom shortcuts, reading width, paragraph spacing, list item spacing, block margin, and heading top space), persisted in `config.toml`.
- Bundle open-source `LXGW WenKai Lite` (for CJK + Latin serif/book reading) and `JetBrains Mono` (for code blocks, inline code, and Source mode) so font presets work offline across platforms including Chinese text.
- Add a Notion-style horizontal selection formatting menu on non-empty Live selections and allow right-clicking in the note body to open the `/` command menu at the pointer without modifying the document.

### Changed

- Remove the horizontal divider line below the note title in minimal mode.
- Redesign the app icon with a minimalist flat warm-cream and fountain-pen nib mark.
- Give Mermaid previews softly rounded nodes, thin outlines and neutral light and dark palettes.
- Hide front matter source lines in Live mode when the properties header renders them (still editable in Source mode).
- Rename notes and folders inline in the sidebar instead of in a modal dialog, and start newly created notes in inline filename edit mode.
- Balance code block vertical padding, add vertical breathing room around headings, highlight the entire block when its handle menu is open, and slide the block menu out to the left of the handle.
- Move the word count to the title bar to the left of the note name, let the note content and outline extend to the bottom edge of the window, and float the update notice at the bottom left only when an update is available.
- Store `config.toml` and downloaded `emoji/` packs in the application's installation root directory (next to the executable / `.app` bundle) instead of OS config/data directories.
- Improve Live-mode reading rhythm with tighter wrapped heading line heights, stronger asymmetric heading spacing, tiered heading weights, rounded inline code pills, softer link underlines, dimmed strikethrough and completed task items, and tiered nested list bullets.
- Remove the fixed 40 px formatting toolbar (moving Find in Note to the title bar), unify floating menu and dialog surfaces with consistent rounded corners and multi-layer soft shadows, and redesign the emoji picker in a Notion-style anchored popover without a dimmed backdrop.
- Soften dark mode from near-black (`#0a0a0a`) to a layered charcoal palette (`#1b1b1e` sidebar, `#212124` editor, `#29292e` popovers) with matching borders, interactive fills, and dark Mermaid diagram tones.

### Fixed

- Allow Up and Down arrow keys to move the caret out of code blocks (and other padded lines) instead of getting trapped in block padding.
- Map clicks at the leftmost edge of an unrevealed heading in Live mode to the start of the line (before `#`) instead of after `# `.
- Align block handles vertically with the first line of text (past top padding) and align checked and unchecked task checkboxes consistently across fallback fonts.
- Fix duplicate accessibility node ID panics in the emoji picker when an emoji appeared in both Recent and category rows, and allow mouse-wheel scrolling inside the slash command menu.

## [0.2.1] - 2026-11-28

### Fixed

- Validate file watching on macOS using vault changes instead of platform-specific event flags.

## [0.2.0] - 2026-11-28

### Added

- Switch the interface between English, Simplified Chinese and the system language in Settings.

### Changed

- App settings use `config.toml`. Diana imports settings from an existing `config.json` on first load and keeps it as a backup.

### Fixed

- Opening the Windows release executable no longer opens a console window.

## [0.1.1] - 2026-11-28

### Added

- Update check: Diana looks for a newer stable release on GitHub once a day in the background
  (and from Settings > About), shows "Update x.y.z available" in the status bar, and lets you
  open the release page or skip that version. It can be turned off in Settings. Nothing is
  downloaded or installed by the app yet.
- Settings > About shows the version of the running build.
- GitHub Actions: CI checks formatting, Clippy and tests on Windows, Linux and macOS. Pushing a
  release tag publishes Windows x64, Linux x64, and macOS Intel and Apple Silicon archives with
  SHA-256 checksums and release notes.

### Fixed

- Moving notes and folders to the Trash on macOS works without Finder automation permission.

## [0.1.0] - 2026-11-28

First tagged version of Diana: a local-first Markdown notes app (plain `.md` files in a folder)
built on gpui and gpui-kit.

### Added

- **Editor**: Source and Live modes (Ctrl/Cmd+Shift+L), headless editing model with undo and
  redo, IME support, autosave and conflict-safe saving (a note changed on disk is never
  overwritten). Live mode renders headings, emphasis, links, task lists, lists, quotes, rules,
  tables, code blocks and images while keeping the file plain CommonMark + GFM.
- **Formatting**: toolbar and shortcuts for bold, italic, link, inline code and strikethrough;
  a slash menu for inserting blocks.
- **Code blocks**: syntax highlighting, a bordered box with language label, a copy button, and
  fences hidden while the caret is outside the block.
- **Tables**: edited in place (Tab/Enter between cells), with a right-click menu for rows,
  columns and alignment.
- **Images**: local images in notes, paste and drop of pictures into an `assets` folder, a large
  view on double click, borders and shadows.
- **Block handles**: a handle beside every block to drag it to a new place (the block lifts
  onto a card while its neighbours ease aside), plus a menu with Move up, Move down, Copy block
  and Delete block, and Alt+Up / Alt+Down. Table rows and columns have handles too.
- **Vault**: open any folder and remember it, folder tree with rename, move to trash and
  create, outline with jump to headings, note icons from emoji (with downloadable emoji packs),
  note links, tags with a tag browser, front matter shown read-only.
- **Search**: full-text search over the vault (substring or regex) and a find bar in the open
  note.
- **App**: minimal mode, a settings window, a Git sync panel, watching the vault for changes
  made outside Diana, light and dark themes, the app icon in the Windows executable.

### Fixed

- Two fenced code blocks with nothing between them are drawn as two boxes.
- The border and shadow of a picture as wide as the editor are no longer clipped at its edges.

[Unreleased]: https://github.com/yanggx98/Diana/compare/v0.14.0...HEAD
[0.14.0]: https://github.com/yanggx98/Diana/compare/v0.13.1...v0.14.0
[0.13.1]: https://github.com/yanggx98/Diana/compare/v0.13.0...v0.13.1
[0.13.0]: https://github.com/yanggx98/Diana/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/yanggx98/Diana/compare/v0.11.1...v0.12.0
[0.11.1]: https://github.com/yanggx98/Diana/compare/v0.11.0...v0.11.1
[0.11.0]: https://github.com/yanggx98/Diana/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/yanggx98/Diana/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/yanggx98/Diana/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/yanggx98/Diana/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/yanggx98/Diana/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/yanggx98/Diana/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/yanggx98/Diana/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/yanggx98/Diana/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/yanggx98/Diana/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/yanggx98/Diana/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/yanggx98/Diana/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/yanggx98/Diana/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/yanggx98/Diana/releases/tag/v0.1.0
