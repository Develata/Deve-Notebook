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
        Outcome::Rejected(reason) => Err(Error::Code(
            Code::from_recorded_name(&reason).unwrap_or(Code::FolderIo),
        )),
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
        if rows.get::<Folder>(id)? != expected
            || rows.attached()?.is_some_and(|(active, _)| active != id)
        {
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

pub(super) fn forget(writer: &mut impl Writer, id: Token, confirmed: bool) -> Result<()> {
    use store::folder::{Old, Publish, Record};
    local(writer, move |_, rows, changes, _, _| {
        let Some(row) = rows.get::<Folder>(id)? else {
            return Ok(Write::Skip(Err(Error::Code(Code::NoFolder))));
        };
        if row.attached {
            return Ok(Write::Skip(Err(Error::Code(Code::FolderInUse))));
        }
        let mut pending = false;
        rows.visit::<Publish>(&id, |key, _| {
            pending = true;
            changes.remove::<Publish>(key);
            Ok(confirmed)
        })?;
        rows.visit::<Old>(&id, |key, _| {
            pending = true;
            changes.remove::<Old>(key);
            Ok(confirmed)
        })?;
        if pending && !confirmed {
            return Ok(Write::Skip(Err(Error::Code(Code::NeedsConfirmation))));
        }
        rows.visit::<Record>(&id, |key, _| {
            changes.remove::<Record>(key);
            Ok(true)
        })?;
        changes.remove::<Folder>(id);
        Ok(Write::Rows(Ok(())))
    })
}
