//! Syntax highlighting for fenced code blocks, on syntect's parser (no themes: the UI maps
//! [`Token`] to its own colors).

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    sync::{Arc, Mutex, OnceLock},
};

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxSet};

/// What a stretch of code is, in terms every language shares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Token {
    Keyword,
    String,
    Comment,
    Number,
    /// Other constants: `true`, `None`, escapes, ...
    Constant,
    Function,
    Type,
    /// `+`, `=`, `->`, `&&`, ...
    Operator,
    /// Brackets, separators and terminators: `(`, `{`, `,`, `;`. Not the quotes of a string or
    /// the marks of a comment, which belong to those.
    Punctuation,
}

/// Code longer than this is shown without highlighting, so one huge block cannot stall typing.
const MAX_BYTES: usize = 100_000;
const MAX_LINES: usize = 3_000;
/// How many highlighted blocks are remembered.
const CACHE_LIMIT: usize = 64;

/// Highlighted ranges of a block's code: sorted, not overlapping, never across a line end.
pub type Tokens = Arc<Vec<(Range<usize>, Token)>>;

fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    // bat's definitions: the usual languages plus TypeScript, TOML, Kotlin, Swift, Dockerfile, ...
    SET.get_or_init(two_face::syntax::extra_newlines)
}

/// Loads the syntax definitions now. Call it from a background thread at start-up: the first
/// highlight would otherwise spend a few tens of milliseconds on it.
pub fn warm_up() {
    syntaxes();
}

/// The language name written after a fence (`rust` in ```` ```rust,no_run ````), cleaned up.
pub fn language_of(info: &str) -> Option<&str> {
    let word = info
        .split(|c: char| c.is_whitespace() || c == ',' || c == '{')
        .next()?
        .trim_start_matches('.');
    (!word.is_empty()).then_some(word)
}

/// The name syntect's bundled syntaxes know a fence language by.
fn alias(language: &str) -> String {
    let lower = language.to_lowercase();
    match lower.as_str() {
        "jsx" | "mjs" | "cjs" => "js".into(),
        "shell" | "console" | "zsh" | "bash" | "sh" | "shellscript" => "sh".into(),
        "powershell" | "pwsh" | "ps" | "ps1" | "psm1" | "psd1" => "powershell".into(),
        "csharp" | "c#" => "cs".into(),
        "golang" => "go".into(),
        "py" | "python3" => "py".into(),
        "yml" => "yaml".into(),
        "html5" => "html".into(),
        _ => lower,
    }
}

fn find_syntax<'a>(
    set: &'a SyntaxSet,
    language: &str,
) -> Option<&'a syntect::parsing::SyntaxReference> {
    let token = alias(language);
    set.find_syntax_by_token(&token).or_else(|| {
        set.syntaxes()
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(&token))
    })
}

fn is_known(set: &SyntaxSet, language: &str) -> bool {
    let token = alias(language);
    token == "powershell" || find_syntax(set, language).is_some()
}

/// Whether `language` has a syntax (without loading anything else than the syntax set).
pub fn knows(language: &str) -> bool {
    is_known(syntaxes(), language)
}

fn cache() -> &'static Mutex<HashMap<u64, Option<Tokens>>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, Option<Tokens>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The highlighted ranges of `code` (byte offsets into it) written in `language`, or `None` when
/// the language is unknown or the code is too big. Results are remembered, so editing elsewhere
/// in a note does not highlight its blocks again.
pub fn highlight(language: &str, code: &str) -> Option<Tokens> {
    if code.len() > MAX_BYTES || code.is_empty() {
        return None;
    }
    let mut hasher = DefaultHasher::new();
    (language, code).hash(&mut hasher);
    let key = hasher.finish();
    if let Ok(cache) = cache().lock()
        && let Some(hit) = cache.get(&key)
    {
        return hit.clone();
    }
    let result = run(language, code).map(Arc::new);
    if let Ok(mut cache) = cache().lock() {
        if cache.len() >= CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(key, result.clone());
    }
    result
}

