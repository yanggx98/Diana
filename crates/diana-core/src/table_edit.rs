//! Structural edits of a GFM table: rows and columns added and removed, column alignment, the
//! whole table removed. Pure functions over the note text; the editor applies the result.
//!
//! An edit rewrites the table in the plain `| a | b |` form (one space inside the pipes),
//! keeping the text of every cell as it was written. A table with extra cells in a row keeps
//! them (the table gets as many columns as its widest row) so nothing typed is lost.

use std::ops::Range;

use crate::{
    FormatEdit, Selection,
    markdown::{Span, SpanKind},
};

/// How a column's text is aligned (the delimiter row: `---`, `:---`, `:---:`, `---:`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColumnAlign {
    #[default]
    None,
    Left,
    Center,
    Right,
}

/// What to do to the table the caret is in. `Row` and `Column` are those of the caret's cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableOp {
    /// Not on the header row (nothing can go above it).
    InsertRowAbove,
    InsertRowBelow,
    /// A new empty row at the end of the table, the caret in its first cell.
    AppendRow,
    /// Not the header row.
    DeleteRow,
    InsertColumnLeft,
    InsertColumnRight,
    /// Not the last column that is left.
    DeleteColumn,
    Align(ColumnAlign),
    DeleteTable,
    /// Move a body row before another row using indexes that include the fixed header at 0.
    MoveRow {
        from: usize,
        to: usize,
    },
    /// Move a column before another column, moving its alignment with it.
    MoveColumn {
        from: usize,
        to: usize,
    },
}

/// A table read from the text.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Table {
    /// The indentation of the header line, kept on every line.
    indent: String,
    header: Vec<String>,
    aligns: Vec<ColumnAlign>,
    body: Vec<Vec<String>>,
}

/// Where the caret is in a table: a row (`None` is the header, `Some(i)` the body row `i`, a
/// caret on the delimiter row counts as the header) and a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cell {
    row: Option<usize>,
    column: usize,
}

/// The edit that applies `op` to the table the caret (`caret`, a byte offset into `text`) is in,
/// or `None` when there is no table there or the operation does not make sense (deleting the
/// header, the last column, ...). `spans` are the text's parsed spans.
pub fn apply(text: &str, spans: &[Span], caret: usize, op: TableOp) -> Option<FormatEdit> {
    let (lines, caret_line) = table_lines(text, spans, caret)?;
    apply_to_table(text, &lines, caret_line, caret, None, op)
}

/// Applies an operation to the table beginning at the given source line offset.
pub fn apply_at(text: &str, spans: &[Span], table_start: usize, op: TableOp) -> Option<FormatEdit> {
    apply_at_target(text, spans, table_start, None, op)
}

/// Applies a menu operation to an explicit row and column, with the header at row zero.
pub fn apply_at_cell(
    text: &str,
    spans: &[Span],
    table_start: usize,
    row: usize,
    column: usize,
    op: TableOp,
) -> Option<FormatEdit> {
    apply_at_target(
        text,
        spans,
        table_start,
        Some(Cell {
            row: row.checked_sub(1),
            column,
        }),
        op,
    )
}

fn apply_at_target(
    text: &str,
    spans: &[Span],
    table_start: usize,
    cell: Option<Cell>,
    op: TableOp,
) -> Option<FormatEdit> {
    let (lines, caret_line) = table_lines(text, spans, table_start)?;
    if lines.first()?.start != table_start {
        return None;
    }
    apply_to_table(text, &lines, caret_line, table_start, cell, op)
}

