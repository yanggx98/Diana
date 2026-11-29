use std::panic::{AssertUnwindSafe, catch_unwind};

use gpui::SvgRenderer;

use super::{MAX_SOURCE, Preview, rasterize_svg};

const MAX_LINES: usize = 200;

pub(super) fn failure(source: &str) -> Option<&'static str> {
    if source.len() > MAX_SOURCE || source.lines().count() > MAX_LINES {
        return Some("plantuml — diagram too large");
    }
    if has_disallowed_directive(source) {
        return Some("plantuml — external includes unavailable");
    }
    None
}

pub(super) fn render(source: &str, dark: bool, svg: &SvgRenderer) -> Preview {
    let data = render_svg(source, dark)?;
    rasterize_svg(
        &data,
        svg,
        "plantuml — invalid preview dimensions",
        "plantuml — invalid preview",
    )
}

fn render_svg(source: &str, dark: bool) -> Result<String, &'static str> {
    if let Some(err) = failure(source) {
        return Err(err);
    }
    if source.trim().is_empty() {
        return Err("plantuml — empty diagram");
    }
    let prepared = prepare_source(source, dark);
    let rendered = catch_unwind(AssertUnwindSafe(|| plantuml_core::render(&prepared)))
        .map_err(|_| "plantuml — could not render diagram")?;
    match rendered {
        Ok(svg) => Ok(svg),
        Err(plantuml_core::Error::Unsupported(_)) => Err("plantuml — unsupported diagram type"),
        Err(plantuml_core::Error::Syntax(_)) => Err("plantuml — syntax error"),
        Err(plantuml_core::Error::NoDiagram) => Err("plantuml — could not render diagram"),
    }
}

fn has_disallowed_directive(source: &str) -> bool {
    source.lines().any(|line| {
        let trimmed = line.trim_start();
        let lower = trimmed.to_ascii_lowercase();
        lower.starts_with("!include")
            || lower.starts_with("!import")
            || lower.starts_with("!pragma teoz")
    })
}

/// Wraps bare PlantUML snippets in `@startuml`/`@enduml` and injects Diana's neutral light/dark
/// theme when the diagram doesn't declare its own theme or background, without mutating the note.
fn prepare_source(source: &str, dark: bool) -> String {
    let has_start = source
        .lines()
        .any(|line| line.trim_start().starts_with("@start"));
    let wrapped = if has_start {
        source.to_owned()
    } else {
        format!("@startuml\n{source}\n@enduml\n")
    };

    if !supports_theme_injection(&wrapped) || has_custom_theme(&wrapped) {
        return wrapped;
    }

    let theme = theme_block(dark);
    let mut out = String::with_capacity(wrapped.len() + theme.len() + 1);
    let mut injected = false;
    for line in wrapped.split_inclusive('\n') {
        out.push_str(line);
        if !injected && line.trim_start().starts_with("@start") {
            if !line.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(theme);
            injected = true;
        }
    }
    out
}

fn supports_theme_injection(source: &str) -> bool {
    let Some(first) = source
        .lines()
        .find(|line| line.trim_start().starts_with("@start"))
    else {
        return false;
    };
    let rest = first
        .trim_start()
        .strip_prefix("@start")
        .unwrap_or_default();
    let kind: String = rest
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    matches!(
        kind.to_ascii_lowercase().as_str(),
        "uml" | "mindmap" | "wbs" | "gantt"
    )
}

fn has_custom_theme(source: &str) -> bool {
    source.lines().any(|line| {
        let lower = line.trim_start().to_ascii_lowercase();
        lower.starts_with("!theme") || lower.starts_with("skinparam backgroundcolor")
    })
}

