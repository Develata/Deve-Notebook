//! Map codes and editor states at the UI boundary.
use super::{Lang, msg};
use deve_client::{ClientError, Waiting};
use deve_editor::{Access, Editor, Reason};
use msg::status as s;

/// Display only. Commands always carry the original name.
pub fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control()
            || matches!(c,'\u{61c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        {
            out.extend(c.escape_unicode());
        } else {
            out.push(c)
        }
    }
    out
}

pub fn refused(l: Lang, text: &str, count: usize) -> String {
    msg::composition::preview(
        l,
        count as u64,
        &printable(&text.chars().take(512).collect::<String>()),
    )
}
pub fn retry(l: Lang, editor: &Editor) -> String {
    match editor.closed() {
        Some(Reason::Closed(code)) => s::retry_closed(l, code.as_str()),
        Some(_) => s::retry_stopped(l).into(),
        None => match editor.access() {
            Access::Paused(code) => s::retry_paused(l, code.as_str()),
            _ => s::retry(l).into(),
        },
    }
}
pub fn opening(l: Lang, wait: Waiting) -> String {
    match wait {
        Waiting::Disk => s::disk(l).into(),
        Waiting::Text => s::loading(l).into(),
        Waiting::Host(code) => connection(l, code.as_str()),
    }
}
pub(super) fn connection(l: Lang, code: &str) -> String {
    match code {
        "Connecting" => s::connecting(l),
        "Settling" => s::settling(l),
        "ConnectionLimit" => s::busy(l),
        "ProgramMissing" => s::missing(l),
        "ClientIo" => s::retry_backup(l),
        _ => {
            return match deve_i18n::error(code, l) {
                Some(reason) => format!("{} {reason}", s::paused(l, code)),
                None => s::paused(l, code),
            };
        }
    }
    .into()
}
fn stopped(l: Lang, code: &str) -> String {
    match code {
        "StoreCorrupt" => s::damaged(l, code),
        "ClientWrongHost" => msg::problem::wrong_repo(l).into(),
        "ConnectionLimit" => s::busy(l).into(),
        "Incompatible" => msg::problem::incompatible(l).into(),
        _ => s::stopped(l, code),
    }
}
pub fn failed(l: Lang, error: &ClientError) -> String {
    match error {
        ClientError::Closed(code) => stopped(l, code.as_str()),
        ClientError::Files(_) => s::read_failed(l).into(),
        _ => s::invalid(l).into(),
    }
}
pub fn trashed(why: &Reason) -> bool {
    matches!(why, Reason::Refused(code) if matches!(code.as_str(), "TargetTrashed" | "BaseConflict:MovedToTrash"))
}
fn explain(l: Lang, why: &Reason, draft: bool) -> String {
    let pair = match why {
        Reason::Refused(c) | Reason::Unknown(c) | Reason::ReadOnly(c) | Reason::Closed(c) => {
            return if draft {
                s::draft_code(l, c.as_str())
            } else {
                s::undo_code(l, c.as_str())
            };
        }
        Reason::NothingLeft => (s::draft_empty(l), s::undo_empty(l)),
        Reason::GivenUp => (s::draft_cancelled(l), s::undo_cancelled(l)),
        Reason::NoSnapshot | Reason::BadSnapshot(_) => (s::draft_refresh(l), s::undo_refresh(l)),
        _ => (s::draft_unknown(l), s::undo_unknown(l)),
    };
    if draft { pair.0 } else { pair.1 }.into()
}
pub fn lost(l: Lang, why: &Reason) -> String {
    explain(l, why, false)
}
pub fn ended(l: Lang, why: &str) -> String {
    format!("{} {why}", s::unconfirmed(l))
}
pub fn reading(l: Lang, editor: &Editor, unreadable: bool) -> String {
    if let Some(reason) = editor.closed() {
        return match reason {
            Reason::Closed(code) => stopped(l, code.as_str()),
            _ => s::closed(l).into(),
        };
    }
    match editor.access() {
        Access::ReadWrite if let Some(d) = editor.drafts().last() => explain(l, d.reason(), true),
        Access::ReadWrite if !editor.earlier().is_empty() => s::kept(l).into(),
        Access::ReadWrite if editor.pending().next().is_some() => s::saving(l).into(),
        Access::ReadWrite if unreadable => s::backup(l).into(),
        Access::ReadWrite => s::saved(l).into(),
        Access::ReadOnly(c) if c.as_str() == "AuthorNotBound" => s::author(l, c.as_str()),
        Access::ReadOnly(c) => s::read_only(l, c.as_str()),
        Access::Paused(c) => connection(l, c.as_str()),
    }
}

#[test]
fn trash_before_and_after_the_client_learns_of_it() {
    for code in ["BaseConflict:MovedToTrash", "TargetTrashed"] {
        assert!(trashed(&Reason::Refused(code.into())), "{code}");
    }
}
#[test]
fn names_cannot_steer_a_label() {
    assert_eq!(printable("a\u{202e}\n\t"), r"a\u{202e}\u{a}\u{9}");
}
