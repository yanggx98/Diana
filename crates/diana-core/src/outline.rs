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

/// Counts user-visible words and CJK characters in a Markdown note:
/// - Skips YAML front matter, Markdown syntax markers (`#`, `>`, `-`, `**`, link URLs, rules),
///   Callout header markers (`[!tip|...]`), images (`![alt](url)`), and `` ```card `` blocks.
/// - Counts each CJK ideograph / kana / Hangul character as 1, and each contiguous Latin/numeric
///   word (including internal apostrophes, hyphens, and decimal/version dots like `don't` or `0.7`)
///   as 1.
pub fn word_count(text: &str) -> usize {
    use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

    let fm_len = crate::markdown::frontmatter_len(text).unwrap_or(0);
    let body = &text[fm_len..];
    if body.is_empty() {
        return 0;
    }

    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);

    let mut total = 0usize;
    let mut skip_depth = 0usize;
    let mut in_blockquote = 0usize;

    for (event, range) in Parser::new_ext(body, opts).into_offset_iter() {
        match event {
            Event::Start(Tag::Image { .. }) => skip_depth += 1,
            Event::End(TagEnd::Image) => skip_depth = skip_depth.saturating_sub(1),
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(ref info)))
                if info
                    .split_whitespace()
                    .next()
                    .is_some_and(|w| w.eq_ignore_ascii_case("card")) =>
            {
                skip_depth += 1;
            }
            Event::End(TagEnd::CodeBlock) if skip_depth > 0 => {
                skip_depth = skip_depth.saturating_sub(1);
            }
            Event::Start(Tag::BlockQuote(_)) => in_blockquote += 1,
            Event::End(TagEnd::BlockQuote(_)) => in_blockquote = in_blockquote.saturating_sub(1),
            Event::Text(ref s) | Event::Code(ref s) if skip_depth == 0 => {
                if in_blockquote > 0 {
                    let line = crate::motion::line_range(body, range.start.min(body.len()));
                    if let Some(title) = crate::callout::title_range(&body[line.clone()]) {
                        let title_start = line.start + title.start;
                        if range.start < title_start {
                            if range.end > title_start
                                && body.is_char_boundary(title_start)
                                && body.is_char_boundary(range.end)
                            {
                                total += count_segment(&body[title_start..range.end]);
                            }
                            continue;
                        }
                    }
                }
                total += count_segment(s);
            }
            _ => {}
        }
    }
    total
}

pub(crate) fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x11FF   // Hangul Jamo
        | 0x3040..=0x309F // Hiragana
        | 0x30A0..=0x30FF // Katakana
        | 0x31F0..=0x31FF // Katakana Phonetic Extensions
        | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xAC00..=0xD7AF // Hangul Syllables
        | 0xF900..=0xFAFF // CJK Compatibility Ideographs
        | 0x20000..=0x323AF // CJK Extensions B-G
    )
}

fn count_segment(s: &str) -> usize {
    let mut count = 0usize;
    let mut in_word = false;
    let mut prev_digit = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if is_cjk(c) {
            in_word = false;
            prev_digit = false;
            count += 1;
        } else if c.is_alphanumeric() {
            if !in_word {
                in_word = true;
                count += 1;
            }
            prev_digit = c.is_ascii_digit();
        } else if in_word
            && (matches!(c, '\'' | '\u{2019}' | '-')
                && chars
                    .peek()
                    .is_some_and(|&n| n.is_alphanumeric() && !is_cjk(n))
                || (c == '.' && prev_digit && chars.peek().is_some_and(char::is_ascii_digit)))
        {
            prev_digit = false;
        } else {
            in_word = false;
            prev_digit = false;
        }
    }
    count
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

    #[test]
    fn word_count_handles_cjk_latin_and_strips_markdown_markers() {
        // Exact reported case: `# 你好` (2) + `这是以篇文章。` (6) + empty callout `> [!tip] ` (0) = 8.
        assert_eq!(word_count("# 你好\n这是以篇文章。\n> [!tip] "), 8);
        // Callout with custom title and body counts only title & body text, not `[!tip|c=blue]-`.
        assert_eq!(word_count("> [!tip|c=blue]- 提示标题\n> 正文内容"), 8);
        // Mixed CJK + English + version number + punctuation.
        assert_eq!(word_count("在 Diana 0.7 中写 Markdown 笔记。"), 8);
        // English contractions & hyphenated words stay single words.
        assert_eq!(word_count("Don't stop well-known ideas."), 4);
        // Front matter, links URLs, images, rules, and ```card blocks are excluded.
        let note = "\
---
title: Front Matter
tags: [a, b]
---
[查看文档](https://example.com/path/to/page)

![Pasted image 20261204.png](assets/pic.png)

---

```card
url: https://example.com
title: Example
```
";
        assert_eq!(word_count(note), 4);
        assert_eq!(word_count(""), 0);
    }
}
