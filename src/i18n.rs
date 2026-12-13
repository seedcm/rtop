//! Tiny bilingual support (Chinese / English) without gettext.
//!
//! The language is resolved once from the CLI, config or `LANG`, then passed
//! explicitly to renderers. Strings are looked up with [`tr`], which keeps the
//! translation next to the call site and makes missing translations obvious.

use serde::{Deserialize, Serialize};

/// Supported display languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Zh,
    En,
}

impl Default for Lang {
    fn default() -> Self {
        Self::Zh
    }
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::En => "en",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Lang::Zh => "中文",
            Lang::En => "English",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Lang::Zh => Lang::En,
            Lang::En => Lang::Zh,
        }
    }

    /// Parse `zh`, `cn`, `chinese`, `中文`, `en`, `english`.
    pub fn parse(input: &str) -> Option<Self> {
        match input.trim().to_lowercase().as_str() {
            "zh" | "cn" | "chs" | "chinese" | "中文" | "简体中文" => Some(Lang::Zh),
            "en" | "eng" | "english" | "英文" => Some(Lang::En),
            _ => None,
        }
    }

    /// `auto` resolves from `RTOP_LANG` / `LANGUAGE` / `LC_ALL` / `LANG`.
    pub fn resolve(setting: &str) -> Self {
        let setting = setting.trim().to_lowercase();
        if setting != "auto" && !setting.is_empty() {
            if let Some(lang) = Self::parse(&setting) {
                return lang;
            }
        }
        if let Ok(value) = std::env::var("RTOP_LANG") {
            if let Some(lang) = Self::parse(&value) {
                return lang;
            }
        }
        for key in ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"] {
            let Ok(value) = std::env::var(key) else {
                continue;
            };
            let value = value.to_lowercase();
            if value.contains("zh") || value.contains("chinese") {
                return Self::Zh;
            }
            if !value.trim().is_empty() && !value.contains("posix") && !value.contains('c') {
                return Lang::En;
            }
        }
        Lang::Zh
    }
}

/// Pick the string for the active language.
pub fn tr(lang: Lang, zh: &'static str, en: &'static str) -> &'static str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

/// Localise a boolean as 是/否 or yes/no.
pub fn yes_no(lang: Lang, value: bool) -> &'static str {
    match (lang, value) {
        (Lang::Zh, true) => "是",
        (Lang::Zh, false) => "否",
        (Lang::En, true) => "yes",
        (Lang::En, false) => "no",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_aliases() {
        assert_eq!(Lang::parse("ZH"), Some(Lang::Zh));
        assert_eq!(Lang::parse("中文"), Some(Lang::Zh));
        assert_eq!(Lang::parse("English"), Some(Lang::En));
        assert_eq!(Lang::parse("klingon"), None);
        assert_eq!(Lang::Zh.toggle(), Lang::En);
        assert_eq!(Lang::En.toggle(), Lang::Zh);
    }

    #[test]
    fn tr_selects_both_languages() {
        assert_eq!(tr(Lang::Zh, "你好", "hello"), "你好");
        assert_eq!(tr(Lang::En, "你好", "hello"), "hello");
        assert_eq!(yes_no(Lang::Zh, true), "是");
        assert_eq!(yes_no(Lang::En, false), "no");
    }

    #[test]
    fn resolve_honours_explicit_setting() {
        assert_eq!(Lang::resolve("en"), Lang::En);
        assert_eq!(Lang::resolve("zh"), Lang::Zh);
        assert_eq!(Lang::resolve(""), Lang::Zh);
    }
}
