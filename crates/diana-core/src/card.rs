//! Link card (` ```card ` fenced code block) parsing, formatting, HTML metadata extraction, and
//! SSRF URL/IP validation. UI-free and network-free so all logic is unit-testable headlessly.

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    ops::Range,
};

use sha2::{Digest as _, Sha256};

use crate::{
    FormatEdit, Selection,
    block_edit::{Block, BlockKind, block_at},
    markdown::{Span, SpanKind},
};

/// Visual layout styles for a rendered link card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CardStyle {
    /// Horizontal card: text left, optional thumbnail right.
    #[default]
    Classic,
    /// Single-row compact bookmark: favicon + title left, host right.
    Compact,
    /// Large top banner image with title/description/host below.
    Banner,
    /// Square left thumbnail + soft card with text on the right.
    Media,
    /// Minimal borderless left accent bar that blends into prose.
    Minimal,
}

impl CardStyle {
    pub const ALL: &'static [Self] = &[
        Self::Classic,
        Self::Compact,
        Self::Banner,
        Self::Media,
        Self::Minimal,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Compact => "compact",
            Self::Banner => "banner",
            Self::Media => "media",
            Self::Minimal => "minimal",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        let trimmed = id.trim();
        Self::ALL
            .iter()
            .copied()
            .find(|s| s.id().eq_ignore_ascii_case(trimmed))
    }
}

/// Parsed fields of a ` ```card ` block.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CardData {
    pub url: String,
    pub title: Option<String>,
    pub desc: Option<String>,
    pub image: Option<String>,
    pub favicon: Option<String>,
    pub style: Option<CardStyle>,
}

impl CardData {
    /// Returns the host (without scheme, path, or query) for display, falling back to the URL.
    pub fn host(&self) -> String {
        extract_host(&self.url).unwrap_or_else(|| self.url.clone())
    }

    /// The best human-readable title: explicit `title`, else host, else full URL.
    pub fn display_title(&self) -> String {
        if let Some(t) = self
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return t.to_owned();
        }
        self.host()
    }

    /// Whether the card URL is an external `http://` or `https://` address.
    pub fn is_http(&self) -> bool {
        is_http_url(&self.url)
    }

    /// True when the card has a valid HTTP(S) URL but is still missing a title.
    pub fn needs_metadata(&self) -> bool {
        self.is_http()
            && self
                .title
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty)
    }
}

/// A top-level closed ` ```card ` (or ` ```bookmark `) fenced block in the note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardBlock {
    /// Full byte range of the fenced block in the document.
    pub range: Range<usize>,
    /// Byte range of the body between the opening fence newline and the closing fence.
    pub body_range: Range<usize>,
    pub data: CardData,
}

/// Metadata extracted from a fetched HTML page's `<head>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageMetadata {
    pub title: Option<String>,
    pub desc: Option<String>,
    pub image: Option<String>,
    pub favicon: Option<String>,
}

/// Extracts a [`CardBlock`] from a parsed `CodeBlock` span when it is a closed ` ```card ` or
/// ` ```bookmark ` fence (top-level or nested inside a list item) containing a valid `url:` field.
pub fn extract(text: &str, span: &Span, blocks: &[Block]) -> Option<CardBlock> {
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
    if !language.eq_ignore_ascii_case("card") && !language.eq_ignore_ascii_case("bookmark") {
        return None;
    }
    let closing = text.get(close.range.clone())?.trim();
    let open_len = opening.bytes().take_while(|&b| b == fence as u8).count();
    if closing.len() < open_len || !closing.chars().all(|c| c == fence) {
        return None;
    }
    let body_start = open.range.end.checked_add(1)?;
    let body_end = close.range.start;
    if body_start > body_end {
        return None;
    }
    let body = text.get(body_start..body_end)?;
    let data = parse_body(body)?;
    Some(CardBlock {
        range: span.range.clone(),
        body_range: body_start..body_end,
        data,
    })
}

