//! Freeze an edit once, in the namespace that accepted it. A waiting
//! edit borrows its whole base through the last point taken by the shell.
use crate::{
    Address, ClientError,
    disk::Disk,
    identity::{Ids, Point, Ticket},
};
use deve_editor::{Action, EditId, Request, Splice, StepId};
use deve_model::{
    ActorId, Frontier, IntentId, OpId, RepoId, SignerKey,
    request::{Command, EditInput, RequestForm, RequestV1, Splice as Cut},
    wire::{Call, CommandCall, Digest, RequestStatus},
};
use deve_protocol::{
    limits::HostLimits,
    parts::{Identity, UploadPlan},
};
use std::{collections::VecDeque, sync::Arc};

pub(crate) fn limit() -> usize {
    HostLimits::default().wire.request_bytes as usize
}

#[derive(Clone, Copy)]
pub(crate) struct Binding {
    pub key: SignerKey,
    pub author: ActorId,
}

enum Input {
    Edit(Vec<Splice>),
    Undo(IntentId),
    Redo(OpId),
}

pub(crate) struct Submission {
    who: Binding,
    repo: RepoId,
    address: Address,
    point: Arc<Point>,
    intent: IntentId,
    input: Input,
    ticket: Arc<Ticket>,
    step: StepId,
    pub edit: EditId,
    pub size: usize,
}

impl Submission {
    pub fn new(
        who: Binding,
        repo: RepoId,
        address: Address,
        point: &Arc<Point>,
        request: Request,
        ids: &mut Ids,
    ) -> Result<Self, ClientError> {
        let Request::Submit {
            edit,
            base,
            step,
            action,
        } = request
        else {
            return Err(ClientError::Order);
        };
        let point = point.base(base).ok_or(ClientError::Order)?;
        let input = match action {
            Action::Splices(cuts) => {
                if cuts.iter().map(|c| c.text.len()).sum::<usize>() > 1 << 20 {
                    return Err(ClientError::Order);
                }
                Input::Edit(cuts)
            }
            Action::Undo(target) => Input::Undo(ids.target(target).ok_or(ClientError::Order)?),
            Action::Redo(undo) => Input::Redo(ids.redo(undo).ok_or(ClientError::Order)?),
        };
        let mut s = Self {
            who,
            repo,
            address,
            point,
            input,
            edit,
            step,
            size: 0,
            ticket: ids.request(edit).map_err(|_| ClientError::Random)?,
            intent: ids.intent(step).map_err(|_| ClientError::Random)?,
        };
        // The empty base already pays the count. No BTreeSet of hundreds
        // of thousands of IDs just to find out that there is no room.
        let fixed = s.command(Frontier::root()).encoded_len();
        let bytes = fixed + 32 * s.point.heads.len() as u64;
        s.size = bytes.try_into().unwrap_or(usize::MAX);
        Ok(s)
    }

    fn command(&self, heads: Frontier) -> RequestV1<'_> {
        let base = deve_model::request::CommandBase {
            branch: self.address.branch,
            base: heads,
            intent: self.intent,
        };
        let command = match &self.input {
            Input::Edit(edits) => Command::DocEdit {
                doc: self.address.doc,
                base,
                merge: true,
                input: EditInput::Splices(
                    edits
                        .iter()
                        .map(|s| Cut {
                            pos: s.at.0,
                            len: s.len,
                            text: &s.text,
                        })
                        .collect(),
                ),
            },
            Input::Undo(target) => Command::UndoIntent {
                base,
                target_author: self.who.author,
                target_intent: *target,
            },
            Input::Redo(target) => Command::RedoOps {
                base,
                targets: [*target].into(),
            },
        };
        RequestV1::command(self.repo, self.who.author, command).expect("bounded editor fields")
    }

    fn freeze(self) -> Material {
        let request = self.command(self.point.heads.iter().copied().collect());
        let plan =
            UploadPlan::write(self.who.key, self.ticket.id, &request).expect("already sized");
        assert_eq!(plan.bytes().len(), self.size);
        Material {
            ticket: self.ticket,
            edit: self.edit,
            step: self.step,
            frozen: Frozen {
                plan: Arc::new(plan),
                wide: self.point.heads.len() > 64,
            },
        }
    }
}

