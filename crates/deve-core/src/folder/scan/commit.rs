//! Apply names, their records, completed publishes and accompanying
//! marks at one cut. A portion never refers to a creation in the next.
use super::*;
use crate::{
    command::{
        self,
        folder::{Movement, Parent},
    },
    folder::{intake, jobs},
};
use deve_ledger::store::{FramePlan, folder::Write};
use deve_model::{IntentId, NodeRef};

pub(super) struct Plan {
    heads: Frontier,
    pub moves: Vec<Movement>,
    pub creates: usize,
    pub first_miss: bool,
    changes: Vec<Update>,
    checks: BTreeMap<NodeId, Frontier>,
}

struct Update {
    step: Option<usize>,
    effect: Effect,
}
enum Effect {
    Existing {
        change: Box<Change>,
        bind: Option<Parent>,
        mark: Option<Mark>,
    },
    New {
        parent: Parent,
        kind: NodeKind,
        name: String,
        file: FileId,
    },
}

impl Plan {
    pub fn new(tree: &Tree) -> Self {
        Self {
            heads: tree.heads.clone(),
            moves: vec![],
            creates: 0,
            first_miss: false,
            changes: vec![],
            checks: BTreeMap::new(),
        }
    }
    pub fn create(&mut self, parent: Parent, kind: NodeKind, name: String, file: FileId) -> Parent {
        let step = self.moves.len();
        self.moves.push(Movement {
            child: NodeRef::New(kind),
            parent,
            name: name.clone(),
        });
        self.changes.push(Update {
            step: Some(step),
            effect: Effect::New {
                parent,
                kind,
                name,
                file,
            },
        });
        self.creates += 1;
        Parent::Created(step)
    }

    pub fn guard(&mut self, node: NodeId, heads: Frontier) {
        self.checks.insert(node, heads);
    }
    pub fn update(
        &mut self,
        change: Change,
        movement: Option<(Parent, String)>,
        mark: Option<Mark>,
    ) {
        let bind = movement.as_ref().map(|(parent, _)| *parent);
        self.at(change, movement, bind, mark)
    }
    pub fn at(
        &mut self,
        change: Change,
        movement: Option<(Parent, String)>,
        bind: Option<Parent>,
        mark: Option<Mark>,
    ) {
        let step = movement.map(|(parent, name)| {
            let index = self.moves.len();
            self.moves.push(Movement {
                child: NodeRef::Existing(change.before.node),
                parent,
                name,
            });
            index
        });
        let step = step.or(match bind {
            Some(Parent::Created(i)) => Some(i),
            _ => None,
        });
        if step.is_some()
            || mark.is_some()
            || change.record != change.before.record
            || change.open != change.before.open
            || !change.displaced.is_empty()
        {
            self.changes.push(Update {
                step,
                effect: Effect::Existing {
                    change: Box::new(change),
                    bind,
                    mark,
                },
            });
        }
    }

    pub fn apply<F: Files>(
        mut self,
        binding: &mut Bound<'_, F>,
        writer: &mut impl Writer,
        store: &Path,
        limit: usize,
        answer: Answer,
        observed: Option<u64>,
    ) -> Result<()> {
        let mut updated = binding.row.clone();
        updated.answer = answer;
        if self.changes.is_empty() && updated == binding.row {
            return Ok(());
        }
        self.moves.truncate(limit);
        self.changes
            .retain(|item| item.step.is_none_or(|i| i < limit));
        let free = if self.moves.is_empty() {
            u64::MAX
        } else {
            binding.fs.store_space(store)?.1
        };
        let intent = IntentId(binding.fs.token()?);
        let id = binding.id;
        let folder = binding.row.clone();
        let next = updated.clone();
        writer.run(move |engine| {
            let now = (engine.clock)();
            let entry = jobs::Entry {
                signer: &*engine.signer,
                repo: engine.reader.repo(),
                now,
            };
            let outcome = engine.store.write_folder(&|| now, |cut, view, writes| {
                if view.get::<Folder>(id)?.as_ref() != Some(&folder)
                    || cut.heads(Target::Tree, BranchId::MAIN)? != self.heads
                {
                    return Ok(Write::Skip(Err(Error::Stale)));
                }
                for (node, heads) in self.checks {
                    if cut.heads(Target::Doc(node), BranchId::MAIN)? != heads {
                        return Ok(Write::Skip(Err(Error::Stale)));
                    }
                }
                let (entry, nodes) = if self.moves.is_empty() {
                    (None, vec![])
                } else {
                    let by = match entry.signing(&cut, &folder, intent, BranchId::MAIN)? {
                        Ok(by) => by,
                        Err(e) => return Ok(Write::Skip(Err(e))),
                    };
                    match command::folder::moves(&cut, by, self.heads, self.moves)? {
                        Ok((plan, nodes)) => (Some(plan), nodes),
                        Err(code) => return Ok(Write::Skip(Err(Error::Code(code)))),
                    }
                };
                if folder != next {
                    writes.set(id, &next)?;
                }
                let mut touched = BTreeSet::new();
                for update in self.changes {
                    let (change, mark) = update.resolve(&nodes, observed)?;
                    if !touched.insert(change.before.node) || !change.apply(id, view, writes)? {
                        return Ok(Write::Skip(Err(Error::Stale)));
                    }
                    if let Some(mark) = mark {
                        intake::write::marks(view, writes, change.before.node, &[mark])?;
                    }
                }
                let Some(plan) = entry else {
                    return Ok(Write::Rows(Ok(())));
                };
                let Some(frame_budget) = jobs::frame_budget(free, plan.frame_count()) else {
                    return Ok(Write::Skip(Err(Error::Code(Code::LowSpace))));
                };
                Ok(Write::Entry {
                    plan,
                    frame_budget,
                    value: Ok(()),
                })
            })?;
            jobs::finish(engine, outcome)
        })??;
        binding.row = updated;
        Ok(())
    }
}

impl Update {
    fn resolve(self, nodes: &[NodeId], now: Option<u64>) -> store::Result<(Change, Option<Mark>)> {
        match self.effect {
            Effect::Existing {
                mut change,
                bind,
                mark,
            } => {
                // A move to the trash keeps the last physical place.
                if let Some(parent) = bind
                    && let Some(record) = &mut change.record
                    && !record.gone
                {
                    record.at.parent = parent.resolve(nodes)?;
                    if record.chosen_for.is_some() {
                        record.chosen_for = Some(record.at.clone());
                    }
                }
                Ok((*change, mark))
            }
            Effect::New {
                parent,
                kind,
                name,
                file,
            } => {
                let node = nodes[self.step.expect("creation has a move")];
                let at = Place {
                    parent: parent.resolve(nodes)?,
                    name,
                };
                let record = initial(kind, at, file, now);
                Ok((
                    Change {
                        before: Snapshot {
                            node,
                            open: None,
                            record: None,
                        },
                        record: Some(record),
                        open: None,
                        displaced: vec![],
                    },
                    None,
                ))
            }
        }
    }
}

pub(super) fn initial(kind: NodeKind, at: Place, file: FileId, now: Option<u64>) -> Record {
    let doc = (kind == NodeKind::Doc).then(|| {
        let observed = Fingerprint::of(b"");
        let version = Version {
            heads: Frontier::root(),
            text: observed,
        };
        Box::new(Document {
            observed,
            history: state::history(version, false),
            read: None,
            pause: None,
            published: None,
        })
    });
    Record {
        chosen_for: Some(at.clone()),
        at,
        file,
        doc,
        answer: Answer::None,
        gone: false,
        present: now,
        missing: None,
        trashed: None,
    }
}
