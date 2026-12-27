//! Each request has its own file and ledger identity. Project a run onto
//! one ID. Kill at every step of every publication and keep either image
//! of each dirty name. Continue the run from one of those cuts at random.
use super::*;
use crate::tree::Route;
use TreeState::*;

const SEED: u64 = 0x6b04_d156_8d97_0c2b;
struct Draw(u64);
impl Draw {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as usize % n
    }
}

#[derive(Clone, Default)]
struct Disk {
    file: Option<Vec<u8>>,
    record: bool,
}

// Publishing a rejection also has exactly one temporary name, a file
// flush, rename and directory barrier. Only the existence of its complete
// record matters here. Its streaming writer is tested in files::rejected.
fn cuts(id: RequestId, mut stable: Disk, next: Disk, unlink: bool) -> Vec<Disk> {
    let mut images = vec![stable.clone()];
    let mut temp = None;
    let mut forced = false;
    let mut dirty = None;
    replace(id, &[], unlink, |step| {
        match step {
            Step::Create => {
                temp = None;
                forced = false;
            }
            Step::Write { .. } => temp = Some(next.clone()),
            Step::Flush => {
                assert!(temp.is_some());
                forced = true;
            }
            Step::Publish => {
                assert!(forced, "a torn file could be published");
                dirty = Some(temp.take().unwrap());
            }
            Step::Remove(key) => {
                assert_eq!(key, id);
                dirty = Some(next.clone());
            }
            Step::Barrier => stable = dirty.take().expect("one dirty name"),
        }
        // Temporary names never belong to the inventory. No second
        // publication starts until the one dirty name has been forced.
        images.push(stable.clone());
        if let Some(visible) = &dirty {
            images.push(visible.clone());
        }
        Ok(())
    })
    .unwrap();
    assert!(
        dirty.is_none(),
        "no completed publication without a barrier"
    );
    images
}

struct Run {
    original: TreeEntry,
    bytes: Vec<u8>,
    disk: Disk,
    given: bool,
    stopped: bool,
    seen: Option<TreeState>,
    receipt: Option<TreeState>,
    queued: bool,
    effects: u32,
    peer: SignerKey,
    previous: bool,
}

impl Run {
    fn check(&self, image: &Disk) -> Option<TreeEntry> {
        let Some(file) = &image.file else {
            assert!(!self.given || self.seen.is_some(), "unseen end lost");
            return None;
        };
        let (row, request) = decode(file).expect("surviving file must be intact");
        assert_eq!(request, self.bytes);
        let mut expected = self.original.clone();
        expected.state = row.state.clone();
        assert_eq!(row, expected);
        let route = row.route(self.peer, &row.store, true);
        assert_ne!(route, Some(Route::Send), "no direct resend after a crash");
        if self.stopped {
            assert_ne!(row.state, Open);
        }
        if let Some(end) = &self.seen {
            if row.state == ShownUnknown {
                assert_eq!(end, &Unknown);
            } else {
                assert_eq!(end, &row.state, "two different ends");
            }
        }
        match &row.state {
            Done(_) | Refused(_) => {
                assert_eq!(self.receipt.as_ref(), Some(&row.state));
                if matches!(row.state, Refused(_)) {
                    assert!(image.record);
                }
            }
            Abandoned | Open => {
                if row.key == self.peer {
                    assert_eq!(route, Some(Route::Status));
                    if row.state == Abandoned {
                        assert_eq!(row.absent(), Route::End(NotCarriedOut));
                    }
                } else {
                    assert_eq!(route, Some(Route::End(Unknown)));
                }
            }
            NotCarriedOut => assert!(self.stopped),
            ShownUnknown => assert_eq!(self.seen, Some(Unknown)),
            Unknown => (),
            Held(_) => unreachable!(),
        }
        if row.state.is_end() || row.state == ShownUnknown {
            assert_eq!(route, None);
        }
        Some(row)
    }

    fn publish(&mut self, next: Disk, unlink: bool, kill: bool, rng: &mut Draw) -> bool {
        let mut images = cuts(self.original.id, self.disk.clone(), next, unlink);
        for image in &images {
            self.check(image);
        }
        self.disk = if kill {
            images.swap_remove(rng.below(images.len()))
        } else {
            images.pop().unwrap()
        };
        self.previous = kill;
        if let Some(r) = self.check(&self.disk) {
            self.given = true;
            self.stopped |= r.state == Abandoned;
        }
        !kill
    }

    fn change(&mut self, state: Option<TreeState>, kill: bool, rng: &mut Draw) -> bool {
        let mut disk = self.disk.clone();
        let unlink = state.is_none();
        disk.file = state.map(|state| {
            let mut row = self.original.clone();
            row.state = state;
            let mut file = vec![];
            encode(&mut file, &row, &self.bytes).unwrap();
            file
        });
        self.publish(disk, unlink, kill, rng)
    }

