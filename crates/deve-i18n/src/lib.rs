//! English and Simplified Chinese for the interface (ADR 0023).
//!
//! Callers choose the locale and platform and make control characters,
//! including direction controls, visible in names **before** interpolation.
//! Message functions insert the supplied text verbatim.

#![forbid(unsafe_code)]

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