/// Parses `key: value` lines from a card fence body. Requires a non-empty `url` with a scheme
/// (currently `http://` or `https://`). Unknown keys and blank lines are ignored.
pub fn parse_body(body: &str) -> Option<CardData> {
    let mut url: Option<String> = None;
    let mut title: Option<String> = None;
    let mut desc: Option<String> = None;
    let mut image: Option<String> = None;
    let mut favicon: Option<String> = None;
    let mut style: Option<CardStyle> = None;

    for raw_line in body.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = unquote(v.trim());
        if val.is_empty() {
            continue;
        }
        if key.eq_ignore_ascii_case("url") {
            url = Some(val);
        } else if key.eq_ignore_ascii_case("title") {
            title = Some(val);
        } else if key.eq_ignore_ascii_case("desc") || key.eq_ignore_ascii_case("description") {
            desc = Some(val);
        } else if key.eq_ignore_ascii_case("image") {
            image = Some(val);
        } else if key.eq_ignore_ascii_case("favicon") || key.eq_ignore_ascii_case("icon") {
            favicon = Some(val);
        } else if key.eq_ignore_ascii_case("style") {
            style = CardStyle::from_id(&val);
        }
    }

    let url = url?;
    if !is_http_url(&url) {
        return None;
    }
    Some(CardData {
        url,
        title,
        desc,
        image,
        favicon,
        style,
    })
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        return s[1..s.len() - 1].trim().to_owned();
    }
    s.to_owned()
}

/// Formats a [`CardData`] into a canonical ` ```card ` fenced block.
pub fn format_card(data: &CardData) -> String {
    let mut out = String::from("```card\n");
    out.push_str("url: ");
    out.push_str(&sanitize_line(&data.url));
    out.push('\n');
    if let Some(t) = data
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.push_str("title: ");
        out.push_str(&sanitize_line(t));
        out.push('\n');
    }
    if let Some(d) = data
        .desc
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.push_str("desc: ");
        out.push_str(&sanitize_line(d));
        out.push('\n');
    }
    if let Some(img) = data
        .image
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.push_str("image: ");
        out.push_str(&sanitize_line(img));
        out.push('\n');
    }
    if let Some(fav) = data
        .favicon
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.push_str("favicon: ");
        out.push_str(&sanitize_line(fav));
        out.push('\n');
    }
    if let Some(style) = data.style {
        out.push_str("style: ");
        out.push_str(style.id());
        out.push('\n');
    }
    out.push_str("```");
    out
}

fn sanitize_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn block_indent<'a>(text: &'a str, block: &CardBlock) -> &'a str {
    let open = &text[block.range.clone()];
    let ws_len = open
        .bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    &open[..ws_len]
}

/// Builds a [`FormatEdit`] that sets or clears (`None`) the `style:` line inside `block`,
/// preserving every other line (including unknown keys and comments) verbatim.
pub fn set_style_edit(text: &str, block: &CardBlock, style: Option<CardStyle>) -> FormatEdit {
    let indent = block_indent(text, block);
    let body = &text[block.body_range.clone()];
    let mut lines: Vec<String> = body.lines().map(ToOwned::to_owned).collect();
    let mut found = false;
    lines.retain_mut(|line| {
        if let Some((k, _)) = line.trim().split_once(':')
            && k.trim().eq_ignore_ascii_case("style")
        {
            found = true;
            if let Some(st) = style {
                *line = format!("{indent}style: {}", st.id());
                true
            } else {
                false
            }
        } else {
            true
        }
    });
    if !found && let Some(st) = style {
        lines.push(format!("{indent}style: {}", st.id()));
    }
    let mut replacement = lines.join("\n");
    if !replacement.is_empty() {
        replacement.push('\n');
    }
    let caret = block.range.start;
    FormatEdit {
        range: block.body_range.clone(),
        replacement,
        selection: Selection::caret(caret),
    }
}

