//! Only this bridge enters the writer. Compare expected rows on its cut,
//! then commit. No filesystem handle or operation crosses the bridge.

use super::{Error, Result, bridge::Writer};
use crate::{Engine, command};
use deve_ledger::store::{
    self, CommandCut, DeviceSignError,
    folder::{Changes, Folder, Outcome, Token, View, Write},
};
use deve_model::{ActorId, SignerKey, code::Code};

pub(super) fn finish<T>(
    engine: &mut Engine,
    outcome: Outcome<Result<T>>,
) -> store::Result<Result<T>> {
    Ok(match outcome {
        Outcome::Done(value, commit) => {
            engine.after_commit(commit.as_ref())?;
            value
        }
        Outcome::SignerFailed(e) => Err(Error::Code(match e {
            DeviceSignError::SignRefused => Code::SignRefused,
            DeviceSignError::DeviceKeyUnavailable => Code::DeviceKeyUnavailable,
        })),
        Outcome::Rejected(reason) => Err(match Code::from_recorded_name(&reason) {
            Some(code) => Error::Code(code),
            None => Error::Rejected(reason),
        }),
        Outcome::NoSpace => Err(Error::Code(Code::LowSpace)),
    })
}

pub(super) type Decision<T> = store::Result<Write<command::Plan<'static>, Result<T>>>;

pub(super) fn local<T: Send + 'static>(
    writer: &mut impl Writer,
    decide: impl FnOnce(CommandCut<'_>, &View, &mut Changes, SignerKey, Option<u64>) -> Decision<T>
    + Send
    + 'static,
) -> Result<T> {
    writer.run(move |engine| {
        let now = (engine.clock)();
        let key = engine.signer.public_key();
        let outcome = engine.store.write_folder(&|| now, |cut, rows, changes| {
            decide(cut, rows, changes, key, now)
        })?;
        finish(engine, outcome)
    })?
}

pub(super) fn author(writer: &mut impl Writer, expected: Option<ActorId>) -> Result<ActorId> {
    local(writer, move |cut, _, _, key, now| {
        Ok(Write::Skip(
            command::folder_author(&cut, key, expected, now)?
                .map(|(actor, _)| actor)
                .map_err(Error::Code),
        ))
    })
}

pub(super) fn replace(
    writer: &mut impl Writer,
    id: Token,
    expected: Option<Folder>,
    row: Folder,
    attach: bool,
) -> Result<()> {
    local(writer, move |cut, rows, changes, key, now| {
        if rows.attached()?.is_some_and(|(active, _)| active != id) {
            return Ok(Write::Skip(Err(Error::Code(Code::FolderAlreadyAttached))));
        }
        if rows.get::<Folder>(id)? != expected {
            return Ok(Write::Skip(Err(Error::Stale)));
        }
        if attach && let Err(code) = command::folder_author(&cut, key, Some(row.author), now)? {
            return Ok(Write::Skip(Err(Error::Code(code))));
        }
        changes.set(id, &row)?;
        Ok(Write::Rows(Ok(())))
    })
}

pub(super) fn attached(writer: &impl Writer) -> Result<(Token, Folder)> {
    writer
        .reader()
        .folder(View::attached)?
        .ok_or(Error::Code(Code::NoFolder))
}

pub(super) fn detach(writer: &mut impl Writer) -> Result<Token> {
    let (id, current) = attached(writer)?;
    let mut row = current.clone();
    row.attached = false;
    replace(writer, id, Some(current), row, false)?;
    Ok(id)
}

/// The worker already knows the active ID, even while waiting for a
/// filesystem lock. Do not depend on any value being readable to forget
/// a different ID. The single folder worker serializes attach and forget.
pub(super) fn forget(
    writer: &mut impl Writer,
    active: &[Token],
    id: Token,
    confirmed: bool,
    unreadable: bool,
) -> Result<()> {
    if active.contains(&id) {
        return Err(Error::Code(Code::FolderAlreadyAttached));
    }
    writer.run(move |engine| {
        engine.store.forget_folder(id, |mut keys| {
            keys.incomplete |= unreadable;
            if !keys.present {
                return (false, Err(Error::Code(Code::NoFolder)));
            }
            if !confirmed && (keys.incomplete || !keys.old.is_empty() || !keys.publishes.is_empty())
            {
                return (false, Err(Error::Confirm(keys)));
            }
            (true, Ok(()))
        })
    })?
}

/// A folder entry has no receipt. The signer and grant are taken at
/// this cut, never cached while the worker is reading a file.
pub(super) struct Entry<'a> {
    pub signer: &'a dyn command::DeviceSigner,
    pub repo: deve_model::RepoId,
    pub now: Option<u64>,
}

impl<'a> Entry<'a> {
    pub fn signing(
        &self,
        cut: &CommandCut<'_>,
        folder: &Folder,
        intent: deve_model::IntentId,
        branch: deve_model::BranchId,
    ) -> store::Result<Result<command::Signing<'a>>> {
        let key = self.signer.public_key();
        let (author, grant) = match command::folder_author(cut, key, Some(folder.author), self.now)?
        {
            Ok(binding) => binding,
            Err(code) => return Ok(Err(Error::Code(code))),
        };
        let mut exists = false;
        cut.intents(author, intent, |_, _| {
            exists = true;
            Ok(true)
        })?;
        if exists {
            return Ok(Err(Error::Stale));
        }
        Ok(Ok(command::Signing {
            repo: self.repo,
            signer: self.signer,
            key,
            author,
            grant,
            branch,
            intent,
        }))
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn frame_budget(free: u64, count: usize) -> Option<u64> {
    free.checked_sub(super::publish::LIMIT)?
        .checked_sub((count as u64).checked_mul(1024)?)
}
