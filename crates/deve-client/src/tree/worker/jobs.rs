//! Each job sees the state published by the preceding job. Never
//! occupy the shell or socket while encoding heads or forcing a file.
use super::*;
use crate::files::CommandStore;
use deve_model::{
    Frontier,
    request::{CommandBase, RequestForm, RequestV1, request_digest},
};
use deve_protocol::parts::UploadPlan;

impl New {
    fn publish(mut self, store: &CommandStore) -> io::Result<TreeEntry> {
        let base = CommandBase {
            branch: self.row.branch,
            intent: self.intent,
            base: self.point.heads.iter().copied().collect(),
        };
        let request =
            RequestV1::command(self.row.repo, self.row.author, self.row.command.wire(base))
                .expect("field bounds were checked at submission");
        let bytes = request.encode();
        self.row.digest = request_digest(&bytes);
        store.give(&self.row, &bytes)?;
        Ok(self.row)
    }
}

fn frozen(row: &TreeEntry, bytes: &[u8]) -> io::Result<Frozen> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let req = RequestV1::decode_command(bytes).map_err(|_| invalid())?;
    let RequestForm::Command(cmd) = &req.form else {
        return Err(invalid());
    };
    use deve_model::request::Command::*;
    let heads: &Frontier = match cmd.command() {
        DocCreate { base, .. }
        | DirCreate { base, .. }
        | TreeRename { base, .. }
        | TreeMove { base, .. }
        | TreeDelete { base, .. }
        | TreeRestore { base, .. } => &base.base,
        _ => return Err(invalid()),
    };
    let plan = UploadPlan::write(row.key, row.id, &req).ok_or_else(invalid)?;
    if plan.bytes() != bytes {
        return Err(invalid());
    }
    Ok(Frozen {
        wide: heads.len() > 64,
        plan: Arc::new(plan),
    })
}

pub(super) fn run(
    store: CommandStore,
    state: Arc<Mutex<Book>>,
    wake: Arc<Notify>,
    jobs: mpsc::Receiver<Job>,
) {
    let first = store.list();
    {
        let mut book = state.lock().unwrap();
        match first {
            Ok(list) => {
                for row in list.entries {
                    book.insert(row, None);
                }
                book.unreadable = list.unreadable;
                for path in &book.unreadable {
                    book.tell(TreeEvent::Unreadable(path.clone()));
                }
            }
            Err(_) => {
                book.error = Some(io::ErrorKind::InvalidData);
                book.tell(TreeEvent::Failed {
                    id: None,
                    code: "ClientIo".into(),
                });
            }
        }
        book.loaded = true;
    }
    wake_notices(&state);
    wake.notify_one();
    for job in jobs {
        match job {
            Job::Give(new, generation) => {
                let id = new.row.id;
                let result = new.publish(&store);
                let uncertain =
                    result.is_err() && !matches!(store.path(id).try_exists(), Ok(false));
                let mut book = state.lock().unwrap();
                book.pending.remove(&id);
                match result {
                    Ok(row) => book.insert(row, Some(generation)),
                    Err(e) => {
                        let code = if uncertain {
                            "ClientPublicationUncertain"
                        } else {
                            "ClientIo"
                        };
                        book.error = Some(e.kind());
                        book.tell(TreeEvent::Failed {
                            id: Some(id),
                            code: code.into(),
                        });
                    }
                }
            }
            Job::Change(id, next) => {
                let row = state.lock().unwrap().slots[&id].row.clone();
                let result = store.change(&row, next);
                let mut book = state.lock().unwrap();
                let slot = book.slots.get_mut(&id).unwrap();
                slot.changing -= 1;
                match result {
                    Ok(row) => {
                        let end = row.state.is_end();
                        slot.row = row;
                        slot.waiting = None;
                        let seq = slot.row.seq;
                        let event = slot.event();
                        if end {
                            book.active.remove(&(seq, id));
                        }
                        book.tell(event);
                    }
                    Err(e) => {
                        slot.failed = true;
                        book.error = Some(e.kind());
                        book.tell(TreeEvent::Failed {
                            id: Some(id),
                            code: "ClientIo".into(),
                        });
                    }
                }
            }
            Job::Shown(id) => {
                let row = state.lock().unwrap().slots[&id].row.clone();
                let result = store.shown(&row);
                let mut book = state.lock().unwrap();
                match result {
                    Ok(()) => {
                        book.slots.remove(&id);
                    }
                    Err(e) => {
                        book.slots.get_mut(&id).unwrap().changing = 0;
                        book.error = Some(e.kind());
                        book.tell(TreeEvent::Failed {
                            id: Some(id),
                            code: "ClientIo".into(),
                        });
                    }
                }
            }
            Job::Load(id, sender) => {
                // An in-flight receipt can need the bytes even after
                // the abandon queued ahead of this read has taken effect.
                let row = state.lock().unwrap().slots[&id].row.clone();
                let result = store.read(&row, |bytes| frozen(&row, bytes));
                if let Err(e) = &result {
                    let mut book = state.lock().unwrap();
                    book.slots.get_mut(&id).unwrap().failed = true;
                    book.error = Some(e.kind());
                    let path = store.path(id);
                    book.unreadable.push(path.clone());
                    book.tell(TreeEvent::Unreadable(path));
                }
                let _ = sender.send(result);
            }
            Job::Flush(done) => {
                let err = state.lock().unwrap().error;
                let _ = done.send(err.map_or(Ok(()), |kind| Err(kind.into())));
                continue;
            }
        }
        wake_notices(&state);
        wake.notify_one();
    }
}