fn apply_to_table(
    text: &str,
    lines: &[Range<usize>],
    caret_line: usize,
    caret: usize,
    cell: Option<Cell>,
    op: TableOp,
) -> Option<FormatEdit> {
    let first = lines.first()?.start;
    let last = lines.last()?.end;
    let range = first..last;
    let mut table = read_table(text, lines)?;
    let columns = table.columns();
    let line = lines[caret_line.min(lines.len() - 1)].clone();
    let here = cell.unwrap_or_else(|| Cell {
        row: caret_line.checked_sub(2),
        column: column_at(&text[line.clone()], caret.saturating_sub(line.start)).min(columns - 1),
    });
    let Cell { row, column } = here;
    if column >= columns || row.is_some_and(|row| row >= table.body.len()) {
        return None;
    }

    let target = match op {
        TableOp::InsertRowAbove => {
            let at = row?; // not above the header, nor above the delimiter row
            table.body.insert(at, vec![String::new(); columns]);
            Cell {
                row: Some(at),
                column,
            }
        }
        TableOp::AppendRow => {
            table.body.push(vec![String::new(); columns]);
            Cell {
                row: Some(table.body.len() - 1),
                column: 0,
            }
        }
        TableOp::InsertRowBelow => {
            let at = row.map_or(0, |r| r + 1);
            table.body.insert(at, vec![String::new(); columns]);
            Cell {
                row: Some(at),
                column,
            }
        }
        TableOp::DeleteRow => {
            let at = row?;
            table.body.remove(at);
            match (
                at.min(table.body.len().saturating_sub(1)),
                table.body.is_empty(),
            ) {
                (_, true) => Cell { row: None, column },
                (i, false) => Cell {
                    row: Some(i),
                    column,
                },
            }
        }
        TableOp::InsertColumnLeft | TableOp::InsertColumnRight => {
            table.pad_columns(columns);
            let at = if op == TableOp::InsertColumnLeft {
                column
            } else {
                column + 1
            };
            table.header.insert(at, String::new());
            table.aligns.insert(at, ColumnAlign::None);
            for body in &mut table.body {
                body.insert(at, String::new());
            }
            Cell { row, column: at }
        }
        TableOp::DeleteColumn => {
            if columns < 2 {
                return None;
            }
            table.pad_columns(columns);
            table.header.remove(column);
            table.aligns.remove(column);
            for body in &mut table.body {
                body.remove(column);
            }
            Cell {
                row,
                column: column.min(columns - 2),
            }
        }
        TableOp::Align(align) => {
            table.aligns.resize(columns, ColumnAlign::None);
            table.aligns[column] = align;
            here
        }
        TableOp::MoveRow { from, to } => {
            let from = from.checked_sub(1)?;
            let to = to.checked_sub(1)?;
            let destination = move_destination(from, to, table.body.len())?;
            move_entry(&mut table.body, from, destination);
            Cell {
                row: Some(destination),
                column,
            }
        }
        TableOp::MoveColumn { from, to } => {
            let destination = move_destination(from, to, columns)?;
            table.pad_columns(columns);
            move_entry(&mut table.header, from, destination);
            move_entry(&mut table.aligns, from, destination);
            for cells in &mut table.body {
                move_entry(cells, from, destination);
            }
            Cell {
                row,
                column: destination,
            }
        }
        TableOp::DeleteTable => {
            return Some(FormatEdit {
                selection: Selection::caret(range.start),
                range,
                replacement: String::new(),
            });
        }
    };
    let (replacement, caret_at) = table.write(target);
    Some(FormatEdit {
        selection: Selection::caret(range.start + caret_at),
        range,
        replacement,
    })
}

fn move_destination(from: usize, to: usize, len: usize) -> Option<usize> {
    (from < len && to <= len && from != to && from + 1 != to)
        .then(|| if from < to { to - 1 } else { to })
}

fn move_entry<T>(entries: &mut Vec<T>, from: usize, to: usize) {
    let entry = entries.remove(from);
    entries.insert(to, entry);
}

/// Outcome of an in-table keyboard command (`Enter` or `Backspace`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TableAction {
    /// Move the caret to this byte offset without editing the text.
    Move(usize),
    /// Apply a document edit (and place the caret at `edit.selection`).
    Edit(FormatEdit),
    /// Consume the key without moving or editing (e.g. Backspace at the start of the first cell).
    Stay,
}

/// Where the caret goes for "the cell below" (Enter): the start of the text of the cell in the
/// same column of the next row. `None` when the caret is not in a table or is in its last row.
pub fn cell_below(text: &str, spans: &[Span], caret: usize) -> Option<usize> {
    let (lines, caret_line) = table_lines(text, spans, caret)?;
    // from the header (and the delimiter row) the next row is the first body row
    let next = lines.get(if caret_line < 2 { 2 } else { caret_line + 1 })?;
    let here = &lines[caret_line];
    let column = column_at(&text[here.clone()], caret.saturating_sub(here.start));
    Some(next.start + cell_start(&text[next.clone()], column))
}

/// Enter in a table cell:
/// - Moves to the same column of the next row when there is a row below.
/// - In the last cell of the last row, exits the table onto a new line below.
/// - In any earlier column of the last row, inserts a new row below.
pub fn enter(text: &str, spans: &[Span], caret: usize) -> Option<TableAction> {
    let (lines, caret_line) = table_lines(text, spans, caret)?;
    let here = &lines[caret_line];
    let column = column_at(&text[here.clone()], caret.saturating_sub(here.start));
    if let Some(next) = lines.get(if caret_line < 2 { 2 } else { caret_line + 1 }) {
        return Some(TableAction::Move(
            next.start + cell_start(&text[next.clone()], column),
        ));
    }
    let table = read_table(text, &lines)?;
    let columns = table.columns();
    if column.min(columns - 1) + 1 == columns {
        let table_end = lines.last()?.end;
        return Some(exit_table_below(text, &text[lines[0].clone()], table_end));
    }
    apply_to_table(
        text,
        &lines,
        caret_line,
        caret,
        None,
        TableOp::InsertRowBelow,
    )
    .map(TableAction::Edit)
}

