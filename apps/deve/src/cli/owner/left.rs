//! What a device can still write with once its revocation is settled (S2 §6.2, "The final
//! check").

use crate::{
    entries::{self, EntryError},
    identity_store::IdentityStore,
    journal::{
        EntryId, Head, Journal, Listed, Patience, Want,
        step::{End, Role},
    },
};
use deve_ledger::store::RequestStatus;
use deve_local::state::StateError;
use deve_model::{OpId, SignerKey};
use std::time::Duration;

/// An entry that another process works on is one without a receipt.
const AT_ONCE: Patience = Patience::For(Duration::ZERO);

/// What the check found.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Left {
    /// The device's live grants that the revocation did not cover.
    pub outside: Vec<OpId>,
    /// Its live grants that the revocation covered and did not spare. Each had a revocation
    /// that committed, this one or another: the store went back to before it.
    pub live_again: Vec<OpId>,
    /// The entries of a `grant` to it that have no terminal receipt now.
    pub journal: Vec<EntryId>,
}

/// Why the check came to nothing.
#[derive(Debug, thiserror::Error)]
pub enum Unchecked {
    /// The journal could not be read, or made durable.
    #[error(transparent)]
    State(#[from] StateError),
    /// The store gave no answer.
    #[error(transparent)]
    Store(#[from] EntryError),
}

/// The device whose rights are looked for.
pub struct Device<'a> {
    /// Its key.
    pub key: SignerKey,
    /// Its grants that the revocation is of, in ID order.
    pub covered: &'a [OpId],
    /// Those of them that it left as they were, since the host rejected a part, in ID order.
    pub spared: &'a [OpId],
}

/// Look once. `grants` knows an entry that can give the device rights, and `here` one of this
/// store, which asks under the key `asks`. The order counts: a `grant` that nobody sent yet
/// is seen in the journal, or is in the store by the time that is read. The fsync comes
/// between the two (D103): an entry whose removal is not durable could be back after a power
/// loss, and a restored store would take its grant again.
pub fn left(
    from: &mut Journal<'_>,
    grants: impl Fn(&Head) -> bool,
    here: impl Fn(&Head) -> bool,
    store: &impl IdentityStore,
    asks: SignerKey,
    device: &Device<'_>,
) -> Result<Left, Unchecked> {
    let mut journal = Vec::new();
    for Listed { id, head } in from.look()?.entries {
        if !head.as_ref().is_some_and(&grants) {
            continue;
        }
        let settled = match from.work(id, Role::List, AT_ONCE).run()? {
            Want::End(End::Gone) => true,
            Want::Status(entry) if here(&entry.head) && entry.head.key.creating_key == asks => {
                let status = store.status(entry.head.key, entry.head.digest);
                matches!(status.map_err(EntryError::from)?, RequestStatus::Receipt(_))
            }
            // Another process has it, or it can be asked about nowhere from here.
            _ => false,
        };
        if !settled {
            journal.push(id);
        }
    }
    from.sync()?;
    let is_in = |grants: &[OpId], grant: &OpId| grants.binary_search(grant).is_ok();
    let live = entries::live(store, device.key)?.into_iter();
    let (mut live_again, outside): (Vec<_>, _) =
        live.partition(|grant| is_in(device.covered, grant));
    live_again.retain(|grant| !is_in(device.spared, grant));
    Ok(Left {
        outside,
        live_again,
        journal,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        identity_store::{CutError, Entry, SeamCut, SeamError, SeamGrant, SubmitError},
        journal::{Action, GRANT, Target, TargetKind},
        test_support::is_durably_gone,
    };
    use deve_ledger::store::{
        Clock, Receipt, ReceiptState, Settlement,
        codec::RequestKey,
        identity::{AuthorRead, Cut, Grants},
    };
    use deve_local::state::StateRoot;
    use deve_model::{Frontier, RepoId, request::RequestV1};
    use std::{cell::RefCell, fs, path::PathBuf};

    const REPO: RepoId = RepoId([1; 32]);
    const HERE: &[u8] = b"/store";
    const DEVICE: SignerKey = SignerKey([8; 32]);
    const KEY: SignerKey = SignerKey([2; 32]);

    /// A store that is told what it knows. `asked` sees each question before its answer.
    struct Told<F> {
        settled: Vec<u8>,
        live: Vec<OpId>,
        asked: RefCell<F>,
    }

    impl<F: FnMut(Option<u8>)> IdentityStore for Told<F> {
        fn status(&self, key: RequestKey, digest: [u8; 32]) -> Result<RequestStatus, SeamError> {
            let number = key.request_id[0];
            (self.asked.borrow_mut())(Some(number));
            assert_eq!(key.creating_key, KEY, "nobody can ask about another key's");
            if !self.settled.contains(&number) {
                return Ok(RequestStatus::Unknown);
            }
            Ok(RequestStatus::Receipt(Receipt {
                repo: REPO,
                key,
                digest,
                state: ReceiptState::Committed,
                op_count: 0,
                detail_tag: 0,
                detail_bytes: 0,
                fingerprint: [0; 32],
                inline_ops: Vec::new(),
                inline_detail: None,
            }))
        }

        fn cut(&self, at: &Cut, _: Grants) -> Result<SeamCut, CutError> {
            (self.asked.borrow_mut())(None);
            assert_eq!(*at, Cut::Tip);
            let grant = |&id: &OpId| SeamGrant {
                id,
                revocations: Vec::new(),
            };
            Ok(SeamCut {
                heads: Frontier::root(),
                grants: self.live.iter().map(grant).collect(),
            })
        }

        fn repo(&self) -> RepoId {
            REPO
        }
        fn empty(&self) -> Result<bool, SeamError> {
            unreachable!()
        }
        fn author(&self, _: SignerKey) -> Result<AuthorRead, SeamError> {
            unreachable!()
        }
        fn grant_admitted(&self, _: OpId) -> Result<bool, SeamError> {
            unreachable!()
        }
        fn settle(&mut self, _: &Entry, _: Clock<'_>) -> Result<Settlement, SubmitError> {
            unreachable!()
        }
        fn close(self) -> Result<(), SeamError> {
            unreachable!()
        }
    }

    struct Setup {
        _scratch: tempfile::TempDir,
        root: StateRoot,
    }

    impl Setup {
        fn new() -> Self {
            let scratch = tempfile::tempdir().unwrap();
            let path = scratch.path().canonicalize().unwrap().join("state");
            Self {
                root: StateRoot::open(&path).unwrap(),
                _scratch: scratch,
            }
        }

        /// Leave a `grant` to `device`, made at `instance` under `key`.
        fn leave(&self, number: u8, device: SignerKey, instance: &[u8], key: SignerKey) -> EntryId {
            let action = Action {
                repo: REPO,
                instance: instance.to_vec(),
                method: GRANT.to_owned(),
                target: Some(Target {
                    kind: TargetKind::Grantee,
                    id: device.0.to_vec(),
                }),
                input: None,
            };
            let key = RequestKey {
                creating_key: key,
                request_id: [number; 16],
            };
            let request = RequestV1::signed_entry(REPO, &[b"frame"]).unwrap().encode();
            let mut journal = Journal::open(&self.root).unwrap();
            let mut work = journal.publish(&action, key, None, request).unwrap();
            assert!(matches!(work.run().unwrap(), Want::Send(_)));
            EntryId(key)
        }

        fn file(&self, id: EntryId) -> PathBuf {
            self.root.path("journal").join(format!("{id}.req"))
        }

        fn check(&self, store: &impl IdentityStore) -> Left {
            let device = Device {
                key: DEVICE,
                covered: &[1, 2, 3].map(|n| OpId([n; 32])),
                spared: &[OpId([1; 32])],
            };
            let to_it = |head: &Head| {
                head.method == GRANT && head.target.as_ref().is_some_and(|at| at.id == DEVICE.0)
            };
            let here = |head: &Head| head.instance == HERE;
            let mut journal = Journal::open(&self.root).unwrap();
            left(&mut journal, to_it, here, store, KEY, &device).unwrap()
        }
    }

    /// While the check runs, another process gives the result of a `grant` and unlinks its
    /// entry, and there is no fsync by the time that the store is read. An answer that
    /// nothing is left there has made it last (D103).
    #[test]
    fn what_is_gone_is_gone_for_good() {
        for meanwhile in [true, false] {
            let setup = Setup::new();
            if meanwhile {
                // The check asks about this one first, as it is older.
                setup.leave(1, DEVICE, HERE, KEY);
            }
            let file = setup.file(setup.leave(2, DEVICE, HERE, KEY));
            if !meanwhile {
                fs::remove_file(&file).unwrap();
            }
            crate::test_support::forget_synced();
            let store = Told {
                settled: vec![1],
                live: Vec::new(),
                asked: RefCell::new(|entry| match entry {
                    Some(1) => fs::remove_file(&file).unwrap(),
                    Some(_) => panic!("its entry is gone"),
                    None => assert!(is_durably_gone(&file), "read before the fsync"),
                }),
            };
            assert_eq!(setup.check(&store), Left::default());
            assert!(is_durably_gone(&file));
        }
    }

    /// Whatever has no receipt here and now is named, and so is a live grant that the
    /// revocation did not cover, or whose revocation is gone, whoever made that one.
    #[test]
    fn what_can_still_give_rights_is_named() {
        let setup = Setup::new();
        let settled = setup.leave(1, DEVICE, HERE, KEY);
        let unknown = setup.leave(2, DEVICE, HERE, KEY);
        let foreign = setup.leave(3, DEVICE, HERE, SignerKey([3; 32]));
        let elsewhere = setup.leave(4, DEVICE, b"/moved", KEY);
        let held = setup.leave(5, DEVICE, HERE, KEY);
        let damaged = setup.leave(6, DEVICE, HERE, KEY);
        setup.leave(7, SignerKey([9; 32]), HERE, KEY);
        let mut bytes = fs::read(setup.file(damaged)).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(setup.file(damaged), bytes).unwrap();
        // A command of its own works on this one.
        let mut other = Journal::open(&setup.root).unwrap();
        let mut work = other.work(held, Role::Same, AT_ONCE);
        assert!(matches!(work.run().unwrap(), Want::Status(_)));

        let mut asked = Vec::new();
        let store = Told {
            settled: vec![1, 3, 4, 5, 6, 7],
            live: vec![OpId([1; 32]), OpId([2; 32]), OpId([4; 32])],
            asked: RefCell::new(|entry| asked.extend(entry)),
        };
        let mut found = setup.check(&store);
        drop(store);
        found.journal.sort_by_key(|id| id.0.request_id);
        assert_eq!(found.outside, [OpId([4; 32])]);
        assert_eq!(found.live_again, [OpId([2; 32])]);
        assert_eq!(found.journal, [unknown, foreign, elsewhere, held, damaged]);
        asked.sort();
        assert_eq!(asked, [1, 2], "only what can be asked about here");
        assert!(setup.file(settled).exists(), "it only looks");
    }
}