/// Builds a [`FormatEdit`] merging fetched [`PageMetadata`] into `block`.
/// When `overwrite` is `false`, existing non-empty fields in the note are preserved.
/// Returns `None` if nothing would change.
pub fn apply_metadata_edit(
    text: &str,
    block: &CardBlock,
    meta: &PageMetadata,
    overwrite: bool,
) -> Option<FormatEdit> {
    let indent = block_indent(text, block);
    let body = &text[block.body_range.clone()];
    let mut lines: Vec<String> = body.lines().map(ToOwned::to_owned).collect();
    let mut changed = false;

    let mut apply_field = |aliases: &[&str], canonical: &str, new_val: Option<&str>| {
        let Some(val) = new_val.map(str::trim).filter(|s| !s.is_empty()) else {
            return;
        };
        let clean = sanitize_line(val);
        if clean.is_empty() {
            return;
        }
        if let Some(existing) = lines.iter_mut().find(|line| {
            line.trim()
                .split_once(':')
                .is_some_and(|(k, _)| aliases.iter().any(|a| k.trim().eq_ignore_ascii_case(a)))
        }) {
            let cur_val = existing
                .split_once(':')
                .map(|(_, v)| unquote(v))
                .unwrap_or_default();
            if overwrite || cur_val.is_empty() {
                let updated = format!("{indent}{canonical}: {clean}");
                if *existing != updated {
                    *existing = updated;
                    changed = true;
                }
            }
        } else {
            // Insert before `style:` if present so `style:` stays neatly at the bottom.
            let pos = lines
                .iter()
                .position(|line| {
                    line.trim()
                        .split_once(':')
                        .is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case("style"))
                })
                .unwrap_or(lines.len());
            lines.insert(pos, format!("{indent}{canonical}: {clean}"));
            changed = true;
        }
    };

    apply_field(&["title"], "title", meta.title.as_deref());
    apply_field(&["desc", "description"], "desc", meta.desc.as_deref());
    apply_field(&["image"], "image", meta.image.as_deref());
    apply_field(&["favicon", "icon"], "favicon", meta.favicon.as_deref());

    if !changed {
        return None;
    }

    let mut replacement = lines.join("\n");
    if !replacement.is_empty() {
        replacement.push('\n');
    }
    let caret = block.range.start;
    Some(FormatEdit {
        range: block.body_range.clone(),
        replacement,
        selection: Selection::caret(caret),
    })
}

/// Converts a card block back into a standard inline Markdown link `[title](url)`.
pub fn to_plain_link_edit(block: &CardBlock) -> FormatEdit {
    let title = block
        .data
        .display_title()
        .replace('[', "\\[")
        .replace(']', "\\]");
    let replacement = format!("[{title}]({})", block.data.url);
    let end = block.range.start + replacement.len();
    FormatEdit {
        range: block.range.clone(),
        replacement,
        selection: Selection::caret(end),
    }
}

/// True for `http://` and `https://` URLs with a non-empty host.
pub fn is_http_url(url: &str) -> bool {
    extract_host(url).is_some()
}

/// Extracts the host portion of an `http://` or `https://` URL (without port).
pub fn extract_host(url: &str) -> Option<String> {
    let rest = url
        .trim()
        .strip_prefix("https://")
        .or_else(|| url.trim().strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    if host_port.is_empty() {
        return None;
    }
    let host = if let Some(bracketed) = host_port.strip_prefix('[') {
        let end = bracketed.find(']')?;
        &bracketed[..end]
    } else {
        host_port.split(':').next()?
    };
    if host.is_empty() || host.chars().any(char::is_whitespace) {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

/// Extracts `scheme://authority` from an `http://` or `https://` URL.
pub fn extract_origin(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        ("https://", r)
    } else {
        let r = trimmed.strip_prefix("http://")?;
        ("http://", r)
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() {
        return None;
    }
    Some(format!("{scheme}{authority}"))
}

/// Checks whether a URL is a syntactically valid external HTTP(S) URL whose host is not an obvious
/// local/private hostname (such as `localhost`, `*.local`, or a private IP literal).
/// Callers must still resolve DNS and verify every returned [`IpAddr`] with [`is_public_ip`].
pub fn is_safe_http_url(url: &str) -> bool {
    let Some(host) = extract_host(url) else {
        return false;
    };
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return false;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return is_public_ip(ip);
    }
    true
}

/// Returns `true` only for globally routable unicast IP addresses (blocks loopback, private LAN,
/// link-local, CGNAT, multicast, unspecified, documentation, and IPv4-mapped private IPv6).
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    if ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
    {
        return false;
    }
    // 0.0.0.0/8 ("this network")
    if a == 0 {
        return false;
    }
    // 100.64.0.0/10 (Carrier-grade NAT / Tailscale)
    if a == 100 && (64..=127).contains(&b) {
        return false;
    }
    // 192.0.0.0/24 (IETF protocol assignments)
    if a == 192 && b == 0 && c == 0 {
        return false;
    }
    // 198.18.0.0/15 (benchmarking)
    if a == 198 && (b == 18 || b == 19) {
        return false;
    }
    // 240.0.0.0/4 (reserved)
    if a >= 240 {
        return false;
    }
    true
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_ipv4(v4);
    }
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    let seg0 = ip.segments()[0];
    // fc00::/7 (Unique local address)
    if (seg0 & 0xfe00) == 0xfc00 {
        return false;
    }
    // fe80::/10 (Link-local unicast)
    if (seg0 & 0xffc0) == 0xfe80 {
        return false;
    }
    // 2001:db8::/32 (Documentation)
    if seg0 == 0x2001 && ip.segments()[1] == 0x0db8 {
        return false;
    }
    true
}

