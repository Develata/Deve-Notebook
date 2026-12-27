//! A first request that was rejected, and the records that replace it (P7, "A rejected first
//! genesis"). `tests/cli_genesis.rs` has the command; here are the states that no command
//! makes, and every step of a publication.

use super::*;
use crate::{
    identity_store::Direct,
    steps::break_syncs,
    test_support::{forget_synced, is_durable, killed_at_every_checkpoint, observed, worker},
};

fn direct() -> Direct<'static> {
    Direct {
        options: Options::default(),
        clock: NOW,
    }
}

impl Paths {
    fn recover(&self) -> Result<(RepoId, u32), InitError> {
        let progress = Progress::default();
        let options = UnlockOptions::STANDARD;
        let give = &mut |receipt: &Receipt| receipt.state != ReceiptState::Committed;
        super::super::init::recover(
            direct(),
            &self.places(),
            &mut asked,
            options,
            &progress,
            give,
        )
    }

    /// Freeze the first request, and send nothing.
    fn freeze(&self) {
        let out = self.run(Mode::Create {
            person: None,
            device: None,
            presenter: &mut |_| Err(crate::init::CardRefused),
        });
        assert!(matches!(out, Err(InitError::Card(_))), "{out:?}");
    }

    fn active(&self) -> (PathBuf, Vec<u8>) {
        let name = |n: u32| match n {
            0 => self.config.join("init.request"),
            n => self.config.join(format!("init.recovery.{n}")),
        };
        let last = (0..).take_while(|n| name(*n).exists()).last().unwrap();
        (name(last), fs::read(name(last)).unwrap())
    }

    /// Settle something else under the active request's key, ID and digest.
    fn settle_instead(&self, digest: impl FnOnce(&mut [u8; 32]), frame: &[u8]) -> Settlement {
        let entry = entry_of(&self.active().1);
        let mut asked = entry.digest();
        digest(&mut asked);
        let mut store = open(&self.store, &root(1));
        let answer = store
            .settle_signed_entry(entry.key(), store.repo(), asked, &[frame], NOW)
            .unwrap();
        store.close().unwrap();
        answer
    }

    fn reject(&self) {
        let answer = self.settle_instead(|_| {}, b"bad frame");
        assert!(matches!(
            answer,
            Settlement::Receipt(receipt) if receipt.state != ReceiptState::Committed
        ));
    }

    fn grants(&self) -> usize {
        let store = open(&self.store, &root(1));
        let grants = store.ops().unwrap().len();
        store.close().unwrap();
        grants
    }
}

/// The request of a record of either version, which this reads on its own.
fn entry_of(record: &[u8]) -> Entry {
    match record[..2] {
        [0, 1] => super::recovery::record_entry(record),
        [0, 2] => {
            let first = [&[0, 1], &record[38..record.len() - 32]].concat();
            let checksum = deve_model::request::record_checksum(&first);
            super::recovery::record_entry(&[&first[..], &checksum].concat())
        }
        _ => panic!("another version"),
    }
}

fn grant_of(record: &[u8]) -> Grant {
    let entry = entry_of(record);
    let op = deve_ledger::decode_frame(&entry.frames()[0]);
    match op.unwrap().0.op.payload {
        Payload::Grant(grant) => grant,
        other => panic!("{other:?}"),
    }
}

fn kinds(grant: &Grant) -> Vec<(ActorKind, &str)> {
    let mut kinds: Vec<_> = (grant.authors.iter())
        .map(|author| (author.kind, author.label.as_str()))
        .collect();
    kinds.sort_by_key(|(kind, _)| *kind != ActorKind::Person);
    kinds
}

/// D121: `init` names a person and an external editor. A record from before that names the
/// person alone. It is settled as it is, and one that replaces it names both.
#[test]
fn a_record_with_the_person_alone_is_still_good() {
    for rejected in [false, true] {
        fixtures(2, 1);
        let tmp = TempDir::new().unwrap();
        let p = Paths::new(tmp.path());
        p.freeze();
        let both = [
            (ActorKind::Person, "owner"),
            (ActorKind::ExternalEditor, "local-device"),
        ];
        let made = grant_of(&p.record());
        assert_eq!(kinds(&made), both);
        assert!(made.authors[0].actor < made.authors[1].actor);
        assert!(
            made.authors
                .iter()
                .all(|author| author.actor != ActorId::ROOT)
        );

        let entry = entry_of(&p.record());
        let mut op = deve_ledger::decode_frame(&entry.frames()[0]).unwrap().0.op;
        let Payload::Grant(grant) = &mut op.payload else {
            panic!("a grant")
        };
        grant
            .authors
            .retain(|author| author.kind == ActorKind::Person);
        let person = grant.authors[0].actor;
        let old = Entry::new(p.pin(), entry.key(), vec![frame(&op, 1)]).unwrap();
        let old = super::initialization::record_bytes(&p.store, &old, None);
        fs::write(p.config.join("init.request"), &old).unwrap();

        if rejected {
            p.reject();
            assert_eq!(p.recover().unwrap(), (p.pin(), 1));
            assert_eq!(kinds(&grant_of(&p.active().1)), both);
        }
        let Initialized::Created { actor, editor, .. } = p.create().unwrap() else {
            panic!("create")
        };
        assert_eq!((actor == person, editor.is_some()), (!rejected, rejected));
        assert_eq!(p.record(), old);
        assert_eq!(p.grants(), 1);
    }
}