/// Backspace with an empty selection in a table cell:
/// - Inside non-empty cell text (past its first byte), returns `None` so normal backspace deletes
///   a character in place.
/// - On an empty body row (all cells empty), deletes the row in one step and moves the caret to
///   the end of the last cell of the previous row.
/// - At the start of a cell (or in an empty cell) on a non-empty row or header row, moves the
///   caret to the end of the previous cell without breaking table pipe syntax.
pub fn backspace(text: &str, spans: &[Span], caret: usize) -> Option<TableAction> {
    let (lines, caret_line) = table_lines(text, spans, caret)?;
    if caret_line == 1 {
        return None;
    }
    let here = &lines[caret_line];
    let row_cells = row_cells_for(spans, here)?;
    if row_cells.is_empty() {
        return None;
    }
    let col =
        column_at(&text[here.clone()], caret.saturating_sub(here.start)).min(row_cells.len() - 1);
    let cell = &row_cells[col];
    if !cell.is_empty() && caret > cell.start {
        return None;
    }
    if caret_line >= 2
        && split_cells(&text[here.clone()])
            .iter()
            .all(String::is_empty)
    {
        let prev_line = &lines[if caret_line == 2 { 0 } else { caret_line - 1 }];
        let target = last_cell_end(text, spans, prev_line);
        let start = here.start.saturating_sub(1);
        return Some(TableAction::Edit(FormatEdit {
            range: start..here.end,
            replacement: String::new(),
            selection: Selection::caret(target),
        }));
    }
    if col > 0 {
        return Some(TableAction::Move(row_cells[col - 1].end));
    }
    if caret_line >= 2 {
        let prev_line = &lines[if caret_line == 2 { 0 } else { caret_line - 1 }];
        return Some(TableAction::Move(last_cell_end(text, spans, prev_line)));
    }
    Some(TableAction::Stay)
}

fn exit_table_below(text: &str, header_line: &str, table_end: usize) -> TableAction {
    let (q_len, q_depth) = crate::markdown::quote_prefix(header_line);
    if q_depth > 0 {
        let prefix = &header_line[..q_len];
        let blank = prefix.trim_end();
        let replacement = format!("\n{blank}\n{prefix}");
        let caret = table_end + replacement.len();
        return TableAction::Edit(FormatEdit {
            range: table_end..table_end,
            replacement,
            selection: Selection::caret(caret),
        });
    }
    let rest = &text[table_end..];
    if rest.is_empty() {
        TableAction::Edit(FormatEdit {
            range: table_end..table_end,
            replacement: "\n\n".to_owned(),
            selection: Selection::caret(table_end + 2),
        })
    } else if rest == "\n" {
        TableAction::Edit(FormatEdit {
            range: (table_end + 1)..(table_end + 1),
            replacement: "\n".to_owned(),
            selection: Selection::caret(table_end + 2),
        })
    } else if rest == "\n\n" {
        TableAction::Move(table_end + 2)
    } else if rest.starts_with("\n\n") {
        TableAction::Edit(FormatEdit {
            range: (table_end + 2)..(table_end + 2),
            replacement: "\n".to_owned(),
            selection: Selection::caret(table_end + 2),
        })
    } else {
        TableAction::Edit(FormatEdit {
            range: table_end..table_end,
            replacement: "\n\n".to_owned(),
            selection: Selection::caret(table_end + 2),
        })
    }
}

fn row_cells_for<'a>(spans: &'a [Span], line: &Range<usize>) -> Option<&'a [Range<usize>]> {
    spans
        .iter()
        .find(|s| {
            matches!(s.kind, SpanKind::TableRow { .. })
                && s.range.start >= line.start
                && s.range.start <= line.end
        })
        .map(|s| s.cells.as_slice())
}

fn last_cell_end(text: &str, spans: &[Span], line: &Range<usize>) -> usize {
    if let Some(last) = row_cells_for(spans, line).and_then(|cells| cells.last()) {
        return last.end;
    }
    let cols = split_cells(&text[line.clone()]).len();
    line.start + cell_start(&text[line.clone()], cols.saturating_sub(1))
}