/// Returns a stable 32-char lowercase hex hash for caching a URL's image on disk.
pub fn cache_key(url: &str) -> String {
    let digest = Sha256::digest(url.trim().as_bytes());
    let mut out = String::with_capacity(32);
    for b in &digest[..16] {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Resolves a relative or protocol-relative URL against `base_url` (an `http(s)://` URL).
pub fn resolve_url(base_url: &str, href: &str) -> Option<String> {
    let href = href.trim();
    if href.is_empty() || href.starts_with("data:") || href.starts_with("javascript:") {
        return None;
    }
    if href.starts_with("http://") || href.starts_with("https://") {
        return Some(href.to_owned());
    }
    let origin = extract_origin(base_url)?;
    if href.starts_with("//") {
        let scheme = if base_url.trim().starts_with("http://") {
            "http:"
        } else {
            "https:"
        };
        return Some(format!("{scheme}{href}"));
    }
    if href.starts_with('/') {
        return Some(format!("{origin}{href}"));
    }
    // Relative to base path directory.
    let base_no_qf = base_url.trim().split(['?', '#']).next()?;
    let after_origin = base_no_qf.strip_prefix(&origin).unwrap_or("");
    let dir = match after_origin.rfind('/') {
        Some(idx) => &after_origin[..=idx],
        None => "/",
    };
    Some(format!("{origin}{dir}{href}"))
}

/// Extracts Open Graph / Twitter Card / standard HTML metadata from an HTML document.
/// Only scans up to `</head>` (or the entire slice when no `</head>` is present).
pub fn parse_html_metadata(html: &str, base_url: &str) -> PageMetadata {
    let head = slice_head(html);
    let mut og_title: Option<String> = None;
    let mut tw_title: Option<String> = None;
    let mut html_title: Option<String> = None;
    let mut og_desc: Option<String> = None;
    let mut tw_desc: Option<String> = None;
    let mut meta_desc: Option<String> = None;
    let mut og_image: Option<String> = None;
    let mut tw_image: Option<String> = None;
    let mut icon_href: Option<String> = None;

    let bytes = head.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let Some(rel_lt) = head[i..].find('<') else {
            break;
        };
        let tag_start = i + rel_lt;
        // Skip HTML comments `<!-- ... -->`.
        if head[tag_start..].starts_with("<!--") {
            if let Some(end) = head[tag_start + 4..].find("-->") {
                i = tag_start + 4 + end + 3;
                continue;
            } else {
                break;
            }
        }
        let Some(tag_end) = find_tag_end(head, tag_start) else {
            break;
        };
        let tag_inner = &head[tag_start + 1..tag_end];
        let trimmed = tag_inner.trim_start();
        let name_end = trimmed
            .find(|c: char| c.is_whitespace() || c == '/')
            .unwrap_or(trimmed.len());
        let tag_name = &trimmed[..name_end];
        let attr_str = &trimmed[name_end..];

        if tag_name.eq_ignore_ascii_case("title") && html_title.is_none() {
            if let Some(close_rel) = find_ascii_ci(&head[tag_end + 1..], "</title") {
                let raw = &head[tag_end + 1..tag_end + 1 + close_rel];
                let cleaned = clean_text(&decode_html_entities(raw), 200);
                if !cleaned.is_empty() {
                    html_title = Some(cleaned);
                }
            }
        } else if tag_name.eq_ignore_ascii_case("meta") {
            let attrs = parse_attrs(attr_str);
            if let Some(content) = get_attr(&attrs, "content") {
                let prop = get_attr(&attrs, "property");
                let name = get_attr(&attrs, "name");
                let key = prop.or(name).unwrap_or("");
                if key.eq_ignore_ascii_case("og:title") && og_title.is_none() {
                    let v = clean_text(&decode_html_entities(content), 200);
                    if !v.is_empty() {
                        og_title = Some(v);
                    }
                } else if key.eq_ignore_ascii_case("twitter:title") && tw_title.is_none() {
                    let v = clean_text(&decode_html_entities(content), 200);
                    if !v.is_empty() {
                        tw_title = Some(v);
                    }
                } else if key.eq_ignore_ascii_case("og:description") && og_desc.is_none() {
                    let v = clean_text(&decode_html_entities(content), 400);
                    if !v.is_empty() {
                        og_desc = Some(v);
                    }
                } else if key.eq_ignore_ascii_case("twitter:description") && tw_desc.is_none() {
                    let v = clean_text(&decode_html_entities(content), 400);
                    if !v.is_empty() {
                        tw_desc = Some(v);
                    }
                } else if key.eq_ignore_ascii_case("description") && meta_desc.is_none() {
                    let v = clean_text(&decode_html_entities(content), 400);
                    if !v.is_empty() {
                        meta_desc = Some(v);
                    }
                } else if (key.eq_ignore_ascii_case("og:image")
                    || key.eq_ignore_ascii_case("og:image:secure_url"))
                    && og_image.is_none()
                {
                    let decoded = decode_html_entities(content);
                    if let Some(resolved) = resolve_url(base_url, &decoded) {
                        og_image = Some(resolved);
                    }
                } else if key.eq_ignore_ascii_case("twitter:image") && tw_image.is_none() {
                    let decoded = decode_html_entities(content);
                    if let Some(resolved) = resolve_url(base_url, &decoded) {
                        tw_image = Some(resolved);
                    }
                }
            }
        } else if tag_name.eq_ignore_ascii_case("link") && icon_href.is_none() {
            let attrs = parse_attrs(attr_str);
            if let (Some(rel), Some(href)) = (get_attr(&attrs, "rel"), get_attr(&attrs, "href")) {
                let is_icon = rel.split_whitespace().any(|tok| {
                    tok.eq_ignore_ascii_case("icon") || tok.eq_ignore_ascii_case("apple-touch-icon")
                });
                if is_icon {
                    let decoded = decode_html_entities(href);
                    if let Some(resolved) = resolve_url(base_url, &decoded) {
                        icon_href = Some(resolved);
                    }
                }
            }
        }

        i = tag_end + 1;
    }

    let favicon =
        icon_href.or_else(|| extract_origin(base_url).map(|o| format!("{o}/favicon.ico")));

    PageMetadata {
        title: og_title.or(tw_title).or(html_title),
        desc: og_desc.or(tw_desc).or(meta_desc),
        image: og_image.or(tw_image),
        favicon,
    }
}

fn slice_head(html: &str) -> &str {
    if let Some(pos) = find_ascii_ci(html, "</head>") {
        &html[..pos]
    } else {
        html
    }
}

fn find_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return None;
    }
    h.windows(n.len()).position(|w| w.eq_ignore_ascii_case(n))
}

