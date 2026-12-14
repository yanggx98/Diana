use super::*;

impl EditorLayout {
    /// One box per run of code lines, inset by the block's outer margin.
    pub(super) fn find_code_boxes(&self, metrics: &BlockMetrics) -> Vec<CodeBox> {
        let mut boxes: Vec<CodeBox> = Vec::new();
        let mut open = false;
        for (i, line) in self.lines.iter().enumerate() {
            if line.code == CodeLine::None || line.callout_folded {
                open = false;
                continue;
            }
            let callout_start = line
                .display
                .as_ref()
                .and_then(|d| d.block.callout.as_ref())
                .map(|c| c.start);
            let is_callout_last = callout_start.is_some_and(|cs| {
                self.lines.get(i + 1).is_none_or(|next| {
                    next.callout_folded
                        || next
                            .display
                            .as_ref()
                            .and_then(|d| d.block.callout.as_ref())
                            .is_none_or(|nc| nc.start != cs)
                })
            });
            let preview_extra = line
                .diagram_preview
                .as_ref()
                .map_or(Pixels::ZERO, |s| s.height + metrics.image_padding * 2.0);
            let trailing_margin = if is_callout_last {
                metrics.callout_margin + metrics.callout_padding_y
            } else {
                metrics.code_margin
            };
            let bottom = line.y + line.height - trailing_margin - preview_extra;
            // a block that starts right under another one is a box of its own
            let starts = line.display.as_ref().is_some_and(|d| d.block.code_start);
            match boxes.last_mut().filter(|_| open && !starts) {
                Some(b) => {
                    b.bottom = bottom;
                    b.last = i;
                }
                None => {
                    open = true;
                    boxes.push(CodeBox {
                        left: (line.x - metrics.code_padding_x).max(Pixels::ZERO),
                        right_inset: if callout_start.is_some() {
                            metrics.callout_padding_x
                        } else {
                            Pixels::ZERO
                        },
                        top: line.y + line.outer_top,
                        bottom,
                        first: i,
                        last: i,
                        label: line
                            .display
                            .as_ref()
                            .and_then(|d| d.block.code_label.clone()),
                        callout_start,
                    });
                }
            }
        }
        boxes
    }

    /// One box per Mermaid / PlantUML / Math block (regardless of `Source` / `Both` / `Rendered`).
    pub(super) fn find_diagram_boxes(&self) -> Vec<DiagramBox> {
        let mut boxes: Vec<DiagramBox> = Vec::new();
        for (i, line) in self.lines.iter().enumerate() {
            let Some((start, mode)) = line.diagram_block else {
                continue;
            };
            let top = line.y;
            let bottom = line.y + line.height;
            match boxes.last_mut().filter(|b| b.start == start) {
                Some(b) => {
                    b.bottom = bottom;
                    b.last = i;
                }
                None => boxes.push(DiagramBox {
                    start,
                    first: i,
                    last: i,
                    top,
                    bottom,
                    mode,
                    controls_top: top
                        + if line.code != CodeLine::None {
                            line.outer_top
                        } else {
                            Pixels::ZERO
                        },
                    has_code: line.code != CodeLine::None,
                }),
            }
        }
        boxes
    }

    /// The diagram/math block containing `at` (editor coordinates), if any.
    pub fn diagram_box_at(&self, at: Point<Pixels>) -> Option<&DiagramBox> {
        if at.x < Pixels::ZERO {
            return None;
        }
        self.diagram_boxes
            .iter()
            .find(|b| b.top <= at.y && at.y <= b.bottom)
    }

    pub(super) fn find_card_boxes(&self) -> Vec<CardBox> {
        self.lines
            .iter()
            .enumerate()
            .filter_map(|(i, line)| {
                let slot = line.card.as_ref()?;
                let inset = if line.x > Pixels::ZERO {
                    Pixels::ZERO
                } else {
                    px(crate::editor::image::INSET)
                };
                let origin = point(line.x + inset, line.y + line.pad_top);
                Some(CardBox {
                    start: slot.start,
                    line: i,
                    rect: Bounds::new(origin, size(slot.width, slot.height)),
                })
            })
            .collect()
    }

    /// The rendered link card containing `at` (editor coordinates), if any.
    pub fn card_box_at(&self, at: Point<Pixels>) -> Option<&CardBox> {
        self.card_boxes.iter().find(|b| b.rect.contains(&at))
    }

    /// The rendered link card slot whose block starts at `offset`, if any.
    pub fn card_at_start(&self, offset: usize) -> Option<&CardBox> {
        self.card_boxes.iter().find(|b| b.start == offset)
    }
    /// The line holding source offset `index` when that line is a picture (or a rendered
    /// diagram/math block shown as an image rather than source), else `None`.
    pub fn picture_line_index(&self, index: usize) -> Option<usize> {
        let i = self.line_for_index(index)?;
        if self.lines[i]
            .display
            .as_ref()
            .is_some_and(|d| d.block.image.is_some())
        {
            return Some(i);
        }
        let (start, DiagramView::Rendered) = self.lines[i].diagram_block? else {
            return None;
        };
        let dbox = self.diagram_boxes.iter().find(|b| b.start == start)?;
        self.lines[dbox.first].image.as_ref()?;
        Some(dbox.first)
    }