pub(crate) struct Material {
    pub ticket: Arc<Ticket>,
    pub edit: EditId,
    pub step: StepId,
    pub frozen: Frozen,
}

/// A command's canonical bytes and wire identity, independent of
/// whichever handle submitted it.
pub(crate) struct Frozen {
    pub plan: Arc<UploadPlan>,
    pub wide: bool,
}

impl Frozen {
    pub fn id(&self) -> deve_model::wire::RequestId {
        let Identity::Write { request_id, .. } = self.plan.identity() else {
            unreachable!()
        };
        request_id
    }
    pub fn identity(&self) -> (SignerKey, Digest) {
        let Identity::Write {
            creating_key,
            digest,
            ..
        } = self.plan.identity()
        else {
            unreachable!()
        };
        (creating_key, digest)
    }

    pub fn status(&self) -> RequestStatus {
        RequestStatus {
            request_id: self.id(),
            digest: self.identity().1,
        }
    }

    pub fn direct(&self) -> Call<'_> {
        let request = RequestV1::decode_command(self.plan.bytes()).expect("our command");
        let RequestForm::Command(command) = request.form else {
            unreachable!()
        };
        let (creating_key, digest) = self.identity();
        Call::Command(CommandCall {
            creating_key,
            request_id: self.id(),
            digest,
            repo: request.repo,
            method_version: 1,
            command,
        })
    }
}

/// The submitting window can be gone by the time the write is due.
/// Keep its fence independently from the shell and its event queue.
pub(crate) struct Item<T> {
    pub owner: u64,
    pub disk: Arc<Disk>,
    pub fence: u64,
    pub work: T,
}

impl Item<Submission> {
    pub fn freeze(self) -> Item<Material> {
        Item {
            owner: self.owner,
            disk: self.disk,
            fence: self.fence,
            work: self.work.freeze(),
        }
    }
}

/// Reserve in arrival order. Charge through settlement, independently
/// of whether a window or the editor still wants an answer.
#[derive(Default)]
pub(crate) struct Orders {
    used: usize,
    // One active tree command. Count the edit waiters ahead of it so a
    // steady stream of small submissions cannot starve a wide command.
    before_tree: Option<usize>,
    waiting: VecDeque<Item<Submission>>,
    pub ready: VecDeque<Item<Submission>>,
}

impl Orders {
    pub fn admit(&mut self, item: Item<Submission>) -> Result<bool, deve_model::wire::ErrorCode> {
        if item.work.size > limit() {
            return Err(deve_model::wire::ErrorCode::RequestTooLarge);
        }
        if self.before_tree.is_none() && self.waiting.is_empty() && self.reserve(item.work.size) {
            self.ready.push_back(item);
            Ok(true)
        } else {
            self.waiting.push_back(item);
            Ok(false)
        }
    }

    pub fn next(&mut self) -> Option<Item<Submission>> {
        if self.before_tree == Some(0) {
            return None;
        }
        let size = self.waiting.front()?.work.size;
        if !self.reserve(size) {
            return None;
        }
        if let Some(n) = &mut self.before_tree {
            *n -= 1;
        }
        self.waiting.pop_front()
    }

    #[cfg(test)]
    pub fn charged(&self) -> usize {
        self.used
    }

    pub fn settle(&mut self, work: Material) {
        self.release(work.frozen.plan.bytes().len());
    }

    fn reserve(&mut self, size: usize) -> bool {
        if size > limit() - self.used {
            return false;
        }
        self.used += size;
        true
    }

    pub fn tree(&mut self, size: usize) -> bool {
        if *self.before_tree.get_or_insert(self.waiting.len()) == 0 && self.reserve(size) {
            self.before_tree = None;
            true
        } else {
            false
        }
    }

    pub fn release_tree(&mut self, charged: usize) {
        self.before_tree = None;
        self.release(charged);
    }

    fn release(&mut self, size: usize) {
        self.used -= size;
    }

    /// An edit still waiting for its first byte of allowance has never
    /// been a request. Only this case can withdraw an unsent edit.
    pub fn withdraw(&mut self, owner: u64) {
        if let Some(n) = &mut self.before_tree {
            *n = self
                .waiting
                .iter()
                .take(*n)
                .filter(|s| s.owner != owner)
                .count();
        }
        self.waiting.retain(|s| s.owner != owner);
    }
}

#[cfg(test)]
mod tests;
