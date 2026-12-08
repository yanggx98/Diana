mod math;
mod mermaid;
mod plantuml;

use std::{collections::HashMap, sync::Arc};

use diana_core::{
    block_edit::{Block, BlockKind, block_at},
    markdown::{Span, SpanKind},
};
use gpui::{RenderImage, SvgRenderer, SvgSize};

pub(crate) const MAX_SOURCE: usize = 8192;
const MAX_PREVIEWS: usize = 16;

pub(crate) type Preview = Result<Arc<RenderImage>, &'static str>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DiagramKind {
    Mermaid,
    PlantUml,
    Math,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DiagramRef<'a> {
    pub kind: DiagramKind,
    pub source: &'a str,
}

#[derive(Default)]
pub(crate) struct Diagrams {
    pub dark: bool,
    pub revision: u64,
    pub rendering: bool,
    previews: HashMap<DiagramKind, HashMap<String, Preview>>,
}

impl Diagrams {
    pub fn get(&self, diagram: DiagramRef<'_>) -> Option<&Preview> {
        self.previews.get(&diagram.kind)?.get(diagram.source)
    }

    pub fn next<'a>(
        &mut self,
        dark: bool,
        diagrams: impl Iterator<Item = DiagramRef<'a>>,
    ) -> Option<(DiagramKind, String)> {
        if self.dark != dark {
            self.dark = dark;
            self.previews.clear();
            self.revision += 1;
        }
        let active: Vec<_> = diagrams
            .filter(|d| d.source.len() <= MAX_SOURCE)
            .take(MAX_PREVIEWS)
            .collect();
        let previous_len: usize = self.previews.values().map(HashMap::len).sum();
        for (kind, entries) in &mut self.previews {
            entries.retain(|source, _| {
                active
                    .iter()
                    .any(|item| item.kind == *kind && item.source == source.as_str())
            });
        }
        let current_len: usize = self.previews.values().map(HashMap::len).sum();
        self.revision += u64::from(previous_len != current_len);
        if self.rendering {
            return None;
        }
        let item = active.into_iter().find(|item| self.get(*item).is_none())?;
        self.rendering = true;
        Some((item.kind, item.source.to_owned()))
    }

    pub fn finish(&mut self, dark: bool, kind: DiagramKind, source: String, preview: Preview) {
        self.rendering = false;
        if self.dark == dark {
            self.previews
                .entry(kind)
                .or_default()
                .insert(source, preview);
            self.revision += 1;
        }
    }
}

pub(crate) fn extract<'a>(text: &'a str, span: &Span, blocks: &[Block]) -> Option<DiagramRef<'a>> {
    if span.kind != SpanKind::CodeBlock || span.markers.len() < 2 {
        return None;
    }
    let open = span.markers.first()?;
    let close = span.markers.last()?;
    if close.range.end != span.range.end {
        return None;
    }
    let block = &blocks[block_at(blocks, span.range.start)?];
    if !matches!(block.kind, BlockKind::CodeBlock | BlockKind::List) {
        return None;
    }
    let opening = text.get(open.range.clone())?.trim_start();
    let fence = opening.chars().next()?;
    if !matches!(fence, '`' | '~') {
        return None;
    }
    let language = opening
        .trim_start_matches(fence)
        .split_whitespace()
        .next()?;
    let kind = if language.eq_ignore_ascii_case("mermaid") {
        DiagramKind::Mermaid
    } else if language.eq_ignore_ascii_case("plantuml")
        || language.eq_ignore_ascii_case("puml")
        || language.eq_ignore_ascii_case("uml")
    {
        DiagramKind::PlantUml
    } else if language.eq_ignore_ascii_case("math")
        || language.eq_ignore_ascii_case("latex")
        || language.eq_ignore_ascii_case("tex")
        || language.eq_ignore_ascii_case("katex")
    {
        DiagramKind::Math
    } else {
        return None;
    };
    let closing = text.get(close.range.clone())?.trim();
    if closing.len() < opening.bytes().take_while(|&b| b == fence as u8).count()
        || !closing.chars().all(|c| c == fence)
    {
        return None;
    }
    let source = text.get(open.range.end.checked_add(1)?..close.range.start)?;
    Some(DiagramRef { kind, source })
}

