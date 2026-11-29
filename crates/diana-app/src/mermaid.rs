use std::{collections::HashMap, ops::Range, sync::Arc, time::Duration};

use diana_core::{
    block_edit::{Block, BlockKind, block_at},
    markdown::{Span, SpanKind},
};
use gpui::{RenderImage, SvgRenderer, SvgSize};
use merman::{
    MermaidEngine, OperationControl, RenderOutput, RenderRequest, Renderer,
    SourcePresentationConfig, SvgRequest, svg::SvgPipeline,
};

const MAX_SOURCE: usize = 8192;
const MAX_PREVIEWS: usize = 16;

pub(crate) type Preview = Result<Arc<RenderImage>, &'static str>;

#[derive(Default)]
pub(crate) struct Diagrams {
    pub dark: bool,
    pub revision: u64,
    pub rendering: bool,
    previews: HashMap<String, Preview>,
}

impl Diagrams {
    pub fn get(&self, source: &str) -> Option<&Preview> {
        self.previews.get(source)
    }

    pub fn next<'a>(
        &mut self,
        dark: bool,
        sources: impl Iterator<Item = &'a str>,
    ) -> Option<String> {
        if self.dark != dark {
            self.dark = dark;
            self.previews.clear();
            self.revision += 1;
        }
        let sources: Vec<_> = sources
            .filter(|s| s.len() <= MAX_SOURCE)
            .take(MAX_PREVIEWS)
            .collect();
        let previous_len = self.previews.len();
        self.previews
            .retain(|source, _| sources.contains(&source.as_str()));
        self.revision += u64::from(previous_len != self.previews.len());
        if self.rendering {
            return None;
        }
        let source = sources
            .into_iter()
            .find(|source| !self.previews.contains_key(*source))?;
        self.rendering = true;
        Some(source.to_owned())
    }

    pub fn finish(&mut self, dark: bool, source: String, preview: Preview) {
        self.rendering = false;
        if self.dark == dark {
            self.previews.insert(source, preview);
            self.revision += 1;
        }
    }
}

pub(crate) fn source<'a>(text: &'a str, span: &Span, blocks: &[Block]) -> Option<&'a str> {
    if span.kind != SpanKind::CodeBlock {
        return None;
    }
    let [open, close] = span.markers.as_slice() else {
        return None;
    };
    let block = &blocks[block_at(blocks, span.range.start)?];
    if block.kind != BlockKind::CodeBlock {
        return None;
    }
    let opening = text.get(open.range.clone())?.trim_start();
    let fence = opening.chars().next()?;
    let language = opening
        .trim_start_matches(fence)
        .split_whitespace()
        .next()?;
    if !matches!(fence, '`' | '~') || !language.eq_ignore_ascii_case("mermaid") {
        return None;
    }
    let closing = text.get(close.range.clone())?.trim();
    if closing.len() < opening.bytes().take_while(|&b| b == fence as u8).count()
        || !closing.chars().all(|c| c == fence)
    {
        return None;
    }
    text.get(open.range.end.checked_add(1)?..close.range.start)
}

pub(crate) fn failure(source: &str) -> Option<&'static str> {
    (source.len() > MAX_SOURCE).then_some("mermaid — diagram too large")
}

pub(crate) fn render(source: &str, dark: bool, svg: &SvgRenderer) -> Preview {
    let output = render_svg(source, dark)?;
    let data = output.svg();
    let (width, height) = raster_size(data).ok_or("mermaid — invalid preview dimensions")?;
    let parsed = svg
        .parse_svg(data.as_bytes())
        .map_err(|_| "mermaid — invalid preview")?;
    svg.render_parsed(
        &parsed,
        SvgSize::ExactSize(gpui::size(width.into(), height.into())),
    )
    .map_err(|_| "mermaid — invalid preview")
}

fn render_svg(source: &str, dark: bool) -> Result<merman::SvgOutput, &'static str> {
    if let Some(failure) = failure(source) {
        return Err(failure);
    }
    let header = source
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("%%"));
    let look = match header.and_then(|line| line.split_whitespace().next()) {
        Some("flowchart" | "graph") => "neo",
        // Classic keeps sequence participants' fill intact in GPUI's SVG renderer.
        Some("sequenceDiagram") => "classic",
        _ => return Err("mermaid — unsupported diagram type"),
    };
    if source.lines().count() > 120 || source.matches('>').count() > 160 {
        return Err("mermaid — diagram too large");
    }
    if source.contains("%%{") {
        return Err("mermaid — diagram directives unavailable");
    }
    let (background, surface, border, text, line) = if dark {
        ("#18181b", "#27272a", "#71717a", "#f4f4f5", "#a1a1aa")
    } else {
        ("#ffffff", "#f4f4f5", "#a1a1aa", "#27272a", "#71717a")
    };
    let renderer = Renderer::new().with_presentation_engine(MermaidEngine::new().with_site_config(
        SourcePresentationConfig::from_value(serde_json::json!({
            "theme": "base",
            "look": look,
            "themeVariables": {
                "darkMode": dark,
                "radius": 8,
                "strokeWidth": 1,
                "dropShadow": "none",
                "useGradient": false,
                "background": background,
                "primaryColor": surface,
                "mainBkg": surface,
                "nodeBorder": border,
                "primaryBorderColor": border,
                "primaryTextColor": text,
                "textColor": text,
                "lineColor": line,
                "edgeLabelBackground": background,
                "clusterBkg": background,
                "clusterBorder": border,
                "actorBkg": surface,
                "actorBorder": border,
                "actorTextColor": text,
                "actorLineColor": border,
                "signalColor": line,
                "signalTextColor": text,
                "noteBkgColor": surface,
                "noteBorderColor": border,
                "noteTextColor": text,
            },
            "securityLevel": "strict",
            "htmlLabels": false,
            "maxEdges": 120,
        })),
    ));
    let request = SvgRequest {
        pipeline: Some(SvgPipeline::resvg_safe()),
        ..SvgRequest::default()
    };
    let output = renderer
        .render(RenderRequest::svg(
            source,
            OperationControl::new().with_deadline(Duration::from_secs(2)),
            request,
        ))
        .map_err(|_| "mermaid — could not render diagram")?;
    let RenderOutput::Svg(Some(output)) = output else {
        return Err("mermaid — could not render diagram");
    };
    Ok(output)
}

