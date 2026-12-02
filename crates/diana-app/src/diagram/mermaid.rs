use std::time::Duration;

use gpui::SvgRenderer;
use merman::{
    MermaidEngine, OperationControl, RenderOutput, RenderRequest, Renderer,
    SourcePresentationConfig, SvgRequest, svg::SvgPipeline,
};

use super::{MAX_SOURCE, Preview, rasterize_svg};

pub(super) fn failure(source: &str) -> Option<&'static str> {
    (source.len() > MAX_SOURCE).then_some("mermaid — diagram too large")
}

pub(super) fn render(source: &str, dark: bool, svg: &SvgRenderer) -> Preview {
    let output = render_svg(source, dark)?;
    rasterize_svg(
        output.svg(),
        svg,
        "mermaid — invalid preview dimensions",
        "mermaid — invalid preview",
    )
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
        // Classic keeps fills and borders intact in GPUI's SVG renderer.
        Some(
            "sequenceDiagram" | "classDiagram" | "stateDiagram" | "stateDiagram-v2" | "erDiagram"
            | "gantt" | "mindmap" | "pie",
        ) => "classic",
        _ => return Err("mermaid — unsupported diagram type"),
    };
    if source.lines().count() > 120 || source.matches('>').count() > 160 {
        return Err("mermaid — diagram too large");
    }
    if source.contains("%%{") {
        return Err("mermaid — diagram directives unavailable");
    }
    let (background, surface, border, text, line) = if dark {
        ("#212124", "#2b2b30", "#71717a", "#f4f4f5", "#a1a1aa")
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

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
                    .contains(&[0x30, 0x2b, 0x2b, 0xff]),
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
    fn renders_additional_mermaid_families_through_gpui() {
        let renderer = SvgRenderer::new(Arc::new(()));
        for source in [
            "classDiagram\nclass Note {\n  +String title\n}\nVault --> Note",
            "stateDiagram-v2\n[*] --> Idle\nIdle --> Editing",
            "erDiagram\nVAULT ||--o{ NOTE : contains",
            "gantt\ntitle Plan\nsection Dev\nTask A :a1, 2026-01-01, 3d",
            "mindmap\n  root((Diana))\n    Mermaid\n    PlantUML",
            "pie title Usage\n  \"Notes\" : 70\n  \"Diagrams\" : 30",
        ] {
            let light =
                render(source, false, &renderer).unwrap_or_else(|e| panic!("{e}: {source}"));
            let dark = render(source, true, &renderer).unwrap_or_else(|e| panic!("{e}: {source}"));
            assert!(
                light
                    .as_bytes(0)
                    .unwrap()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[3] > 0),
                "light empty: {source}"
            );
            assert!(
                dark.as_bytes(0)
                    .unwrap()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[3] > 0),
                "dark empty: {source}"
            );
        }
    }

    #[test]
    fn rejects_unsupported_invalid_and_large_diagrams() {
        let renderer = SvgRenderer::new(Arc::new(()));
        for source in [
            "sankey-beta\nA,B,1",
            "flowchart LR\nA[",
            &"a".repeat(MAX_SOURCE + 1),
        ] {
            assert!(render(source, false, &renderer).is_err(), "{source}");
        }
    }
}
