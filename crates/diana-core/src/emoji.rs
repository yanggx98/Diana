//! Emoji data for the picker and for note icons. No UI here.
//!
//! A note's icon is the emoji at the start of its file name (`📚 Reading.md`): nothing is added
//! to the Markdown format, and any tool shows it.

use unicode_segmentation::UnicodeSegmentation;

pub use emojis::{Emoji, Group, SkinTone};

/// The variation selector that asks for the emoji look of a character.
const VS16: char = '\u{FE0F}';

/// The picker's heading for a group.
pub fn group_title(group: Group) -> &'static str {
    match group {
        Group::SmileysAndEmotion => "Smileys & Emotion",
        Group::PeopleAndBody => "People & Body",
        Group::AnimalsAndNature => "Animals & Nature",
        Group::FoodAndDrink => "Food & Drink",
        Group::TravelAndPlaces => "Travel & Places",
        Group::Activities => "Activities",
        Group::Objects => "Objects",
        Group::Symbols => "Symbols",
        Group::Flags => "Flags",
    }
}

/// The emoji that `s` is exactly (qualified or not), if it is one.
pub fn get(s: &str) -> Option<&'static Emoji> {
    emojis::get(s)
}

/// Whether the picker lists `emoji` itself (skin tone variants are reached through
/// [`variants`] instead).
fn is_base(emoji: &Emoji) -> bool {
    matches!(emoji.skin_tone(), None | Some(SkinTone::Default))
}

/// Every group with its emojis in Unicode order, without skin tone variants.
pub fn groups() -> Vec<(Group, Vec<&'static Emoji>)> {
    Group::iter()
        .map(|g| (g, g.emojis().filter(|e| is_base(e)).collect()))
        .collect()
}

/// `emoji` and its skin tone variants (just `emoji` when it has none).
pub fn variants(emoji: &'static Emoji) -> Vec<&'static Emoji> {
    match emoji.skin_tones() {
        Some(tones) => tones.collect(),
        None => vec![emoji],
    }
}

/// Emojis whose name or shortcode matches `query`, best matches first: an exact name or shortcode,
/// then a prefix, then a word that starts with it, then any substring. Equal matches stay in
/// Unicode order. A leading `:` is ignored; an empty query matches nothing.
pub fn search(query: &str) -> Vec<&'static Emoji> {
    let query = query.trim().trim_start_matches(':').to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(u8, &'static Emoji)> = emojis::iter()
        .filter(|e| is_base(e))
        .filter_map(|e| score(e, &query).map(|s| (s, e)))
        .collect();
    hits.sort_by_key(|(s, _)| *s); // stable
    hits.into_iter().map(|(_, e)| e).collect()
}

fn score(emoji: &Emoji, query: &str) -> Option<u8> {
    let name = emoji.name().to_lowercase();
    let mut best: Option<u8> = None;
    let mut note = |s: u8| best = Some(best.map_or(s, |b| b.min(s)));
    for text in std::iter::once(name.as_str()).chain(emoji.shortcodes()) {
        if text == query {
            note(0);
        } else if text.starts_with(query) {
            note(1);
        } else if text
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w.starts_with(query))
        {
            note(2);
        } else if text.contains(query) {
            note(3);
        }
    }
    best
}

/// Splits a note title into its icon and the rest: `"📚 Reading"` gives `(Some("📚"), "Reading")`.
///
/// The title must start with one emoji followed by whitespace and more text; anything else, such as
/// `"🎉"` alone or `"2024 plan"`, has no icon. Characters that are only emoji when followed by
/// U+FE0F (`©`, `™`, arrows) count only with it, so `"© 2024"` has no icon.
pub fn split_icon(title: &str) -> (Option<&str>, &str) {
    let Some(first) = title.graphemes(true).next() else {
        return (None, title);
    };
    let wants_emoji_look =
        first.contains(VS16) || first.chars().next().is_some_and(|c| c >= '\u{2300}');
    if !wants_emoji_look || emojis::get(first).is_none() {
        return (None, title);
    }
    let rest = &title[first.len()..];
    let mut chars = rest.chars();
    match chars.next() {
        Some(c) if c.is_whitespace() && !chars.as_str().trim().is_empty() => {
            (Some(first), chars.as_str().trim_start())
        }
        _ => (None, title),
    }
}

