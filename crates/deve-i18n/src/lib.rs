//! English and Simplified Chinese for the interface (ADR 0023).
//!
//! Callers choose the locale and platform and make control characters,
//! including direction controls, visible in names **before** interpolation.
//! Message functions insert the supplied text verbatim. Catalogue keys are
//! quoted dotted paths. Each component becomes a Rust name, with hyphens
//! mapped to underscores. Arguments follow the context in alphabetical order.
//! Counts are `u64`, other values are `&str`.
//!
//! ```
//! use deve_i18n::{Context, Locale, Platform, msg};
//! let ctx = Context { locale: Locale::ZhCn, platform: Platform::Macos };
//! assert_eq!(msg::tree::menu::open_new_tab(ctx), "在新标签页中打开");
//! assert_eq!(msg::tree::trashed(ctx, "{count}"), "“{count}”已移入废纸篓。");
//! ```

#![forbid(unsafe_code)]

mod errors;
mod time;

pub use errors::error;

/// The two catalogues shipped with Deve.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Locale {
    /// English, also the fallback.
    En,
    /// Simplified Chinese.
    ZhCn,
}

/// The platform of the reader, which can differ from the server's.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Platform {
    /// macOS.
    Macos,
    /// Windows.
    Windows,
    /// Linux.
    Linux,
}

/// Everything a message needs from the environment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Context {
    /// Language for the entire message.
    pub locale: Locale,
    /// Wording of platform-specific actions.
    pub platform: Platform,
}

impl Context {
    /// Group a nonnegative count in threes in both supported locales.
    pub fn number(self, count: u64) -> String {
        let mut text = count.to_string();
        let mut at = text.len();
        while at > 3 {
            at -= 3;
            text.insert(at, ',');
        }
        text
    }
}

include!(concat!(env!("OUT_DIR"), "/messages.rs"));

#[cfg(test)]
mod tests;

impl Locale {
    /// Use a fixed preference, or the first supported system language in order.
    /// With no match the interface is in English.
    pub fn choose(setting: Option<Self>, system: &[&str]) -> Self {
        setting
            .or_else(|| system.iter().find_map(|name| Self::supported(name)))
            .unwrap_or(Self::En)
    }

    fn supported(name: &str) -> Option<Self> {
        // POSIX locales can append a codeset, e.g. zh_CN.UTF-8.
        let mut parts = name.split('.').next()?.split(['-', '_']);
        let language = parts.next()?;
        if language.eq_ignore_ascii_case("en") {
            return Some(Self::En);
        }
        if !language.eq_ignore_ascii_case("zh") {
            return None;
        }
        // The only Chinese catalogue uses simplified characters. Never assume
        // that readers of zh-Hant, zh-TW or an unspecified script want those.
        // An explicit script takes precedence over a region.
        let script_or_region = parts.next()?;
        ["Hans", "CN", "SG"]
            .iter()
            .any(|tag| script_or_region.eq_ignore_ascii_case(tag))
            .then_some(Self::ZhCn)
    }
}