/// Only a rejection of the very request lets another one take its place.
#[test]
fn the_chain_goes_on_past_a_rejection_only() {
    for case in 0..4 {
        fixtures(2, 1);
        let tmp = TempDir::new().unwrap();
        let p = Paths::new(tmp.path());
        p.freeze();
        match case {
            // The host does not know it.
            0 => {}
            // It waits.
            1 => {
                let pin = p.pin();
                let missing = OpId::from_u64(987);
                let parked = move_frame(pin, 2, person(), missing, &[], 1);
                let answer = p.settle_instead(|_| {}, &parked);
                assert!(matches!(answer, Settlement::Waiting { .. }));
            }
            // Its ID stands for another request, which was rejected.
            2 => {
                let answer = p.settle_instead(|digest| digest[0] ^= 1, b"bad frame");
                assert!(matches!(answer, Settlement::Receipt(_)));
            }
            _ => drop(created(p.create().unwrap())),
        }
        let before = p.active();
        let signed = signatures();
        let out = p.recover();
        assert!(
            matches!(out, Err(InitError::InitNotRejected)),
            "{case}: {out:?}"
        );
        assert_eq!((p.active(), signatures()), (before, signed), "{case}");
    }
}

/// Recover a rejected request, and let `init` send the one that replaced it.
fn act(scratch: &Path) {
    forget_synced();
    fixtures(2, 1);
    let p = Paths::new(scratch);
    assert_eq!(p.recover().unwrap(), (p.pin(), 1));
    // With the directory that it is in, which whoever made it may not have made durable.
    assert!(is_durable(scratch, &p.active().0, true));
    created(p.create().unwrap());
}

/// `cli_genesis_recovery_kill`, at every step of the publication too.
#[test]
fn a_killed_recovery() {
    if let Some((scratch, _)) = worker() {
        return act(&scratch);
    }
    killed_at_every_checkpoint(
        "identity_tests::rejected::a_killed_recovery",
        |scratch| {
            fixtures(2, 1);
            let p = Paths::new(scratch);
            p.freeze();
            p.reject();
            forget_synced();
        },
        act,
        |scratch, stage| {
            fixtures(2, 1);
            let p = Paths::new(scratch);
            let first = p.record();
            let (_, active) = p.active();
            let replaced = active != first;
            if !replaced {
                assert_eq!(p.grants(), 0, "{stage}");
                let out = p.create();
                assert!(
                    matches!(out, Err(InitError::Settlement(_))),
                    "{stage}: {out:?}"
                );
                assert_eq!(p.recover().unwrap().1, 1, "{stage}");
            } else {
                // Whole, and bound to the one before it.
                assert_eq!(kinds(&grant_of(&active)).len(), 2, "{stage}");
                let out = p.recover();
                assert!(
                    matches!(out, Err(InitError::InitNotRejected)),
                    "{stage}: {out:?}"
                );
            }
            created(p.create().unwrap());
            assert_eq!((p.record(), p.grants()), (first, 1), "{stage}");
            // No leftover stays once somebody has published there again.
            let left = fs::read_dir(&p.config).unwrap();
            let left = left.map(|file| file.unwrap().file_name().into_string().unwrap());
            assert!(
                left.into_iter().all(|name| !name.ends_with(".tmp")),
                "{stage}"
            );
        },
    );
}

/// An fsync of the publication fails: of the record's bytes, or of its name. Then the command
/// fails, and the next one goes on from what is there, once that is durable.
#[test]
fn a_recovery_on_a_disk_that_fails() {
    for (stage, published) in [("temp-created", false), ("linked", true)] {
        fixtures(2, 1);
        let tmp = TempDir::new().unwrap();
        let p = Paths::new(tmp.path());
        p.freeze();
        p.reject();
        let first = p.active();
        let config = p.config.clone();
        let broken = move |at: &str| {
            if at == stage {
                let files = fs::read_dir(&config)
                    .unwrap()
                    .map(|file| file.unwrap().path());
                match files
                    .into_iter()
                    .find(|path| path.extension() == Some("tmp".as_ref()))
                {
                    Some(temp) if !published => break_syncs(&temp),
                    _ => break_syncs(&config),
                }
            }
        };
        let out = observed(broken, || p.recover());
        assert!(matches!(out, Err(InitError::Io(_))), "{stage}: {out:?}");
        assert_eq!(p.active() != first, published, "{stage}");
        if !published {
            assert_eq!(p.recover().unwrap(), (p.pin(), 1));
        }
        // A new process, which knows of nothing that is durable.
        forget_synced();
        let active = p.active().0;
        let made = p.run(Mode::Create {
            person: None,
            device: None,
            presenter: &mut |_| {
                assert!(is_durable(&p.config, &active, false), "{stage}");
                Ok(Presented::Shown)
            },
        });
        created(made.unwrap());
        assert_eq!(p.grants(), 1, "{stage}");
    }
}