/// Read the view box emitted by the renderer before allocating a pixel buffer.
fn raster_size(svg: &str) -> Option<(i32, i32)> {
    let document = roxmltree::Document::parse(svg).ok()?;
    if document
        .descendants()
        .any(|node| matches!(node.tag_name().name(), "image" | "feImage"))
    {
        return None;
    }
    let view_box = document.root_element().attribute("viewBox")?;
    let mut values = view_box.split_ascii_whitespace().skip(2);
    let width: f32 = values.next()?.parse().ok()?;
    let height: f32 = values.next()?.parse().ok()?;
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let scale = (1536.0 / width.max(height)).min(1.5);
    Some((
        (width * scale).ceil() as i32,
        (height * scale).ceil() as i32,
    ))
}

pub(crate) fn intersects(span: &Span, marked: Option<&Range<usize>>) -> bool {
    marked.is_some_and(|range| diana_core::display::is_revealed(span, range))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_both_diagram_families_through_gpui() {
        let renderer = SvgRenderer::new(Arc::new(()));
        for source in [
            "flowchart LR\nA[开始] -->|下一步| B{完成}",
            "sequenceDiagram\nAlice->>Bob: 你好",
        ] {
            let light = render(source, false, &renderer).unwrap();
            let dark = render(source, true, &renderer).unwrap();
            let pixels = light.as_bytes(0).unwrap();
            assert!(pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0));
            let dark_pixels = dark.as_bytes(0).unwrap();
            assert!(
                pixels
                    .as_chunks::<4>()
                    .0
                    .contains(&[0xf5, 0xf4, 0xf4, 0xff])
            );
            assert!(
                dark_pixels
                    .as_chunks::<4>()
                    .0
                    .contains(&[0x2a, 0x27, 0x27, 0xff]),
                "{source}"
            );
            assert_eq!(&pixels[..4], &[0, 0, 0, 0]);
            assert_eq!(&dark_pixels[..4], &[0, 0, 0, 0]);
        }
    }

    #[test]
    fn flowchart_nodes_and_sequence_participants_have_rounded_corners() {
        for (source, radius) in [
            ("flowchart LR\nA --> B", "8"),
            ("sequenceDiagram\nAlice->>Bob: Hello", "3"),
        ] {
            let svg = render_svg(source, false).unwrap();
            let document = roxmltree::Document::parse(svg.svg()).unwrap();
            let rounded_boxes = document
                .descendants()
                .filter(|node| node.has_tag_name("rect") && node.attribute("rx") == Some(radius))
                .count();
            assert!(rounded_boxes >= 2, "{source}");
        }
    }

    #[test]
    fn rejects_unsupported_invalid_and_large_diagrams() {
        let renderer = SvgRenderer::new(Arc::new(()));
        for source in [
            "pie\n\"A\": 1",
            "flowchart LR\nA[",
            &"a".repeat(MAX_SOURCE + 1),
        ] {
            assert!(render(source, false, &renderer).is_err(), "{source}");
        }
    }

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
    fn extracts_only_closed_top_level_mermaid_fences() {
        for (text, expected) in [
            (
                "```mermaid\nflowchart LR\nA --> B\n```",
                Some("flowchart LR\nA --> B\n"),
            ),
            ("~~~mermaid\nflowchart LR\n~~~", Some("flowchart LR\n")),
            ("```mermaid\nflowchart LR\n~~~", None),
            ("> ```mermaid\n> flowchart LR\n> ```", None),
            ("- list\n\n  ```mermaid\n  flowchart LR\n  ```", None),
        ] {
            let spans = diana_core::markdown::parse(text);
            let blocks = diana_core::block_edit::blocks(text, &spans);
            assert_eq!(
                spans.iter().find_map(|span| source(text, span, &blocks)),
                expected
            );
        }
    }
}