    fn settle(&mut self, refuse: bool) {
        // The host's receipt index is by (repo, key, ID). check() proves
        // that the command and digest have stayed identical.
        self.queued = false;
        if self.receipt.is_none() {
            self.receipt = Some(if refuse {
                Refused("NameExists".into())
            } else {
                self.effects += 1;
                Done(NodeId::from_u64(9))
            });
        }
    }

    fn step(&mut self, rng: &mut Draw, faults: bool) -> bool {
        let Some(row) = self.check(&self.disk) else {
            return true;
        };
        if row.state == ShownUnknown {
            return true;
        }
        let kill = faults && rng.below(4) == 0;
        if row.state.is_end() {
            if faults && rng.below(5) == 0 {
                return false;
            } // before the shell takes it
            assert_eq!(self.seen.get_or_insert(row.state.clone()), &row.state);
            let retain = (row.state == Unknown).then_some(ShownUnknown);
            self.change(retain, kill, rng);
            return false;
        }
        if faults {
            if self.queued && rng.below(3) == 0 {
                self.settle(rng.below(2) == 0);
            }
            match rng.below(12) {
                0 => {
                    self.previous = true;
                    return false;
                } // kill, then restart
                1 => {
                    self.peer = SignerKey([99; 32]);
                    self.previous = true;
                }
                2 | 3 if row.state == Open => {
                    self.change(Some(Abandoned), kill, rng);
                    return false;
                }
                _ => (),
            }
        }
        let Some(mut route) = row.route(self.peer, &row.store, self.previous) else {
            assert_eq!(row.state, Abandoned);
            self.previous = true; // a new connection is needed
            return false;
        };
        if route == Route::Status {
            if faults && rng.below(6) == 0 {
                return false;
            } // lost status
            route = self
                .receipt
                .clone()
                .map(Route::End)
                .unwrap_or_else(|| row.absent());
        }
        let end = match route {
            Route::Status => unreachable!(),
            Route::End(state) => state,
            Route::Send => {
                assert_eq!(row.key, self.peer);
                assert!(!self.stopped, "send after giving up");
                assert!(self.given);
                let cut = if faults { rng.below(7) } else { 6 };
                self.previous = true;
                if cut == 0 {
                    return false;
                } // lost before arrival
                if cut == 1 {
                    self.previous = false;
                    return false;
                } // passing error
                if cut == 2 {
                    self.queued = true;
                    return false;
                } // still queued on loss
                self.settle(cut <= 4);
                if cut == 3 || cut == 5 {
                    return false;
                } // answer lost
                self.receipt.clone().unwrap()
            }
        };
        if matches!(end, Refused(_)) {
            let mut record = self.disk.clone();
            record.record = true;
            if !self.publish(record, false, kill, rng) {
                return false;
            }
            if faults && rng.below(4) == 0 {
                self.previous = true;
                return false;
            }
        }
        self.change(Some(end), faults && rng.below(4) == 0, rng);
        false
    }
}

#[test]
fn one_effect_and_one_reported_end_through_random_restarts() {
    let mut rng = Draw(SEED);
    let mut outcomes = [0; 5];
    for i in 0..1024 {
        let (original, bytes) = sample((i % 255 + 1) as u8, REPO, create(NodeKind::Doc));
        let mut run = Run {
            peer: original.key,
            original,
            bytes,
            disk: Disk::default(),
            given: false,
            stopped: false,
            seen: None,
            receipt: None,
            queued: false,
            effects: 0,
            previous: false,
        };
        run.change(Some(Open), rng.below(4) == 0, &mut rng);
        // After the random prefix, give both sides a fair suffix with
        // no more cuts and a working host in the final namespace.
        let prefix = rng.below(24) + 1;
        assert!(
            (0..prefix + 8).any(|i| run.step(&mut rng, i < prefix)),
            "seed {SEED} trace {i}"
        );
        if run.queued {
            run.settle(false);
        } // D156 still permits this late effect
        assert!(run.effects <= 1);
        assert_eq!(run.seen.is_some(), run.given);
        assert!(run.check(&run.disk).is_none_or(|r| r.state == ShownUnknown));
        let which = match run.seen {
            None => 0,
            Some(Done(_)) => 1,
            Some(Refused(_)) => 2,
            Some(Unknown) => 3,
            Some(NotCarriedOut) => 4,
            _ => unreachable!(),
        };
        outcomes[which] += 1;
    }
    assert!(outcomes.into_iter().all(|n| n > 0), "{outcomes:?}");
}