    /// Source byte range of the rendered diagram/math block containing `index`, when in
    /// `DiagramView::Rendered` mode with a drawn image.
    pub fn rendered_diagram_range(&self, index: usize) -> Option<Range<usize>> {
        let i = self.line_for_index(index)?;
        let (start, DiagramView::Rendered) = self.lines[i].diagram_block? else {
            return None;
        };
        let dbox = self.diagram_boxes.iter().find(|b| b.start == start)?;
        self.lines[dbox.first].image.as_ref()?;
        let first = &self.lines[dbox.first];
        let last = &self.lines[dbox.last];
        Some(first.start..(last.start + last.len))
    }

    /// The line whose picture is under `at` (editor coordinates), if it is drawn there.
    pub fn image_at(&self, at: Point<Pixels>) -> Option<usize> {
        self.lines.iter().position(|line| {
            !line.callout_folded
                && line.image.as_ref().is_some_and(|slot| {
                    let (left, top) = (
                        line.x + px(crate::editor::image::INSET),
                        line.y + line.pad_top,
                    );
                    at.x >= left
                        && at.x <= left + slot.width
                        && at.y >= top
                        && at.y <= top + slot.height
                })
        })
    }

    /// One card per callout block, inset by its outer margin.
    pub(super) fn find_callout_boxes(&self, metrics: &BlockMetrics) -> Vec<CalloutBox> {
        let mut boxes = Vec::new();
        let n = self.lines.len();
        let mut i = 0;
        while i < n {
            let Some(c) = self.lines[i]
                .display
                .as_ref()
                .and_then(|d| d.block.callout.as_ref())
            else {
                i += 1;
                continue;
            };
            let first = i;
            let start = c.start;
            while i + 1 < n
                && self.lines[i + 1]
                    .display
                    .as_ref()
                    .and_then(|d| d.block.callout.as_ref())
                    .is_some_and(|next| next.start == start)
            {
                i += 1;
            }
            let last = i;
            let header_line = &self.lines[first];
            let folded = last > first && self.lines[first + 1].callout_folded;
            let bottom_line = if folded {
                header_line
            } else {
                &self.lines[last]
            };
            boxes.push(CalloutBox {
                start,
                top: header_line.y + header_line.outer_top,
                bottom: bottom_line.y + bottom_line.height - metrics.callout_margin,
                header_top: header_line.y + header_line.pad_top,
                header_bottom: header_line.y + header_line.height - header_line.pad_bottom,
                first,
                last,
                color: c.color,
                icon: c.icon.clone(),
                title: c.title.clone(),
                fold: c.fold,
                folded,
            });
            i += 1;
        }
        boxes
    }

    /// The callout box under `at` (content space) in an editor `width` wide.
    pub fn callout_box_at(&self, at: Point<Pixels>, width: Pixels) -> Option<&CalloutBox> {
        if at.x < Pixels::ZERO || at.x > width {
            return None;
        }
        self.callout_boxes
            .iter()
            .find(|b| b.top <= at.y && at.y <= b.bottom)
    }

    /// The code box under `at` (content space) in an editor `width` wide.
    pub fn code_box_at(&self, at: Point<Pixels>, width: Pixels) -> Option<&CodeBox> {
        if at.x < Pixels::ZERO || at.x > width {
            return None;
        }
        self.code_boxes.iter().find(|b| {
            b.left <= at.x && at.x <= width - b.right_inset && b.top <= at.y && at.y <= b.bottom
        })
    }

    pub fn copy_button_bounds(&self, code: &CodeBox, width: Pixels) -> Bounds<Pixels> {
        let mut button = code.copy_button(width);
        if let Some((start, _)) = self.lines[code.first].diagram_block
            && let Some(diagram) = self
                .diagram_boxes
                .iter()
                .find(|diagram| diagram.start == start)
        {
            let switcher = diagram.switcher_bounds(width);
            button.origin.x = switcher.left() - button.size.width - px(BLOCK_CONTROL_GAP);
            button.origin.y = switcher.top();
        }
        button
    }

    /// The code of a block as it would be copied: its code lines (not the fences) one per line.
    /// For code blocks nested inside a callout or quote, the enclosing quote prefix is stripped.
    /// `None` for a block without any (an empty one).
    pub fn code_text(&self, text: &str, code_box: &CodeBox) -> Option<String> {
        let open_line = &self.lines[code_box.first];
        let open_src = &text[open_line.start..open_line.start + open_line.len];
        let quote_depth = open_src
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'>'))
            .filter(|&b| b == b'>')
            .count();
        let lines: Vec<&str> = self.lines[code_box.first..=code_box.last]
            .iter()
            .filter(|l| {
                l.display
                    .as_ref()
                    .is_some_and(|d| d.block.code == CodeLine::Content)
            })
            .map(|l| {
                let raw = &text[l.start..l.start + l.len];
                if quote_depth == 0 {
                    return raw;
                }
                let bytes = raw.as_bytes();
                let (mut i, mut d) = (0, 0);
                while d < quote_depth {
                    let mut j = i;
                    while j < i + 3 && bytes.get(j) == Some(&b' ') {
                        j += 1;
                    }
                    if bytes.get(j) != Some(&b'>') {
                        break;
                    }
                    j += 1;
                    d += 1;
                    if bytes.get(j) == Some(&b' ') {
                        j += 1;
                    }
                    i = j;
                }
                &raw[i..]
            })
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}