pub(crate) fn failure(diagram: DiagramRef<'_>) -> Option<&'static str> {
    match diagram.kind {
        DiagramKind::Mermaid => mermaid::failure(diagram.source),
        DiagramKind::PlantUml => plantuml::failure(diagram.source),
        DiagramKind::Math => math::failure(diagram.source),
    }
}

pub(crate) fn render(kind: DiagramKind, source: &str, dark: bool, svg: &SvgRenderer) -> Preview {
    match kind {
        DiagramKind::Mermaid => mermaid::render(source, dark, svg),
        DiagramKind::PlantUml => plantuml::render(source, dark, svg),
        DiagramKind::Math => math::render(source, dark, svg),
    }
}

pub(super) fn rasterize_svg(
    data: &str,
    svg: &SvgRenderer,
    invalid_dimensions: &'static str,
    invalid_preview: &'static str,
) -> Preview {
    let (width, height) = raster_size(data).ok_or(invalid_dimensions)?;
    let parsed = svg
        .parse_svg(data.as_bytes())
        .map_err(|_| invalid_preview)?;
    svg.render_parsed(
        &parsed,
        SvgSize::ExactSize(gpui::size(width.into(), height.into())),
    )
    .map_err(|_| invalid_preview)
}

/// Read the view box (or explicit width/height) emitted by the renderer before allocating a pixel
/// buffer, rejecting embedded external/local image elements.
pub(super) fn raster_size(svg: &str) -> Option<(i32, i32)> {
    let document = roxmltree::Document::parse(svg).ok()?;
    if document
        .descendants()
        .any(|node| matches!(node.tag_name().name(), "image" | "feImage"))
    {
        return None;
    }
    let root = document.root_element();
    let (width, height) = view_box_size(&root).or_else(|| attr_size(&root))?;
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let scale = (1536.0 / width.max(height)).min(1.5);
    Some((
        (width * scale).ceil() as i32,
        (height * scale).ceil() as i32,
    ))
}

fn view_box_size(root: &roxmltree::Node<'_, '_>) -> Option<(f32, f32)> {
    let view_box = root.attribute("viewBox")?;
    let mut values = view_box.split_ascii_whitespace().skip(2);
    let width: f32 = values.next()?.parse().ok()?;
    let height: f32 = values.next()?.parse().ok()?;
    Some((width, height))
}

fn attr_size(root: &roxmltree::Node<'_, '_>) -> Option<(f32, f32)> {
    let parse = |name: &str| {
        root.attribute(name)?
            .trim()
            .trim_end_matches("px")
            .parse::<f32>()
            .ok()
    };
    Some((parse("width")?, parse("height")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raster_size_rejects_svg_image_resources() {
        for tag in ["image", "feImage"] {
            assert!(
                raster_size(&format!(
                    r#"<svg viewBox="0 0 10 10"><{tag} href="attachment.png"/></svg>"#
                ))
                .is_none()
            );
        }
    }

    #[test]
    fn extracts_only_closed_top_level_diagram_fences() {
        for (text, expected) in [
            (
                "```mermaid\nflowchart LR\nA --> B\n```",
                Some(DiagramRef {
                    kind: DiagramKind::Mermaid,
                    source: "flowchart LR\nA --> B\n",
                }),
            ),
            (
                "~~~mermaid\nflowchart LR\n~~~",
                Some(DiagramRef {
                    kind: DiagramKind::Mermaid,
                    source: "flowchart LR\n",
                }),
            ),
            (
                "```plantuml\nAlice -> Bob: Hi\n```",
                Some(DiagramRef {
                    kind: DiagramKind::PlantUml,
                    source: "Alice -> Bob: Hi\n",
                }),
            ),
            (
                "```puml\n@startuml\nAlice -> Bob\n@enduml\n```",
                Some(DiagramRef {
                    kind: DiagramKind::PlantUml,
                    source: "@startuml\nAlice -> Bob\n@enduml\n",
                }),
            ),
            (
                "~~~UML\nAlice -> Bob\n~~~",
                Some(DiagramRef {
                    kind: DiagramKind::PlantUml,
                    source: "Alice -> Bob\n",
                }),
            ),
            ("```mermaid\nflowchart LR\n~~~", None),
            ("```plantuml\nAlice -> Bob\n~~~", None),
            ("> ```mermaid\n> flowchart LR\n> ```", None),
            ("> ```plantuml\n> Alice -> Bob\n> ```", None),
            (
                "- list\n\n  ```mermaid\n  flowchart LR\n  ```",
                Some(DiagramRef {
                    kind: DiagramKind::Mermaid,
                    source: "  flowchart LR\n",
                }),
            ),
            (
                "- list\n\n  ```plantuml\n  Alice -> Bob\n  ```",
                Some(DiagramRef {
                    kind: DiagramKind::PlantUml,
                    source: "  Alice -> Bob\n",
                }),
            ),
        ] {
            let spans = diana_core::markdown::parse(text);
            let blocks = diana_core::block_edit::blocks(text, &spans);
            assert_eq!(
                spans.iter().find_map(|span| extract(text, span, &blocks)),
                expected,
                "{text}"
            );
        }
    }
}