/// The title with `icon` as its icon: an existing icon is replaced, `None` removes it.
pub fn with_icon(title: &str, icon: Option<&str>) -> String {
    let (_, rest) = split_icon(title);
    match icon {
        Some(icon) if rest.is_empty() => icon.to_owned(),
        Some(icon) => format!("{icon} {rest}"),
        None => rest.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_cover_all_emojis_without_skin_tone_variants() {
        let groups = groups();
        assert_eq!(groups.len(), 9);
        assert!(groups.iter().all(|(_, list)| !list.is_empty()));
        let all: Vec<_> = groups.iter().flat_map(|(_, l)| l.iter()).collect();
        assert!(all.iter().any(|e| e.as_str() == "😀"));
        assert!(all.iter().any(|e| e.as_str() == "👍"));
        assert!(
            !all.iter().any(|e| e.as_str() == "👍🏽"),
            "variants are not listed"
        );
    }

    #[test]
    fn variants_include_the_emoji_itself() {
        let thumbs = emojis::get("👍").unwrap();
        let list = variants(thumbs);
        assert!(list.len() >= 6);
        assert!(list.iter().any(|e| e.as_str() == "👍🏽"));
        let cool = emojis::get("😎").unwrap();
        assert_eq!(variants(cool), vec![cool]);
    }

    #[test]
    fn search_ranks_exact_then_prefix_then_substring() {
        let found: Vec<_> = search("smile").iter().map(|e| e.as_str()).collect();
        assert!(!found.is_empty());
        let rocket = search(":rocket");
        assert_eq!(rocket[0].as_str(), "🚀");
        assert!(search("  ").is_empty() && search(":").is_empty());
        assert!(search("zzzzqq").is_empty());
        // case does not matter
        assert_eq!(search("ROCKET")[0].as_str(), "🚀");
        // a word inside the name is found
        assert!(search("face").iter().any(|e| e.as_str() == "😀"));
    }

    #[test]
    fn search_lists_exact_matches_first() {
        let hits = search("heart");
        let pos = |s: &str| hits.iter().position(|e| e.as_str() == s).unwrap();
        // "red heart" has the shortcode `heart`; names that only contain the word come later
        assert!(pos("❤\u{FE0F}") < pos("💔"));
    }

    #[test]
    fn splits_a_leading_emoji_icon() {
        assert_eq!(split_icon("📚 Reading"), (Some("📚"), "Reading"));
        assert_eq!(split_icon("📚  two spaces"), (Some("📚"), "two spaces"));
        // ZWJ sequences, skin tones, flags and keycaps are one icon each
        assert_eq!(split_icon("👨‍👩‍👧 Family"), (Some("👨‍👩‍👧"), "Family"));
        assert_eq!(split_icon("👍🏽 Ok"), (Some("👍🏽"), "Ok"));
        assert_eq!(split_icon("🇨🇳 China"), (Some("🇨🇳"), "China"));
        assert_eq!(split_icon("1️⃣ First"), (Some("1️⃣"), "First"));
        assert_eq!(split_icon("❤️ Love"), (Some("❤️"), "Love"));
    }

    #[test]
    fn titles_without_an_icon_are_left_alone() {
        for title in [
            "Reading",
            "",
            "🎉",
            "🎉 ",
            "📚Reading",
            "2024 plan",
            "1 abc",
            "© 2024",
            "™ Brand",
            "Notes 📚",
            "报告 📚",
        ] {
            assert_eq!(split_icon(title), (None, title), "{title:?}");
        }
    }

    #[test]
    fn with_icon_sets_replaces_and_removes() {
        assert_eq!(with_icon("Reading", Some("📚")), "📚 Reading");
        assert_eq!(with_icon("📖 Reading", Some("📚")), "📚 Reading");
        assert_eq!(with_icon("📚 Reading", None), "Reading");
        assert_eq!(with_icon("Reading", None), "Reading");
        // a title that is only an emoji keeps it as the text
        assert_eq!(with_icon("🎉", Some("📚")), "📚 🎉");
        assert_eq!(with_icon("🎉", None), "🎉");
        assert_eq!(with_icon("", Some("📚")), "📚");
    }
}
