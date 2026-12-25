# Quick Insert Design

> Date: 2026-12-25
> Status: Phase 1 Approved & In Progress

## 1. Overview

Quick Insert lets users expand short inline tokens like `{date}`, `{time}`, `{date+1d}`, or `{title}` into plain Markdown text while writing, without introducing any proprietary syntax on disk (fully adhering to `docs/markdown-format.md`).

### Goals
- **Frictionless inline expansion**: typing a closing `}` (or full-width CJK `｝`) after a recognized token immediately expands it.
- **Discoverable live completion**: typing `{` (or `｛`) opens a lightweight non-focus-stealing popover showing matching tokens alongside their live evaluated previews; it hides automatically when nothing matches.
- **Safe & reversible**: expansion is recorded as its own undo step right after typing `}`, so a single `Ctrl+Z` restores `{date}` literally.
- **Zero false positives in technical text**: never expands inside fenced code blocks, inline code, inline math `$...$`/`$$...$$`, escaped `\{...}`, IME pre-edit composition, or pasted text.
- **Works in both Live and Source modes**: allows expanding `{date}` directly inside YAML front matter in Source mode as well as anywhere in Live mode.
- **Slash menu integration**: `/date`, `/time`, and `/datetime` provide a discoverable alternative via the `/` menu.

### Phased Scope
- **Phase 1 (this implementation)**:
  - Built-in dynamic tokens (`{date}`, `{today}`, `{time}`, `{datetime}`, `{now}`, `{yesterday}`, `{tomorrow}`, `{weekday}`, `{week}`, `{timestamp}`, `{title}`, `{filename}`).
  - Date offset syntax (`{date+Nd}`, `{date-Nd}`, `{date+Nw}`, `{date-Nw}`, `{date+Nm}`, `{date-Nm}`, `{date+Ny}`, `{date-Ny}`, and `today±...`).
  - Auto-expand on closing `}` / `｝` with two-step undo.
  - `{` / `｛` live completion popover with live value preview and offset suggestions.
  - Both Live mode and Source mode support.
  - Slash menu commands `/date`, `/time`, `/datetime`.
  - Settings > Editor toggle and date/time format presets persisted in `config.toml`, with full `en` and `zh-CN` i18n.
- **Phase 2 (future)**:
  - User-defined multi-line snippets in `config.toml` and Settings UI, supporting nested built-in variables and `$0` caret placement.

## 2. Built-in Tokens & Date Offsets

| Token | Aliases | Example (2026-12-25 13:48) | Notes |
|---|---|---|---|
| `{date}` | `{today}` | `2026-12-25` | Formatted via `DateFormat` |
| `{time}` | — | `13:48` | Formatted via `TimeFormat` |
| `{datetime}` | `{now}` | `2026-12-25 13:48` | `{date} {time}` |
| `{yesterday}` | — | `2026-12-24` | `date - 1 day` |
| `{tomorrow}` | — | `2026-12-26` | `date + 1 day` |
| `{weekday}` | — | `Friday` / `星期五` | Follows UI language |
| `{week}` | — | `2026-W52` | ISO 8601 week (`YYYY-Www`) |
| `{timestamp}` | — | `1798177705` | Unix seconds |
| `{title}` | — | Current note title | Strips leading emoji icon; unavailable if no note |
| `{filename}` | — | Current file stem | Keeps leading emoji icon; unavailable if no note |
| `{date±Nu}` | `{today±Nu}` | `{date+1d}` → `2026-12-26` | Units: `d` (days), `w` (weeks), `m` (months), `y` (years) |

Token matching is ASCII case-insensitive (`{DATE}`, `{Date+1D}` work identically).

### Format Presets
- `DateFormat`:
  - `iso` (default): `YYYY-MM-DD` (`%Y-%m-%d`)
  - `slash`: `YYYY/MM/DD` (`%Y/%m/%d`)
  - `dot`: `YYYY.MM.DD` (`%Y.%m.%d`)
  - `cjk`: `YYYY年MM月DD日` (`%Y年%m月%d日`)