/// The offset in `line` where the text of cell `column` starts (after its pipe and the space
/// that follows it).
fn cell_start(line: &str, column: usize) -> usize {
    let (q_len, _) = crate::markdown::quote_prefix(line);
    let inner = &line[q_len..];
    let leading = usize::from(inner.trim_start().starts_with('|'));
    let wanted = column + leading;
    let mut at = inner.len() - inner.trim_start().len();
    if wanted > 0 {
        let mut pipes = 0;
        let mut backslashes = 0;
        at = inner.len();
        for (i, c) in inner.char_indices() {
            if c == '|' && backslashes % 2 == 0 {
                pipes += 1;
                if pipes == wanted {
                    at = i + 1;
                    break;
                }
            }
            backslashes = if c == '\\' { backslashes + 1 } else { 0 };
        }
    }
    // an empty cell starts right after its pipe; any other at its text
    let rest = &inner[at..];
    let cell = rest.split('|').next().unwrap_or("");
    if !cell.trim().is_empty() {
        at += cell.len() - cell.trim_start().len();
    }
    q_len + at
}

impl Table {
    fn pad_columns(&mut self, columns: usize) {
        self.header.resize(columns, String::new());
        self.aligns.resize(columns, ColumnAlign::None);
        for cells in &mut self.body {
            cells.resize(columns, String::new());
        }
    }

    fn columns(&self) -> usize {
        self.header
            .len()
            .max(self.aligns.len())
            .max(self.body.iter().map(Vec::len).max().unwrap_or(0))
            .max(1)
    }

    /// The table as text (no newline at the end) and the offset in it of the inside of `cell`.
    fn write(&self, cell: Cell) -> (String, usize) {
        let columns = self.columns();
        let mut out = String::new();
        let mut caret = 0;
        let mut line = |cells: &[String], at: Option<usize>, out: &mut String| {
            out.push_str(&self.indent);
            out.push('|');
            for c in 0..columns {
                out.push(' ');
                let empty = cells.get(c).is_none_or(String::is_empty);
                if at == Some(c) {
                    // an empty cell starts right after its pipe, the others at their text
                    caret = if empty { out.len() - 1 } else { out.len() };
                }
                out.push_str(cells.get(c).map_or("", String::as_str));
                out.push_str(" |");
            }
        };
        line(
            &self.header,
            (cell.row.is_none()).then_some(cell.column),
            &mut out,
        );
        out.push('\n');
        let delimiter: Vec<String> = (0..columns)
            .map(|c| {
                match self.aligns.get(c).copied().unwrap_or_default() {
                    ColumnAlign::None => "---",
                    ColumnAlign::Left => ":---",
                    ColumnAlign::Center => ":---:",
                    ColumnAlign::Right => "---:",
                }
                .to_owned()
            })
            .collect();
        line(&delimiter, None, &mut out);
        for (i, body) in self.body.iter().enumerate() {
            out.push('\n');
            line(body, (cell.row == Some(i)).then_some(cell.column), &mut out);
        }
        (out, caret)
    }
}

/// The table lines around `caret` (byte ranges of whole lines, header first) and the index of
/// the caret's line among them.
fn table_lines(text: &str, spans: &[Span], caret: usize) -> Option<(Vec<Range<usize>>, usize)> {
    let mut lines: Vec<Range<usize>> = spans
        .iter()
        .filter(|s| matches!(s.kind, SpanKind::TableRow { .. } | SpanKind::TableDelimiter))
        .map(|s| line_of(text, s.range.start))
        .collect();
    lines.sort_by_key(|l| l.start);
    lines.dedup();
    // the run of lines that follow each other (another table is separated by other text)
    let at = lines
        .iter()
        .position(|l| l.start <= caret && caret <= l.end)?;
    let (mut from, mut to) = (at, at);
    while from > 0 && lines[from - 1].end + 1 == lines[from].start {
        from -= 1;
    }
    while to + 1 < lines.len() && lines[to].end + 1 == lines[to + 1].start {
        to += 1;
    }
    let group = lines[from..=to].to_vec();
    if group.len() < 2 {
        return None;
    }
    let (_, depth) = crate::markdown::quote_prefix(&text[group[0].clone()]);
    if group
        .iter()
        .any(|l| crate::markdown::quote_prefix(&text[l.clone()]).1 != depth)
    {
        return None;
    }
    Some((group, at - from))
}

/// The whole line (without its newline) holding byte offset `at`.
fn line_of(text: &str, at: usize) -> Range<usize> {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    start..end.min(text.len())
}

fn read_table(text: &str, lines: &[Range<usize>]) -> Option<Table> {
    let raw = |i: usize| &text[lines[i].clone()];
    let header_line = raw(0);
    let (q_len, _) = crate::markdown::quote_prefix(header_line);
    let after_q = &header_line[q_len..];
    let ws_len = after_q.len() - after_q.trim_start().len();
    let indent = header_line[..q_len + ws_len].to_owned();
    let aligns = split_cells(raw(1))
        .iter()
        .map(|c| match (c.starts_with(':'), c.ends_with(':')) {
            (true, true) if c.len() > 1 => ColumnAlign::Center,
            (true, _) => ColumnAlign::Left,
            (false, true) => ColumnAlign::Right,
            _ => ColumnAlign::None,
        })
        .collect();
    Some(Table {
        indent,
        header: split_cells(header_line),
        aligns,
        body: (2..lines.len()).map(|i| split_cells(raw(i))).collect(),
    })
}