/// Which token a scope stack is in: the innermost scope that means something wins.
fn classify(stack: &ScopeStack, scopes: &Scopes) -> Option<Token> {
    // punctuation only counts when nothing around it says more (the quote that opens a string
    // is part of the string)
    let mut punctuation = false;
    for scope in stack.as_slice().iter().rev() {
        let hit = |s: Scope| s.is_prefix_of(*scope);
        if hit(scopes.comment) {
            return Some(Token::Comment);
        }
        if hit(scopes.string) {
            return Some(Token::String);
        }
        if hit(scopes.number) {
            return Some(Token::Number);
        }
        if hit(scopes.constant) || hit(scopes.support_constant) {
            return Some(Token::Constant);
        }
        if hit(scopes.operator) {
            return Some(Token::Operator);
        }
        if hit(scopes.punctuation) {
            punctuation = true;
            continue;
        }
        if hit(scopes.keyword)
            || hit(scopes.storage)
            || hit(scopes.tag)
            || hit(scopes.variable_language)
        {
            return Some(Token::Keyword);
        }
        if hit(scopes.function) || hit(scopes.support_function) || hit(scopes.variable_function) {
            return Some(Token::Function);
        }
        if hit(scopes.entity_type) || hit(scopes.support_type) {
            return Some(Token::Type);
        }
    }
    punctuation.then_some(Token::Punctuation)
}

struct Scopes {
    comment: Scope,
    string: Scope,
    number: Scope,
    constant: Scope,
    support_constant: Scope,
    operator: Scope,
    punctuation: Scope,
    keyword: Scope,
    storage: Scope,
    tag: Scope,
    variable_language: Scope,
    function: Scope,
    support_function: Scope,
    variable_function: Scope,
    entity_type: Scope,
    support_type: Scope,
}

fn scopes() -> Option<Scopes> {
    let s = |name: &str| Scope::new(name).ok();
    Some(Scopes {
        comment: s("comment")?,
        string: s("string")?,
        number: s("constant.numeric")?,
        constant: s("constant")?,
        support_constant: s("support.constant")?,
        operator: s("keyword.operator")?,
        punctuation: s("punctuation")?,
        keyword: s("keyword")?,
        storage: s("storage")?,
        tag: s("entity.name.tag")?,
        variable_language: s("variable.language")?,
        function: s("entity.name.function")?,
        support_function: s("support.function")?,
        variable_function: s("variable.function")?,
        entity_type: s("entity.name")?,
        support_type: s("support")?,
    })
}

fn run(language: &str, code: &str) -> Option<Vec<(Range<usize>, Token)>> {
    if code.lines().count() > MAX_LINES {
        return None;
    }
    if alias(language) == "powershell" {
        return Some(highlight_powershell(code));
    }
    let set = syntaxes();
    let syntax = find_syntax(set, language)?;
    let scopes = scopes()?;
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut out: Vec<(Range<usize>, Token)> = Vec::new();
    let mut push = |range: Range<usize>, token: Option<Token>| {
        let Some(token) = token else { return };
        if range.is_empty() {
            return;
        }
        match out.last_mut() {
            Some((last, t)) if *t == token && last.end == range.start => last.end = range.end,
            _ => out.push((range, token)),
        }
    };
    let mut line_start = 0;
    for line in code.split_inclusive('\n') {
        // the parser wants the newline; tokens stop before it
        let visible = line.trim_end_matches(['\n', '\r']).len();
        let ops = state.parse_line(line, set).ok()?;
        let (mut at, mut current) = (0usize, classify(&stack, &scopes));
        for (index, op) in ops {
            let index = index.min(visible);
            if index > at {
                push(line_start + at..line_start + index, current);
                at = index;
            }
            stack.apply(&op).ok()?;
            current = classify(&stack, &scopes);
        }
        if visible > at {
            push(line_start + at..line_start + visible, current);
        }
        line_start += line.len();
    }
    Some(out)
}