fn find_tag_end(s: &str, start: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = start + 1;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn parse_attrs(s: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = &s[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let val = if bytes[i] == b'"' || bytes[i] == b'\'' {
                let q = bytes[i];
                i += 1;
                let v_start = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let v = &s[v_start..i];
                if i < bytes.len() {
                    i += 1;
                }
                v
            } else {
                let v_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
                    i += 1;
                }
                &s[v_start..i]
            };
            if !name.is_empty() {
                out.push((name, val));
            }
        }
    }
    out
}

fn get_attr<'a>(attrs: &[(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| *v)
}

fn clean_text(s: &str, max_chars: usize) -> String {
    let collapsed = sanitize_line(s);
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        let mut out: String = collapsed
            .chars()
            .take(max_chars.saturating_sub(1))
            .collect();
        out.push('…');
        out
    }
}

/// Decodes common HTML named and numeric character entities.
pub fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';').filter(|&p| p <= 12) {
            let entity = &after[..semi];
            if let Some(ch) = decode_entity(entity) {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        "mdash" => Some('—'),
        "ndash" => Some('–'),
        "hellip" => Some('…'),
        "copy" => Some('©'),
        _ => {
            let num = entity.strip_prefix('#')?;
            let code = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                num.parse::<u32>().ok()?
            };
            char::from_u32(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{block_edit, markdown};

    #[test]
    fn extract_parses_valid_card_block() {
        let text = "Intro\n\n```card\nurl: https://www.gpui.rs\ntitle: GPUI\ndesc: Fast UI\nstyle: banner\n```\n";
        let spans = markdown::parse(text);
        let blocks = block_edit::blocks(text, &spans);
        let card = spans
            .iter()
            .find_map(|s| extract(text, s, &blocks))
            .expect("card extracted");
        assert_eq!(card.data.url, "https://www.gpui.rs");
        assert_eq!(card.data.title.as_deref(), Some("GPUI"));
        assert_eq!(card.data.desc.as_deref(), Some("Fast UI"));
        assert_eq!(card.data.style, Some(CardStyle::Banner));
        assert_eq!(card.data.host(), "www.gpui.rs");
    }

    #[test]
    fn extract_rejects_missing_or_non_http_url() {
        let text = "```card\ntitle: No URL\n```\n\n```card\nurl: file:///etc/passwd\n```\n";
        let spans = markdown::parse(text);
        let blocks = block_edit::blocks(text, &spans);
        assert!(spans.iter().all(|s| extract(text, s, &blocks).is_none()));
    }

    #[test]
    fn set_style_edit_preserves_unknown_keys() {
        let text = "```card\nurl: https://example.com\ncustom: keep-me\n```\n";
        let spans = markdown::parse(text);
        let blocks = block_edit::blocks(text, &spans);
        let card = spans
            .iter()
            .find_map(|s| extract(text, s, &blocks))
            .unwrap();
        let edit = set_style_edit(text, &card, Some(CardStyle::Compact));
        let mut next = text.to_owned();
        next.replace_range(edit.range, &edit.replacement);
        assert!(next.contains("custom: keep-me"));
        assert!(next.contains("style: compact"));

        // Clearing style removes only the style line.
        let spans2 = markdown::parse(&next);
        let blocks2 = block_edit::blocks(&next, &spans2);
        let card2 = spans2
            .iter()
            .find_map(|s| extract(&next, s, &blocks2))
            .unwrap();
        let edit2 = set_style_edit(&next, &card2, None);
        let mut cleared = next.clone();
        cleared.replace_range(edit2.range, &edit2.replacement);
        assert_eq!(cleared, text);
    }

    #[test]
    fn apply_metadata_respects_overwrite_flag() {
        let text = "```card\nurl: https://example.com\ntitle: Hand Edited\nstyle: minimal\n```\n";
        let spans = markdown::parse(text);
        let blocks = block_edit::blocks(text, &spans);
        let card = spans
            .iter()
            .find_map(|s| extract(text, s, &blocks))
            .unwrap();
        let meta = PageMetadata {
            title: Some("Fetched Title".into()),
            desc: Some("Fetched Desc".into()),
            image: Some("https://example.com/og.png".into()),
            favicon: Some("https://example.com/favicon.ico".into()),
        };
        let edit = apply_metadata_edit(text, &card, &meta, false).unwrap();
        let mut merged = text.to_owned();
        merged.replace_range(edit.range, &edit.replacement);
        assert!(merged.contains("title: Hand Edited"));
        assert!(merged.contains("desc: Fetched Desc"));
        assert!(merged.contains("image: https://example.com/og.png"));
        assert!(merged.ends_with("style: minimal\n```\n"));
    }

    #[test]
    fn parse_html_metadata_reads_og_and_resolves_relative_urls() {
        let html = r#"<!doctype html>
        <html><head>
          <title>Fallback &amp; Title</title>
          <meta property="og:title" content="GPUI &mdash; Rust UI">
          <meta name="description" content="Fallback desc">
          <meta property="og:description" content="Fast &amp; productive">
          <meta property="og:image" content="/assets/og.png">
          <link rel="shortcut icon" href="icon.png">
        </head><body><title>Ignored</title></body></html>"#;
        let meta = parse_html_metadata(html, "https://www.gpui.rs/docs/intro");
        assert_eq!(meta.title.as_deref(), Some("GPUI — Rust UI"));
        assert_eq!(meta.desc.as_deref(), Some("Fast & productive"));
        assert_eq!(
            meta.image.as_deref(),
            Some("https://www.gpui.rs/assets/og.png")
        );
        assert_eq!(
            meta.favicon.as_deref(),
            Some("https://www.gpui.rs/docs/icon.png")
        );
    }

    #[test]
    fn ssrf_blocks_private_and_loopback_addresses() {
        assert!(!is_safe_http_url("http://localhost:8080/a"));
        assert!(!is_safe_http_url("http://127.0.0.1/secret"));
        assert!(!is_safe_http_url("http://192.168.1.1/admin"));
        assert!(!is_safe_http_url("http://169.254.169.254/latest/meta-data"));
        assert!(!is_safe_http_url("http://[::1]/"));
        assert!(!is_safe_http_url("ftp://example.com/a"));
        assert!(is_safe_http_url("https://www.gpui.rs/"));
        assert!(!is_public_ip("10.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("100.64.0.1".parse().unwrap()));
        assert!(!is_public_ip("fc00::1".parse().unwrap()));
        assert!(!is_public_ip("::ffff:127.0.0.1".parse().unwrap()));
        assert!(is_public_ip("93.184.216.34".parse().unwrap()));
    }
}
