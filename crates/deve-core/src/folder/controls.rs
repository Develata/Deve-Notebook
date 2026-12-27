//! Local controls. The live binding can change between host replies.
//! Retiring a different prefix never requires decoding those values.
use super::{Code, Error, Result, bridge::Writer, jobs};
use crate::Engine;
use deve_ledger::store::{
    self,
    folder::{Candidate, Strategy, Token},
};
use deve_model::ActorId;

/// The ID the host must not retire, including while its disk is offline.
pub struct Controls {
    active: Vec<Token>,
    fault: Option<Code>,
}

/// Binding information safe to show to a client.
pub struct Status {
    /// Local folder ID.
    pub id: Token,
    /// Absolute native bytes.
    pub path: Vec<u8>,
    /// Separate grant for external programs.
    pub author: ActorId,
    /// Atomic exchange passed its trial.
    pub exchange: bool,
    /// Identity survived rename.
    pub identity: bool,
    /// Both the descriptor and the mapping were detected.
    pub can_ask: bool,
    /// Open candidates across bindings, as in folder candidates.
    pub candidates: u64,
    /// The whole folder is waiting on this condition.
    pub code: Option<Code>,
}

impl Controls {
    /// The engine can decide whether to request a folder worker without
    /// opening any file outside the store.
    pub fn attached(&self) -> bool {
        !self.active.is_empty() && self.fault.is_none()
    }

    /// Learn the current ID without touching the folder's filesystem.
    pub fn open(engine: &Engine) -> store::Result<Self> {
        let mut active = Vec::new();
        let fault = match engine.reader().active_folders(|id| active.push(id)) {
            Ok(()) => None,
            Err(error) if error.is_folder_error() => Some(Error::from(error).code()),
            Err(error) => return Err(error),
        };
        Ok(Self { active, fault })
    }

    /// Inspect the binding and re-evaluate its grant on the writer's cut.
    pub fn status(&self, engine: &mut Engine) -> Result<Status> {
        let writer = engine;
        if let Some(fault) = self.fault {
            return Err(Error::Code(fault));
        }
        // The worker may be between the commit and its reply.
        let (id, row) = jobs::attached(writer)?;
        let code = if let Some(halt) = row.halt {
            Some(super::binding::halted(halt).code())
        } else {
            match jobs::author(writer, Some(row.author)) {
                Ok(_) => None,
                Err(Error::Code(code)) => Some(code),
                Err(other) => return Err(other),
            }
        };
        let mut candidates = 0;
        writer.reader().folder(|view| {
            view.visit::<Candidate>(&[], |_, _| {
                candidates += 1;
                Ok(true)
            })
        })?;
        Ok(Status {
            candidates,
            id,
            path: row.path,
            author: row.author,
            exchange: row.strategy == Strategy::Exchange,
            identity: row.identity,
            can_ask: row.can_ask,
            code,
        })
    }

    /// Remove detached records, preserving ledger edits and global evidence.
    pub fn forget(&mut self, engine: &mut Engine, id: Token, yes: bool) -> Result<()> {
        // A worker can have committed an attach before it could send
        // the reply. Never authorize retirement from a cached prefix.
        *self = Self::open(engine)?;
        jobs::forget(engine, &self.active, id, yes, self.fault.is_some())?;
        if self.fault.is_some() {
            *self = Self::open(engine)?
        }
        Ok(())
    }
}