- `TimeFormat`:
  - `hm` (default): `HH:mm` (`%H:%M`)
  - `hms`: `HH:mm:ss` (`%H:%M:%S`)

## 3. Interaction & Edge Cases

1. **Delimiters**: accepts `{` or `｛` (`U+FF5B`) as opener and `}` or `｝` (`U+FF5D`) as closer in any combination.
2. **Two-step Undo**:
   - Typing `}` / `｝` inserts the character normally (coalesced into the typing undo group).
   - If the text immediately before the caret forms a valid `{token}`, the editor applies a `FormatEdit` via `Document::apply_edit` (`EditKind::Other`), creating a separate undo entry.
   - Pressing `Ctrl+Z` once restores `{date}`; pressing `Ctrl+Z` again undoes typing.
3. **Context Guards**:
   - Suppressed inside `SpanKind::CodeBlock` and `SpanKind::Code`.
   - Suppressed inside inline LaTeX math (`$...$` and `$$...$$` on the same line).
   - Suppressed when the opener is escaped by an odd number of backslashes (`\{date}`).
   - Suppressed during IME pre-edit composition (`marked_range.is_some()`), non-empty selections, or multi-character pastes.
   - Allowed inside `SpanKind::FrontMatter` and in Source mode (using cached Markdown span parsing).
4. **Live Popover (`{` / `｛`)**:
   - Derived from text + caret, active only when `quick_insert` is enabled and at least one candidate matches.
   - Does not steal focus; intercepts `Up`, `Down`, `Enter`, `Tab`, and `Escape` while visible.
   - Pressing `Escape` dismisses the popover for that opening brace offset only.
   - Selecting a candidate replaces from the opening `{`/`｛` to the caret (also consuming an immediately adjacent closing `}`/`｝` if present) in one undo step.
   - Typing `{date+` or `{date-` dynamically surfaces offset suggestions (`date+1d`, `date+7d`, `date+1w`, etc.) with live previews; typing a complete offset like `{date+3d` shows its live preview at the top.

## 4. Architecture & Module Boundaries

- **`diana-core`** (UI-free, deterministic):
  - `crates/diana-core/src/quick_insert.rs`: `DateFormat`, `TimeFormat`, `QuickInsertConfig`, `ExpandContext`, `QuickInsertTrigger`, `QuickInsertCandidate`, `try_expand_at`, `trigger`, `filter`, `apply_candidate`, `resolve_token`.
  - `crates/diana-core/src/slash.rs`: adds `SlashAction::{Date, Time, DateTime}` (inline, non-block).
- **`diana-app/src/editor/`** (strictly zero `gpui-kit` imports):
  - `QuickInsert` global (`QuickInsertConfig`), note metadata setters (`set_note_meta`), `markdown_spans()` cached helper for both Live and Source modes.
  - `input.rs`: post-insert auto-expansion on closing brace with two-step undo.
  - `suggestions.rs`, `events.rs`, `actions.rs`, `commands.rs`: `QuickInsert` / `QuickInsertKey` events, `quick_insert_anchor()`, `apply_quick_insert()`, key routing.
- **`diana-app` workspace & settings**:
  - `crates/diana-app/src/workspace/menus/quick_insert.rs`: renders the floating completion popover and handles selection/keys.
  - `crates/diana-app/src/workspace/menus/slash.rs` & `slash_menu.rs`: icons and execution for `/date`, `/time`, `/datetime`.
  - `crates/diana-app/src/config.rs` & `crates/diana-app/src/settings/`: persistence (`quick_insert`, `quick_insert_date_format`, `quick_insert_time_format`) and Editor settings UI.
  - `crates/diana-app/locales/{en,zh-CN}.toml`: translations with matching placeholders.