/// The cells of a table line: the text between unescaped pipes, trimmed. One pipe at the start
/// and one at the end only frame the row.
fn split_cells(line: &str) -> Vec<String> {
    let (q_len, _) = crate::markdown::quote_prefix(line);
    let t = line[q_len..].trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = match t.strip_suffix('|') {
        Some(inner) if !ends_escaped(inner) => inner,
        _ => t,
    };
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut backslashes = 0;
    for c in t.chars() {
        if c == '|' && backslashes % 2 == 0 {
            cells.push(cell.trim().to_owned());
            cell.clear();
            backslashes = 0;
            continue;
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
        cell.push(c);
    }
    cells.push(cell.trim().to_owned());
    cells
}

/// Whether `s` ends in a backslash that escapes what comes next (an odd number of them).
fn ends_escaped(s: &str) -> bool {
    s.chars().rev().take_while(|&c| c == '\\').count() % 2 == 1
}

/// The column of the cell holding byte `offset` of `line`: the unescaped pipes before it, not
/// counting the one that opens the row.
fn column_at(line: &str, offset: usize) -> usize {
    let (q_len, _) = crate::markdown::quote_prefix(line);
    let inner = &line[q_len..];
    let offset = offset.saturating_sub(q_len).min(inner.len());
    let before = &inner[..offset];
    let leading = usize::from(inner.trim_start().starts_with('|'));
    let mut pipes = 0usize;
    let mut backslashes = 0;
    for c in before.chars() {
        if c == '|' && backslashes % 2 == 0 {
            pipes += 1;
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
    }
    pipes.saturating_sub(leading)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::parse;

    const BAR: char = '‸';

    /// Applies `op` at the caret marker of `input` and shows the whole text with the caret
    /// marker again, or `None` when there is no edit.
    fn run(input: &str, op: TableOp) -> Option<String> {
        let at = input.find(BAR).expect("a caret marker");
        let text = input.replace(BAR, "");
        let spans = parse(&text);
        let edit = apply(&text, &spans, at, op)?;
        let mut out = text.clone();
        out.replace_range(edit.range.clone(), &edit.replacement);
        out.insert(edit.selection.head, BAR);
        Some(out)
    }

    /// The caret is in the cell with `2`.
    const T: &str = "| a | b |\n|---|:-:|\n| 1 | ‸2 |\n| 3 | 4 |";

    #[test]
    fn cells_split_at_unescaped_pipes_only() {
        assert_eq!(split_cells("| a | b |"), ["a", "b"]);
        assert_eq!(split_cells("a | b"), ["a", "b"]);
        assert_eq!(split_cells(r"| a \| b | c |"), [r"a \| b", "c"]);
        assert_eq!(split_cells("| a | |"), ["a", ""]);
        assert_eq!(split_cells("|  |  |"), ["", ""]);
        assert_eq!(split_cells(r"| a | b \|"), ["a", r"b \|"]);
        assert_eq!(column_at("| a | b |", 7), 1);
        assert_eq!(column_at("| a | b |", 2), 0);
        assert_eq!(column_at("a | b", 4), 1);
        assert_eq!(column_at(r"| a \| b | c |", 8), 0);
    }

    #[test]
    fn rows_are_inserted_above_and_below_with_the_caret_in_the_new_row() {
        assert_eq!(
            run(T, TableOp::InsertRowBelow).unwrap(),
            "| a | b |\n| --- | :---: |\n| 1 | 2 |\n|  |‸  |\n| 3 | 4 |"
        );
        assert_eq!(
            run(T, TableOp::InsertRowAbove).unwrap(),
            "| a | b |\n| --- | :---: |\n|  |‸  |\n| 1 | 2 |\n| 3 | 4 |"
        );
        // from the header: nothing above it, a new first row below it
        let header = "| a | ‸b |\n|---|---|\n| 1 | 2 |";
        assert_eq!(run(header, TableOp::InsertRowAbove), None);
        assert_eq!(
            run(header, TableOp::InsertRowBelow).unwrap(),
            "| a | b |\n| --- | --- |\n|  |‸  |\n| 1 | 2 |"
        );
        // from the delimiter row the same
        let delimiter = "| a | b |\n|-‸--|---|\n| 1 | 2 |";
        assert_eq!(run(delimiter, TableOp::InsertRowAbove), None);
        assert_eq!(run(delimiter, TableOp::DeleteRow), None);
        assert_eq!(
            run(delimiter, TableOp::InsertRowBelow).unwrap(),
            "| a | b |\n| --- | --- |\n|‸  |  |\n| 1 | 2 |"
        );
    }

    #[test]
    fn a_row_is_deleted_but_never_the_header() {
        assert_eq!(
            run(T, TableOp::DeleteRow).unwrap(),
            "| a | b |\n| --- | :---: |\n| 3 | ‸4 |"
        );
        // the last body row: the caret goes up to the row before it
        let last = "| a | b |\n|---|---|\n| 1 | 2 |\n| 3 | ‸4 |";
        assert_eq!(
            run(last, TableOp::DeleteRow).unwrap(),
            "| a | b |\n| --- | --- |\n| 1 | ‸2 |"
        );
        // the only body row: the caret goes to the header
        let only = "| a | b |\n|---|---|\n| 1 | ‸2 |";
        assert_eq!(
            run(only, TableOp::DeleteRow).unwrap(),
            "| a | ‸b |\n| --- | --- |"
        );
        assert_eq!(
            run("| a | ‸b |\n|---|---|\n| 1 | 2 |", TableOp::DeleteRow),
            None
        );
    }

    #[test]
    fn columns_are_inserted_left_and_right() {
        assert_eq!(
            run(T, TableOp::InsertColumnRight).unwrap(),
            "| a | b |  |\n| --- | :---: | --- |\n| 1 | 2 |‸  |\n| 3 | 4 |  |"
        );
        assert_eq!(
            run(T, TableOp::InsertColumnLeft).unwrap(),
            "| a |  | b |\n| --- | --- | :---: |\n| 1 |‸  | 2 |\n| 3 |  | 4 |"
        );
    }

    #[test]
    fn a_column_is_deleted_unless_it_is_the_last_one() {
        assert_eq!(
            run(T, TableOp::DeleteColumn).unwrap(),
            "| a |\n| --- |\n| ‸1 |\n| 3 |"
        );
        let first = "| ‸a | b |\n|---|---|\n| 1 | 2 |";
        assert_eq!(
            run(first, TableOp::DeleteColumn).unwrap(),
            "| ‸b |\n| --- |\n| 2 |"
        );
        assert_eq!(run("| ‸a |\n|---|\n| 1 |", TableOp::DeleteColumn), None);
    }

    #[test]
    fn alignment_is_set_in_the_delimiter_row_and_the_caret_stays() {
        assert_eq!(
            run(T, TableOp::Align(ColumnAlign::Right)).unwrap(),
            "| a | b |\n| --- | ---: |\n| 1 | ‸2 |\n| 3 | 4 |"
        );
        assert_eq!(
            run(T, TableOp::Align(ColumnAlign::Left)).unwrap(),
            "| a | b |\n| --- | :--- |\n| 1 | ‸2 |\n| 3 | 4 |"
        );
        assert_eq!(
            run(T, TableOp::Align(ColumnAlign::None)).unwrap(),
            "| a | b |\n| --- | --- |\n| 1 | ‸2 |\n| 3 | 4 |"
        );
        // the other columns keep theirs
        let mixed = "| a | b | c |\n|:--|:-:|--:|\n| 1 | ‸2 | 3 |";
        assert_eq!(
            run(mixed, TableOp::Align(ColumnAlign::None)).unwrap(),
            "| a | b | c |\n| :--- | --- | ---: |\n| 1 | ‸2 | 3 |"
        );
    }

    #[test]
    fn the_whole_table_can_go() {
        assert_eq!(
            run(
                "intro\n\n| a |\n|---|\n| ‸1 |\n\nafter",
                TableOp::DeleteTable
            )
            .unwrap(),
            "intro\n\n‸\n\nafter"
        );
    }

    #[test]
    fn only_the_table_the_caret_is_in_changes() {
        let two = "| a |\n|---|\n| 1 |\n\n| x |\n|---|\n| ‸2 |";
        assert_eq!(
            run(two, TableOp::InsertRowBelow).unwrap(),
            "| a |\n|---|\n| 1 |\n\n| x |\n| --- |\n| 2 |\n|‸  |"
        );
        assert_eq!(run("no ‸table here", TableOp::InsertRowBelow), None);
        assert_eq!(run("text\n‸\n| a |\n|---|", TableOp::DeleteTable), None);
    }

    #[test]
    fn indentation_cell_text_and_extra_cells_are_kept() {
        assert_eq!(
            run(
                "  | a | b |\n  |---|---|\n  | ‸1 | 2 |",
                TableOp::InsertRowBelow
            )
            .unwrap(),
            "  | a | b |\n  | --- | --- |\n  | 1 | 2 |\n  |‸  |  |"
        );
        // an escaped pipe and inline Markdown stay as written
        assert_eq!(
            run(
                r"| a \| b | **c** |
|---|---|
| ‸`x` | y |",
                TableOp::Align(ColumnAlign::Left)
            )
            .unwrap(),
            r"| a \| b | **c** |
| :--- | --- |
| ‸`x` | y |"
        );
        // a row with more cells than the header: the table grows a column, nothing is dropped
        assert_eq!(
            run(
                "| a |\n|---|\n| ‸1 | 2 |",
                TableOp::Align(ColumnAlign::None)
            )
            .unwrap(),
            "| a |  |\n| --- | --- |\n| ‸1 | 2 |"
        );
    }

    #[test]
    fn a_row_can_be_appended_and_the_cell_below_found() {
        assert_eq!(
            run(T, TableOp::AppendRow).unwrap(),
            "| a | b |\n| --- | :---: |\n| 1 | 2 |\n| 3 | 4 |\n|‸  |  |"
        );
        let below = |input: &str| {
            let at = input.find(BAR).unwrap();
            let text = input.replace(BAR, "");
            cell_below(&text, &parse(&text), at).map(|i| {
                let mut shown = text.clone();
                shown.insert(i, BAR);
                shown
            })
        };
        assert_eq!(
            below("| a | b |\n|---|---|\n| 1 | ‸2 |\n| 3 | 4 |").unwrap(),
            "| a | b |\n|---|---|\n| 1 | 2 |\n| 3 | ‸4 |"
        );
        // from the header, and from the delimiter row, to the first body row
        assert_eq!(
            below("| a | ‸b |\n|---|---|\n| 1 | 2 |").unwrap(),
            "| a | b |\n|---|---|\n| 1 | ‸2 |"
        );
        assert_eq!(
            below("| a | b |\n|-‸--|---|\n| 1 | 2 |").unwrap(),
            "| a | b |\n|---|---|\n| ‸1 | 2 |"
        );
        // an empty cell, a row without outer pipes, and the last row
        assert_eq!(
            below("| a | ‸b |\n|---|---|\n|  |  |").unwrap(),
            "| a | b |\n|---|---|\n|  |‸  |"
        );
        assert_eq!(
            below("a | ‸b\n---|---\n1 | 2").unwrap(),
            "a | b\n---|---\n1 | ‸2"
        );
        assert_eq!(below("| a |\n|---|\n| ‸1 |"), None);
        assert_eq!(below("no ‸table"), None);
    }

    #[test]
    fn moves_rows_and_keeps_the_header_fixed() {
        assert_eq!(
            run(T, TableOp::MoveRow { from: 1, to: 3 }).unwrap(),
            "| a | b |\n| --- | :---: |\n| 3 | 4 |\n| 1 | ‸2 |"
        );
        assert_eq!(
            run(T, TableOp::MoveRow { from: 2, to: 1 }).unwrap(),
            "| a | b |\n| --- | :---: |\n| 3 | ‸4 |\n| 1 | 2 |"
        );
        for (from, to) in [(0, 2), (2, 0), (1, 2), (2, 2), (3, 1), (1, 4)] {
            assert_eq!(run(T, TableOp::MoveRow { from, to }), None);
        }
    }

    #[test]
    fn moves_columns_and_their_alignment_in_the_addressed_table() {
        let text = "| x |\n|---|\n\n| a | b |\n|:--|--:|\n| 1 |";
        let spans = parse(text);
        let start = text.find("| a").unwrap();
        let op = TableOp::MoveColumn { from: 0, to: 2 };
        let edit = apply_at(text, &spans, start, op).unwrap();
        assert_eq!(edit.range, start..text.len());
        assert_eq!(edit.replacement, "| b | a |\n| ---: | :--- |\n|  | 1 |");
        assert!(apply_at(text, &spans, start + 1, op).is_none());
        for (from, to) in [(0, 1), (1, 1), (2, 0), (0, 3)] {
            assert!(apply_at(text, &spans, start, TableOp::MoveColumn { from, to }).is_none());
        }
    }

    #[test]
    fn table_inside_callout_preserves_quote_prefix() {
        assert_eq!(
            run(
                "> [!tip] T\n> | a | b |\n> |---|---|\n> | ‸1 | 2 |",
                TableOp::InsertRowBelow
            )
            .as_deref(),
            Some("> [!tip] T\n> | a | b |\n> | --- | --- |\n> | 1 | 2 |\n> |‸  |  |")
        );
    }

    #[test]
    fn enter_in_last_cell_exits_table_onto_new_paragraph() {
        let run_enter = |input: &str| {
            let at = input.find(BAR).unwrap();
            let text = input.replace(BAR, "");
            let spans = parse(&text);
            let mut out = text.clone();
            let pos = match enter(&text, &spans, at)? {
                TableAction::Move(p) => p,
                TableAction::Edit(edit) => {
                    out.replace_range(edit.range, &edit.replacement);
                    edit.selection.head
                }
                TableAction::Stay => at,
            };
            out.insert(pos, BAR);
            Some(out)
        };
        // Last cell at EOF exits with a blank line so typing does not merge into the table.
        assert_eq!(
            run_enter("| a | b |\n|---|---|\n| 1 | 2‸ |").as_deref(),
            Some("| a | b |\n|---|---|\n| 1 | 2 |\n\n‸")
        );
        // Existing blank line + following text inserts a fresh line after the blank line.
        assert_eq!(
            run_enter("| a | b |\n|---|---|\n| 1 | 2‸ |\n\nnext").as_deref(),
            Some("| a | b |\n|---|---|\n| 1 | 2 |\n\n‸\nnext")
        );
        // Existing trailing blank line + empty line just moves there without adding extra lines.
        assert_eq!(
            run_enter("| a | b |\n|---|---|\n| 1 | 2‸ |\n\n").as_deref(),
            Some("| a | b |\n|---|---|\n| 1 | 2 |\n\n‸")
        );
        // Earlier column of the last row still inserts a new row below.
        assert_eq!(
            run_enter("| a | b |\n|---|---|\n| 1‸ | 2 |").as_deref(),
            Some("| a | b |\n| --- | --- |\n| 1 | 2 |\n|‸  |  |")
        );
        // Table inside a callout exits into a quoted paragraph line.
        assert_eq!(
            run_enter("> [!note] T\n> | a | b |\n> |---|---|\n> | 1 | 2‸ |").as_deref(),
            Some("> [!note] T\n> | a | b |\n> |---|---|\n> | 1 | 2 |\n>\n> ‸")
        );
        // Typing after exiting is not parsed as a table row.
        let exited = run_enter("| a | b |\n|---|---|\n| 1 | 2‸ |")
            .unwrap()
            .replace(BAR, "hello");
        assert!(
            !parse(&exited)
                .iter()
                .any(|s| matches!(s.kind, SpanKind::TableRow { .. }) && s.range.end == exited.len())
        );
    }

    #[test]
    fn backspace_deletes_empty_body_row_in_one_step_and_steps_between_cells() {
        let run_bs = |input: &str| {
            let at = input.find(BAR).unwrap();
            let text = input.replace(BAR, "");
            let spans = parse(&text);
            let action = backspace(&text, &spans, at)?;
            let mut out = text.clone();
            let pos = match action {
                TableAction::Move(p) => p,
                TableAction::Edit(edit) => {
                    out.replace_range(edit.range, &edit.replacement);
                    edit.selection.head
                }
                TableAction::Stay => at,
            };
            out.insert(pos, BAR);
            Some(out)
        };
        // Empty body row (from cell 0 or cell 1): deleted in one step, caret at end of previous cell.
        assert_eq!(
            run_bs("| a | b |\n|---|---|\n| 1 | 2 |\n| ‸ |  |").as_deref(),
            Some("| a | b |\n|---|---|\n| 1 | 2‸ |")
        );
        assert_eq!(
            run_bs("| a | b |\n|---|---|\n| 1 | 2 |\n|  | ‸ |").as_deref(),
            Some("| a | b |\n|---|---|\n| 1 | 2‸ |")
        );
        // First body row empty: deletes it and returns to last header cell.
        assert_eq!(
            run_bs("| a | b |\n|---|---|\n| ‸ |  |").as_deref(),
            Some("| a | b‸ |\n|---|---|")
        );
        // Empty cell on a non-empty row: moves to end of previous cell without deleting the row.
        assert_eq!(
            run_bs("| a | b |\n|---|---|\n| 1 | ‸ |").as_deref(),
            Some("| a | b |\n|---|---|\n| 1‸ |  |")
        );
        // Start of a non-empty cell: moves to end of previous cell without breaking pipes.
        assert_eq!(
            run_bs("| a | b |\n|---|---|\n| 1 | ‸2 |").as_deref(),
            Some("| a | b |\n|---|---|\n| 1‸ | 2 |")
        );
        // Inside cell text (past start): returns None so normal backspace deletes the character.
        assert_eq!(run_bs("| a | b |\n|---|---|\n| 1 | 2‸ |"), None);
        // Start of first header cell: stays put without deleting the leading pipe.
        assert_eq!(
            run_bs("| ‸a | b |\n|---|---|\n| 1 | 2 |").as_deref(),
            Some("| ‸a | b |\n|---|---|\n| 1 | 2 |")
        );
    }
}
