/// One heading of a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    /// 1 for `#`, up to 6 for `######`.
    pub level: u8,
    pub text: String,
    /// Zero-based line the heading is on.
    pub line: usize,
}

/// The ATX headings (`# Title`) of `text`, in order.
///
/// This is a light line scan for the outline, not a Markdown parser. It skips the frontmatter
/// block and fenced code blocks, and does not recognise setext headings (`Title` underlined
/// with `===`). A heading may be indented by up to three spaces; `#tag` (no space after the
/// hashes) is not a heading; an optional closing run of `#` is dropped.
pub fn headings(text: &str) -> Vec<Heading> {
    let mut out = Vec::new();
    let mut lines = text.lines().enumerate().peekable();

    // Frontmatter: a first line of `---` up to the next line of `---` (or `...`).
    if lines.peek().is_some_and(|(_, l)| l.trim_end() == "---") {
        lines.next();
        for (_, l) in lines.by_ref() {
            let l = l.trim_end();
            if l == "---" || l == "..." {
                break;
            }
        }
    }

    let mut fence: Option<(char, usize)> = None;
    for (line_no, line) in lines {
        let indent = line.len() - line.trim_start_matches(' ').len();
        let body = &line[indent..];

        if let Some((ch, len)) = fence {
            // a closing fence: at most three spaces of indent, at least as many fence chars,
            // nothing else on the line
            let run = body.chars().take_while(|&c| c == ch).count();
            if indent <= 3 && run >= len && body[run * ch.len_utf8()..].trim().is_empty() {
                fence = None;
            }
            continue;
        }
        if indent <= 3
            && let Some(open) = fence_open(body)
        {
            fence = Some(open);
            continue;
        }
        if indent <= 3
            && let Some(h) = atx(body, line_no)
        {
            out.push(h);
        }
    }
    out
}

/// `(fence char, length)` if `body` opens a fenced code block.
fn fence_open(body: &str) -> Option<(char, usize)> {
    let ch = body.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = body.chars().take_while(|&c| c == ch).count();
    if len < 3 {
        return None;
    }
    // an info string after a backtick fence may not contain a backtick
    let rest = &body[len..];
    if ch == '`' && rest.contains('`') {
        return None;
    }
    Some((ch, len))
}

fn atx(body: &str, line: usize) -> Option<Heading> {
    let hashes = body.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &body[hashes..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let mut text = rest.trim();
    // closing sequence: trailing `#`s separated from the text by a space (or the whole text)
    let without = text.trim_end_matches('#');
    if without.is_empty() || without.ends_with([' ', '\t']) {
        text = without.trim_end();
    }
    if text.is_empty() {
        return None;
    }
    Some(Heading {
        level: hashes as u8,
        text: text.to_owned(),
        line,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(text: &str) -> Vec<(u8, String)> {
        headings(text)
            .into_iter()
            .map(|h| (h.level, h.text))
            .collect()
    }

    #[test]
    fn finds_levels_in_order_with_line_numbers() {
        let hs = headings("# One\n\ntext\n## Two\n###### Six\n");
        assert_eq!(
            hs,
            [
                Heading {
                    level: 1,
                    text: "One".into(),
                    line: 0
                },
                Heading {
                    level: 2,
                    text: "Two".into(),
                    line: 3
                },
                Heading {
                    level: 6,
                    text: "Six".into(),
                    line: 4
                },
            ]
        );
    }

    #[test]
    fn needs_a_space_after_the_hashes_and_at_most_six() {
        assert!(summary("#tag\n#hashtag text\n####### seven\n").is_empty());
        assert_eq!(summary("#\t tab"), [(1, "tab".to_owned())]);
    }

    #[test]
    fn indent_up_to_three_spaces_only() {
        assert_eq!(summary("   # ok\n    # code\n"), [(1, "ok".to_owned())]);
    }

    #[test]
    fn closing_hashes_are_dropped_but_c_sharp_is_kept() {
        assert_eq!(summary("## Title ##\n"), [(2, "Title".to_owned())]);
        assert_eq!(summary("# C#\n"), [(1, "C#".to_owned())]);
        assert_eq!(summary("# Done #  \n"), [(1, "Done".to_owned())]);
    }

    #[test]
    fn empty_headings_are_skipped() {
        assert!(summary("#\n## \n### ###\n").is_empty());
    }

    #[test]
    fn fenced_code_is_skipped_including_longer_and_tilde_fences() {
        let text =
            "# A\n```\n# not\n```\n## B\n````\n```\n# still not\n````\n~~~\n# no\n~~~\n# C\n";
        assert_eq!(
            summary(text),
            [
                (1, "A".to_owned()),
                (2, "B".to_owned()),
                (1, "C".to_owned())
            ]
        );
    }

    #[test]
    fn an_unclosed_fence_hides_the_rest() {
        assert_eq!(summary("# A\n```\n# B\n"), [(1, "A".to_owned())]);
    }

    #[test]
    fn frontmatter_is_skipped() {
        let text = "---\ntitle: x\n# comment\n---\n# Real\n";
        assert_eq!(summary(text), [(1, "Real".to_owned())]);
        // only at the very start; later `---` is a rule, not frontmatter
        assert_eq!(
            summary("# A\n---\n# B\n"),
            [(1, "A".to_owned()), (1, "B".to_owned())]
        );
    }

    #[test]
    fn handles_crlf_and_non_ascii() {
        assert_eq!(
            summary("# 计划\r\n## Éclair\r\n"),
            [(1, "计划".to_owned()), (2, "Éclair".to_owned())]
        );
    }

    #[test]
    fn empty_text_has_no_headings() {
        assert!(headings("").is_empty());
    }
}
