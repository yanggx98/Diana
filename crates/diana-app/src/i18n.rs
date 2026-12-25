use std::{
    collections::BTreeMap,
    fmt::{Display, Write as _},
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{App, AppContext as _, Context, Entity, Global, Window};
use gpui_kit::component::{self, input::InputState};

use crate::config::{self, Config};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    System,
    English,
    Chinese,
}

impl Global for Language {}

impl Language {
    pub const ALL: [Self; 3] = [Self::System, Self::English, Self::Chinese];

    pub fn code(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::English => "en",
            Self::Chinese => "zh-CN",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => tr("follow_system"),
            Self::English => "English",
            Self::Chinese => "简体中文",
        }
    }

    fn from_config(code: Option<&str>) -> Self {
        match code {
            Some("en") => Self::English,
            Some("zh-CN") => Self::Chinese,
            _ => Self::System,
        }
    }

    fn uses_chinese(self, system: Option<&str>) -> bool {
        match self {
            Self::Chinese => true,
            Self::English => false,
            Self::System => system.is_some_and(|locale| {
                let normalized = locale.to_ascii_lowercase().replace('_', "-");
                let mut parts = normalized.split(['-', '.', '@']);
                parts.next() == Some("zh")
                    && !parts.any(|part| matches!(part, "hant" | "tw" | "hk" | "mo"))
            }),
        }
    }
}

static CHINESE: AtomicBool = AtomicBool::new(false);

type Catalog = BTreeMap<String, String>;
static EN: LazyLock<Catalog> = LazyLock::new(|| {
    toml::from_str(include_str!("../locales/en.toml")).expect("valid English translations")
});
static ZH: LazyLock<Catalog> = LazyLock::new(|| {
    toml::from_str(include_str!("../locales/zh-CN.toml")).expect("valid Chinese translations")
});

pub fn init(cx: &mut App) {
    apply(
        Language::from_config(Config::load().language.as_deref()),
        cx,
    );
}

pub fn selected(cx: &App) -> Language {
    cx.try_global::<Language>().copied().unwrap_or_default()
}

pub fn select(language: Language, cx: &mut App) -> std::io::Result<()> {
    let result = config::default_path().map_or(Ok(()), |path| {
        let mut config = Config::load_from(&path);
        config.language = Some(language.code().into());
        config.save_to(&path)
    });
    apply(language, cx);
    cx.refresh_windows();
    result
}

fn apply(language: Language, cx: &mut App) {
    let system = sys_locale::get_locale();
    let chinese = language.uses_chinese(system.as_deref());
    CHINESE.store(chinese, Ordering::Relaxed);
    component::set_locale(if chinese { "zh-CN" } else { "en" });
    cx.set_global(language);
}

pub fn tr(key: &str) -> &str {
    translation(key).unwrap_or(key)
}

/// Whether the active UI locale is Simplified Chinese.
pub fn is_chinese() -> bool {
    CHINESE.load(Ordering::Relaxed)
}

pub fn translation(key: &str) -> Option<&'static str> {
    if CHINESE.load(Ordering::Relaxed)
        && let Some(text) = ZH.get(key)
    {
        return Some(text);
    }
    EN.get(key).map(String::as_str)
}

/// Substitutes named values in one pass so paths and other user text remain literal.
pub fn message(key: &str, args: &[(&str, &dyn Display)]) -> String {
    interpolate(tr(key), args)
}

fn interpolate(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut text = String::new();
    let mut rest = template;
    while let Some((prefix, after_open)) = rest.split_once('{') {
        let Some((name, after_close)) = after_open.split_once('}') else {
            break;
        };
        text.push_str(prefix);
        if let Some((_, value)) = args.iter().find(|(arg, _)| *arg == name) {
            let _ = write!(text, "{value}");
        } else {
            let _ = write!(text, "{{{name}}}");
        }
        rest = after_close;
    }
    text.push_str(rest);
    text
}

pub fn input<T: 'static>(
    key: &'static str,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr(key)));
    let weak = input.downgrade();
    cx.observe_global_in::<Language>(window, move |_, window, cx| {
        let _ = weak.update(cx, |input, cx| input.set_placeholder(tr(key), window, cx));
    })
    .detach();
    input
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogs_agree_on_keys_and_placeholders() {
        fn placeholders(text: &str) -> Vec<&str> {
            let mut keys: Vec<_> = text
                .split('{')
                .skip(1)
                .map(|part| part.split_once('}').unwrap().0)
                .collect();
            keys.sort_unstable();
            keys
        }

        assert!(EN.keys().eq(ZH.keys()));
        for (key, text) in EN.iter() {
            assert_eq!(placeholders(text), placeholders(&ZH[key]), "{key}");
        }
        for command in diana_core::slash::commands() {
            assert_eq!(EN[&format!("slash.{}", command.id)], command.title);
        }
        assert_eq!(
            interpolate(&ZH["trash_note_question"], &[("name", &"Draft {name}")]),
            "将“Draft {name}”移到回收站？"
        );
    }

    #[test]
    fn system_language_falls_back_to_english() {
        assert!(Language::System.uses_chinese(Some("zh_CN.UTF-8")));
        assert!(Language::System.uses_chinese(Some("zh-Hans-CN")));
        assert!(!Language::System.uses_chinese(Some("zh-Hant-TW")));
        assert!(!Language::System.uses_chinese(Some("fr-FR")));
        assert!(!Language::System.uses_chinese(None));
        assert!(!Language::English.uses_chinese(Some("zh-CN")));
        assert!(Language::Chinese.uses_chinese(Some("en-US")));
        assert_eq!(Language::from_config(Some("unknown")), Language::System);
    }
}
