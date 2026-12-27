//! Admission uses only the last taken point. Building the frontier and
//! hashing the request move to the disk worker.
use super::{
    Tree, TreeCommand, TreeEntry, TreeState,
    worker::{Commands, New},
};
use crate::{identity::random, submission::limit};
use deve_editor::{Access, Code};
use deve_model::{
    Frontier, IntentId,
    request::{CommandBase, FieldError, RequestV1},
    wire::RequestId,
};

impl Tree {
    pub(super) fn commands(&self) -> &Commands {
        self.hub.commands.get().expect("started before the tree")
    }

    fn live(&self) -> Result<(), Code> {
        if self.place.is_none() || self.ended || self.hub.ending() {
            return Err("ClientClosed".into());
        }
        Ok(())
    }

    /// Queue a local publication. A successful return names the request.
    /// Only [super::TreeEvent::Given] confirms it is durable.
    pub fn submit(&mut self, command: TreeCommand) -> Result<RequestId, Code> {
        self.live()?;
        let peer = {
            // The shared connection may already have stopped or changed
            // its key since the shell took its last Access event.
            let mail = self.port.mail.lock().unwrap();
            if let Some(code) = &mail.end {
                return Err(code.clone());
            }
            for access in [
                mail.access(),
                self.access
                    .clone()
                    .unwrap_or(Access::Paused("Connecting".into())),
            ] {
                if let Access::Paused(c) | Access::ReadOnly(c) = access {
                    return Err(c);
                }
            }
            mail.peer
                .filter(|p| Some(*p) == self.peer)
                .ok_or_else(|| Code::from("Settling"))?
        };
        let author = peer.author.ok_or_else(|| Code::from("AuthorNotBound"))?;
        let point = self.point.as_ref().ok_or_else(|| Code::from("Settling"))?;
        let intent = IntentId(random().map_err(|_| Code::from("ClientRandom"))?);
        let branch = self.port.branch;
        let wire = command.wire(CommandBase {
            base: Frontier::root(),
            branch,
            intent,
        });
        if let Err(e) = wire.fields(false) {
            return Err(match e {
                FieldError::InvalidParams(reason) => reason.name(),
                _ => "InvalidParams",
            }
            .into());
        }
        let parent = match command {
            TreeCommand::Create { parent, .. } => Some(parent),
            TreeCommand::Move { dst, .. } | TreeCommand::Restore { dst, .. } => Some(dst),
            _ => None,
        };
        for id in command.target().into_iter().chain(parent) {
            if !id.is_reserved() && self.node(id).is_none() {
                return Err("NodeNotInBase".into());
            }
        }
        let repo = self.hub.repo;
        let request =
            RequestV1::command(repo, author, wire).map_err(|_| Code::from("InvalidParams"))?;
        let size = request.encoded_len() + 32 * point.heads.len() as u64;
        if size > limit() as u64 {
            return Err("RequestTooLarge".into());
        }
        let row = TreeEntry {
            id: random().map_err(|_| Code::from("ClientRandom"))?,
            repo,
            store: self.hub.store.clone(),
            key: peer.key,
            author,
            branch,
            command,
            seq: 0,
            digest: [0; 32],
            state: TreeState::Open,
            size: size as usize,
        };
        self.commands().give(New {
            row,
            intent,
            point: point.clone(),
        })
    }

    /// Stop waiting for this durable command. Until Abandoned arrives the
    /// row is still occupied. An answer already on the way can still win.
    pub fn abandon(&mut self, id: RequestId) -> Result<(), Code> {
        self.live()?;
        self.commands().abandon(id)
    }

    /// Only after presenting an Ended event. A crash before the removal
    /// becomes durable can offer that same result again.
    pub fn shown(&mut self, id: RequestId) -> Result<(), Code> {
        self.live()?;
        if !self.presented.contains(&id) {
            return Err("ClientRequestOrder".into());
        }
        self.commands().shown(id)?;
        self.presented.remove(&id);
        Ok(())
    }
}
