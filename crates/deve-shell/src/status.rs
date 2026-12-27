//! All reader-facing sentences for the single-document window.
use deve_client::{ClientError, Waiting};
use deve_editor::{Access, Editor, Reason};

pub const UNCONFIRMED: &str =
    "Undo or redo unconfirmed. Close again to leave without confirmation.";
#[cfg(feature = "probe")]
pub const WRONG_FIXTURE: &str = "Recording refused. Open the input method test document.";
pub const KEPT: &str = "Not saved. Use Edit to insert, copy or discard the first text.";
pub const COMPOSING: &str = "Composing…";
pub fn refused(s: &str, count: usize) -> String {
    let preview: String = s
        .chars()
        .take(512)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    format!("Not in the document ({count})  {preview}")
}
pub const CLOSING: &str = "Closing…";
pub const INVALID: &str = "Could not open this document.";
pub const LONG: &str = "This document is too long to display.";
pub const BACKUP: &str = "Some previous backups could not be read.";

pub fn retry(editor: &Editor) -> String {
    let problem = match editor.closed() {
        Some(Reason::Closed(code)) => {
            format!("Updates stopped ({}). Backup failed.", code.as_str())
        }
        Some(_) => "Updates stopped. Backup failed.".into(),
        None => match editor.access() {
            Access::Paused(code) => {
                format!("Text may be stale ({}). Backup failed.", code.as_str())
            }
            _ => "Could not save the backup.".into(),
        },
    };
    format!("{problem} Check the disk and close again.")
}

pub fn opening(wait: Waiting) -> String {
    match wait {
        Waiting::Disk => "Reading or saving local backups…".into(),
        Waiting::Text => "Loading the document…".into(),
        Waiting::Host(code) => connection(code.as_str()),
    }
}

fn connection(code: &str) -> String {
    match code {
        "Connecting" => "Connecting to Deve…".into(),
        "Settling" => "Checking previous changes…".into(),
        "ConnectionLimit" => "Deve is busy. Waiting for a connection…".into(),
        "ProgramMissing" => "The deve program is missing. Put it beside deve-desktop.".into(),
        "ClientIo" => "Check the disk. Retrying the local backup…".into(),
        _ => format!("Connection paused ({code}). Retrying…"),
    }
}

fn stopped(code: &str) -> String {
    match code {
        "StoreCorrupt" => {
            "The repository is damaged (StoreCorrupt). Check it with deve check.".into()
        }
        "ClientWrongHost" => "Another repository answered. Check the store.".into(),
        "Incompatible" => {
            "Another version of Deve is running. Stop it or wait for it to exit.".into()
        }
        _ => format!("Cannot continue ({code})."),
    }
}

pub fn failed(error: &ClientError) -> String {
    match error {
        ClientError::Closed(code) => stopped(code.as_str()),
        ClientError::Files(_) => "Could not read local backups. Check the disk.".into(),
        _ => INVALID.into(),
    }
}

pub const PREVIEW: &str = "Preview is read only.";
pub const SEND: &str = "Not saved. Copy your changes or close to keep a local backup.";
pub const LARGE: &str = "Text too large. Nothing inserted.";
pub const FULL: &str = "Too much pending text. Wait for saving, then try again.";
pub const REFUSED: &str = "Command refused. Nothing changed.";

fn reason(why: &Reason) -> &str {
    match why {
        Reason::Refused(code)
        | Reason::Unknown(code)
        | Reason::ReadOnly(code)
        | Reason::Closed(code) => code.as_str(),
        Reason::NothingLeft => "nothing left to change",
        Reason::GivenUp => "cancelled",
        Reason::NoSnapshot | Reason::BadSnapshot(_) => "could not refresh",
        _ => "unknown reason",
    }
}

pub fn trashed(why: &Reason) -> bool {
    matches!(why, Reason::Refused(code) if matches!(code.as_str(), "TargetTrashed" | "BaseConflict:MovedToTrash"))
}

pub fn ended(reason: &str) -> String {
    format!("Undo or redo unconfirmed. Close again to leave without confirmation. {reason}")
}

pub fn lost(why: &Reason) -> String {
    format!("Undo or redo not confirmed ({}).", reason(why))
}

pub fn reading(editor: &Editor, unreadable: bool) -> String {
    if let Some(reason) = editor.closed() {
        return match reason {
            Reason::Closed(code) => stopped(code.as_str()),
            _ => "This document is closed.".into(),
        };
    }
    match editor.access() {
        Access::ReadWrite if let Some(draft) = editor.drafts().last() => {
            format!("Not saved. Local draft ({}).", reason(draft.reason()))
        }
        Access::ReadWrite if !editor.earlier().is_empty() => {
            "Not saved. A copy is kept on this device.".into()
        }
        Access::ReadWrite if editor.pending().next().is_some() => "Saving…".into(),
        Access::ReadWrite if unreadable => BACKUP.into(),
        Access::ReadWrite => "Saved".into(),
        Access::ReadOnly(c) if c.as_str() == "AuthorNotBound" => {
            "Read only. No author is assigned to this device (AuthorNotBound).".into()
        }
        Access::ReadOnly(c) => format!("Read only ({}).", c.as_str()),
        Access::Paused(c) => connection(c.as_str()),
    }
}

#[test]
fn trash_before_and_after_the_client_learns_of_it() {
    for code in ["BaseConflict:MovedToTrash", "TargetTrashed"] {
        assert!(trashed(&Reason::Refused(code.into())), "{code}");
    }
}