/// Lightweight PowerShell highlighter (since `two_face`'s bundled syntax set omits PowerShell).
/// Emits sorted, non-overlapping tokens that never cross line endings.
fn highlight_powershell(code: &str) -> Vec<(Range<usize>, Token)> {
    const KEYWORDS: &[&str] = &[
        "begin",
        "break",
        "catch",
        "class",
        "continue",
        "data",
        "do",
        "dynamicparam",
        "else",
        "elseif",
        "end",
        "enum",
        "exit",
        "filter",
        "finally",
        "for",
        "foreach",
        "from",
        "function",
        "if",
        "in",
        "param",
        "process",
        "return",
        "switch",
        "throw",
        "trap",
        "try",
        "until",
        "using",
        "while",
    ];
    let bytes = code.as_bytes();
    let mut out: Vec<(Range<usize>, Token)> = Vec::new();
    let mut in_block_comment = false;
    let mut line_start = 0;

    for raw_line in code.split_inclusive('\n') {
        let line_len = raw_line.trim_end_matches(['\r', '\n']).len();
        let line_end = line_start + line_len;
        let mut i = line_start;

        while i < line_end {
            if in_block_comment {
                if let Some(rel) = code[i..line_end].find("#>") {
                    let end = i + rel + 2;
                    out.push((i..end, Token::Comment));
                    in_block_comment = false;
                    i = end;
                } else {
                    out.push((i..line_end, Token::Comment));
                    i = line_end;
                }
                continue;
            }

            let b = bytes[i];
            if b.is_ascii_whitespace() {
                i += 1;
                continue;
            }
            // Block comment `<# ... #>`
            if b == b'<' && bytes.get(i + 1) == Some(&b'#') {
                if let Some(rel) = code[i + 2..line_end].find("#>") {
                    let end = i + 2 + rel + 2;
                    out.push((i..end, Token::Comment));
                    i = end;
                } else {
                    out.push((i..line_end, Token::Comment));
                    in_block_comment = true;
                    i = line_end;
                }
                continue;
            }
            // Line comment `# ...`
            if b == b'#' {
                out.push((i..line_end, Token::Comment));
                break;
            }
            // Strings `"..."` and `'...'` (PowerShell escapes with backtick `` ` `` in double quotes)
            if b == b'"' || b == b'\'' {
                let quote = b;
                let mut j = i + 1;
                while j < line_end {
                    if quote == b'"' && bytes[j] == b'`' && j + 1 < line_end {
                        j += 2;
                        continue;
                    }
                    if bytes[j] == quote {
                        j += 1;
                        if quote == b'\'' && bytes.get(j) == Some(&b'\'') {
                            j += 1;
                            continue;
                        }
                        break;
                    }
                    j += 1;
                }
                out.push((i..j, Token::String));
                i = j;
                continue;
            }
            // Variables `$foo`, `$env:PATH`, `$_`, `$true`, `$false`, `$null`
            if b == b'$' {
                let mut j = i + 1;
                while j < line_end
                    && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'_' | b':'))
                {
                    j += 1;
                }
                if j > i + 1 {
                    out.push((i..j, Token::Constant));
                    i = j;
                    continue;
                }
            }
            // Type literals `[string]`, `[int]`, `[System.IO.Path]`
            if b == b'['
                && let Some(rel) = code[i + 1..line_end].find(']')
                && rel > 0
                && code[i + 1..i + 1 + rel]
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_'))
            {
                let close = i + 1 + rel;
                out.push((i..i + 1, Token::Punctuation));
                out.push((i + 1..close, Token::Type));
                out.push((close..close + 1, Token::Punctuation));
                i = close + 1;
                continue;
            }
            // Numbers
            if b.is_ascii_digit() {
                let mut j = i + 1;
                while j < line_end
                    && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'.' | b'_'))
                {
                    j += 1;
                }
                out.push((i..j, Token::Number));
                i = j;
                continue;
            }
            // Dash operators (`-eq`, `-ne`, `-gt`, `-and`, ...) or cmdlet parameters (`-Path`)
            if b == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_alphabetic) {
                let mut j = i + 1;
                while j < line_end && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                    j += 1;
                }
                out.push((i..j, Token::Operator));
                i = j;
                continue;
            }
            // Identifiers, keywords, and `Verb-Noun` cmdlets
            if b.is_ascii_alphabetic() || b == b'_' {
                let mut j = i + 1;
                let mut has_hyphen = false;
                while j < line_end
                    && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'_' | b'-'))
                {
                    if bytes[j] == b'-' {
                        has_hyphen = true;
                    }
                    j += 1;
                }
                let word = &code[i..j];
                if has_hyphen {
                    out.push((i..j, Token::Function));
                } else if KEYWORDS.iter().any(|k| word.eq_ignore_ascii_case(k)) {
                    out.push((i..j, Token::Keyword));
                }
                i = j;
                continue;
            }
            // Operators and punctuation
            if matches!(
                b,
                b'|' | b'=' | b'+' | b'-' | b'*' | b'/' | b'!' | b'<' | b'>' | b'&'
            ) {
                out.push((i..i + 1, Token::Operator));
                i += 1;
                continue;
            }
            if matches!(
                b,
                b'(' | b')' | b'{' | b'}' | b'[' | b']' | b',' | b';' | b'.'
            ) {
                out.push((i..i + 1, Token::Punctuation));
                i += 1;
                continue;
            }
            // Advance by one UTF-8 character.
            i += code[i..line_end].chars().next().map_or(1, char::len_utf8);
        }

        line_start += raw_line.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens_of(language: &str, code: &str) -> Vec<(String, Token)> {
        highlight(language, code)
            .expect("known language")
            .iter()
            .map(|(r, t)| (code[r.clone()].to_owned(), *t))
            .collect()
    }

    fn has(tokens: &[(String, Token)], text: &str, token: Token) -> bool {
        tokens.iter().any(|(s, t)| s.contains(text) && *t == token)
    }

    #[test]
    fn operators_and_punctuation_are_their_own_tokens() {
        let code = "int f(int a) {\n    return a + 1;\n}\n";
        let t = tokens_of("c", code);
        assert!(has(&t, "+", Token::Operator), "{t:?}");
        assert!(has(&t, ";", Token::Punctuation), "{t:?}");
        assert!(has(&t, "{", Token::Punctuation), "{t:?}");
        // the quotes of a string stay part of the string, and so does a comment's `//`
        let t = tokens_of("c", "puts(\"hi\"); // x\n");
        assert!(has(&t, "\"hi\"", Token::String), "{t:?}");
        assert!(has(&t, "// x", Token::Comment), "{t:?}");
        assert!(
            !t.iter()
                .any(|(s, tk)| s.contains('"') && *tk == Token::Punctuation)
        );
    }

    #[test]
    fn rust_keywords_strings_comments_and_numbers() {
        let code = "fn main() {\n    let x = 42; // answer\n    println!(\"hi\");\n}\n";
        let t = tokens_of("rust", code);
        assert!(has(&t, "fn", Token::Keyword), "{t:?}");
        assert!(has(&t, "let", Token::Keyword));
        assert!(has(&t, "42", Token::Number));
        assert!(has(&t, "// answer", Token::Comment));
        assert!(has(&t, "\"hi\"", Token::String));
    }

    #[test]
    fn cpp_function_calls_and_comments() {
        let code =
            "/* note */\nk_work_init_delayable(&work, Handler);\nSetObserver(EventHandler);\n";
        let t = tokens_of("c++", code);
        assert!(has(&t, "/* note */", Token::Comment), "{t:?}");
        assert!(has(&t, "k_work_init_delayable", Token::Function), "{t:?}");
        assert!(has(&t, "SetObserver", Token::Function), "{t:?}");
    }

    #[test]
    fn multi_line_comments_and_strings_continue_across_lines() {
        let t = tokens_of("js", "/* one\ntwo */ var a = `x\ny`;\n");
        let comments: Vec<_> = t.iter().filter(|(_, k)| *k == Token::Comment).collect();
        assert!(comments.iter().any(|(s, _)| s.contains("one")));
        assert!(comments.iter().any(|(s, _)| s.contains("two")));
    }

    #[test]
    fn tokens_are_sorted_inside_the_code_and_never_include_newlines() {
        let code = "# c\nx = 'a'\n";
        let tokens = highlight("python", code).unwrap();
        let mut end = 0;
        for (r, _) in tokens.iter() {
            assert!(r.start >= end && r.end <= code.len() && !r.is_empty());
            assert!(!code[r.clone()].contains('\n'));
            end = r.end;
        }
    }

    #[test]
    fn languages_have_aliases_and_unknown_ones_give_none() {
        for lang in [
            "rs",
            "Rust",
            "ts",
            "typescript",
            "tsx",
            "jsx",
            "sh",
            "bash",
            "powershell",
            "pwsh",
            "ps1",
            "json",
            "py",
            "html",
            "yml",
            "toml",
            "kotlin",
            "kt",
            "swift",
            "dockerfile",
        ] {
            assert!(knows(lang), "{lang}");
        }
        let t = tokens_of("toml", "name = \"diana\" # c\n");
        assert!(has(&t, "\"diana\"", Token::String), "{t:?}");
        let t = tokens_of("ts", "const n: number = 1;\n");
        assert!(has(&t, "const", Token::Keyword), "{t:?}");
        let t = tokens_of("powershell", "Write-Host \"hello\" # note\n");
        assert!(has(&t, "\"hello\"", Token::String), "{t:?}");
        assert!(has(&t, "# note", Token::Comment), "{t:?}");
        assert!(!knows("brainfuck-2"));
        assert!(highlight("brainfuck-2", "+++").is_none());
        assert!(highlight("rust", "").is_none());
    }

    #[test]
    fn huge_blocks_are_left_plain() {
        let big = "let a = 1;\n".repeat(MAX_LINES + 1);
        assert!(highlight("rust", &big).is_none());
    }

    #[test]
    fn results_are_remembered() {
        let a = highlight("rust", "let a = 1;\n").unwrap();
        let b = highlight("rust", "let a = 1;\n").unwrap();
        assert!(Arc::ptr_eq(&a, &b));
    }

    #[test]
    fn the_language_is_the_first_word_of_the_info_string() {
        assert_eq!(language_of("rust"), Some("rust"));
        assert_eq!(language_of("rust,no_run"), Some("rust"));
        assert_eq!(language_of("python title=\"x\""), Some("python"));
        assert_eq!(language_of("{.js}"), None);
        assert_eq!(language_of(".js"), Some("js"));
        assert_eq!(language_of("  "), None);
    }
}