fn theme_block(dark: bool) -> &'static str {
    if dark {
        concat!(
            "skinparam backgroundColor transparent\n",
            "skinparam shadowing false\n",
            "skinparam roundCorner 8\n",
            "skinparam defaultFontColor #f4f4f5\n",
            "skinparam ArrowColor #a1a1aa\n",
            "skinparam ArrowFontColor #f4f4f5\n",
            "skinparam BorderColor #71717a\n",
            "skinparam SequenceLifeLineBorderColor #71717a\n",
            "skinparam SequenceLifeLineBackgroundColor #27272a\n",
            "skinparam ParticipantBackgroundColor #27272a\n",
            "skinparam ParticipantBorderColor #71717a\n",
            "skinparam ParticipantFontColor #f4f4f5\n",
            "skinparam ActorBackgroundColor #27272a\n",
            "skinparam ActorBorderColor #71717a\n",
            "skinparam ActorFontColor #f4f4f5\n",
            "skinparam ClassBackgroundColor #27272a\n",
            "skinparam ClassBorderColor #71717a\n",
            "skinparam ClassFontColor #f4f4f5\n",
            "skinparam ClassAttributeFontColor #d4d4d8\n",
            "skinparam StateBackgroundColor #27272a\n",
            "skinparam StateBorderColor #71717a\n",
            "skinparam StateFontColor #f4f4f5\n",
            "skinparam ActivityBackgroundColor #27272a\n",
            "skinparam ActivityBorderColor #71717a\n",
            "skinparam ActivityFontColor #f4f4f5\n",
            "skinparam NoteBackgroundColor #27272a\n",
            "skinparam NoteBorderColor #71717a\n",
            "skinparam NoteFontColor #f4f4f5\n",
        )
    } else {
        concat!(
            "skinparam backgroundColor transparent\n",
            "skinparam shadowing false\n",
            "skinparam roundCorner 8\n",
            "skinparam defaultFontColor #27272a\n",
            "skinparam ArrowColor #71717a\n",
            "skinparam ArrowFontColor #27272a\n",
            "skinparam BorderColor #a1a1aa\n",
            "skinparam SequenceLifeLineBorderColor #a1a1aa\n",
            "skinparam SequenceLifeLineBackgroundColor #f4f4f5\n",
            "skinparam ParticipantBackgroundColor #f4f4f5\n",
            "skinparam ParticipantBorderColor #a1a1aa\n",
            "skinparam ParticipantFontColor #27272a\n",
            "skinparam ActorBackgroundColor #f4f4f5\n",
            "skinparam ActorBorderColor #a1a1aa\n",
            "skinparam ActorFontColor #27272a\n",
            "skinparam ClassBackgroundColor #f4f4f5\n",
            "skinparam ClassBorderColor #a1a1aa\n",
            "skinparam ClassFontColor #27272a\n",
            "skinparam ClassAttributeFontColor #3f3f46\n",
            "skinparam StateBackgroundColor #f4f4f5\n",
            "skinparam StateBorderColor #a1a1aa\n",
            "skinparam StateFontColor #27272a\n",
            "skinparam ActivityBackgroundColor #f4f4f5\n",
            "skinparam ActivityBorderColor #a1a1aa\n",
            "skinparam ActivityFontColor #27272a\n",
            "skinparam NoteBackgroundColor #f4f4f5\n",
            "skinparam NoteBorderColor #a1a1aa\n",
            "skinparam NoteFontColor #27272a\n",
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn renders_common_plantuml_diagrams_through_gpui() {
        let renderer = SvgRenderer::new(Arc::new(()));
        for source in [
            "Alice -> Bob: 你好\nBob --> Alice: 收到",
            "@startuml\nclass Note {\n  +title: String\n}\nclass Vault\nVault \"1\" *-- \"*\" Note\n@enduml",
            "@startuml\nstart\n:编写笔记;\nif (预览?) then (是)\n  :渲染图表;\nelse (否)\n  :显示源码;\nendif\nstop\n@enduml",
            "@startuml\n[*] --> Idle\nIdle --> Rendering : edit\nRendering --> Idle : done\n@enduml",
            "@startmindmap\n* Diana\n** Mermaid\n** PlantUML\n@endmindmap",
        ] {
            let light =
                render(source, false, &renderer).unwrap_or_else(|e| panic!("{e}: {source}"));
            let dark = render(source, true, &renderer).unwrap_or_else(|e| panic!("{e}: {source}"));
            let light_pixels = light.as_bytes(0).unwrap();
            let dark_pixels = dark.as_bytes(0).unwrap();
            assert!(
                light_pixels.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
                "light empty: {source}"
            );
            assert!(
                dark_pixels.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
                "dark empty: {source}"
            );
        }
    }

    #[test]
    fn rejects_disallowed_unsupported_and_large_diagrams() {
        let renderer = SvgRenderer::new(Arc::new(()));
        for source in [
            "",
            "   \n  ",
            "!include /etc/passwd\nAlice -> Bob",
            "@startuml\n!includeurl https://example.com/a.puml\nAlice -> Bob\n@enduml",
            "@startbpm\nAlice -> Bob\n@endbpm",
            &"a".repeat(MAX_SOURCE + 1),
        ] {
            assert!(render(source, false, &renderer).is_err(), "{source}");
        }
    }

    #[test]
    fn respects_custom_theme_without_injecting_override() {
        let source = "@startuml\n!theme plain\nAlice -> Bob: hi\n@enduml\n";
        let prepared = prepare_source(source, true);
        assert_eq!(prepared, source);
    }
}
