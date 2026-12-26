//! N9's differential test: the ledger's own `Store::identity_author` against
//! the IPC feeder (`AuthorRows`) over the rows `identity.grants` would send.
//! Both use one accumulator, so the ledger's answer is also compared with the
//! rule as it is stated, on the two sets of actors ([`Named`]).
//! The rows come from the store's own cut, are shuffled and re-split, and a
//! revocation may come before the grant it names or name no grant at all.
use super::*;
use crate::{
    entries,
    identity_store::{AuthorRow, AuthorRows},
};
use deve_ledger::store::identity::AuthorRead;
use std::collections::BTreeSet;

/// A small deterministic generator; the test needs reproducible variety only.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i as u64 + 1) as usize);
        }
    }
}

fn rows_of(s: &Store, key: SignerKey) -> Vec<AuthorRow> {
    let cut = s.identity_cut(&Cut::Tip, Grants::Key(key)).unwrap();
    let mut rows = Vec::new();
    for g in cut.grants {
        rows.push(AuthorRow::Grant {
            id: g.id,
            authors: g.grant.authors.iter().map(|a| (a.actor, a.kind)).collect(),
        });
        for _ in &g.revocations {
            rows.push(AuthorRow::Revocation { grant: g.id });
        }
    }
    rows
}

/// The wire may slice a grant's authors over several fragments of one row, each
/// repeating the grant's ID, a slice possibly empty. Cut every grant into one
/// fragment per author and an empty one, and put the fragments in any order.
fn sliced(rows: &[AuthorRow], rng: &mut Lcg) -> Vec<AuthorRow> {
    let mut out = Vec::new();
    for row in rows {
        match row {
            AuthorRow::Grant { id, authors } => {
                out.push(AuthorRow::Grant {
                    id: *id,
                    authors: Vec::new(),
                });
                out.extend(authors.iter().map(|&author| AuthorRow::Grant {
                    id: *id,
                    authors: vec![author],
                }));
            }
            revocation => out.push(revocation.clone()),
        }
    }
    rng.shuffle(&mut out);
    out
}

/// Whom a key's unrevoked grants name as external editors, and whom as
/// anything else.
#[derive(Default)]
struct Named {
    live: bool,
    editors: BTreeSet<ActorId>,
    others: BTreeSet<ActorId>,
}

impl Named {
    fn at_tip(s: &Store, key: SignerKey) -> Self {
        let mut named = Self::default();
        let cut = s.identity_cut(&Cut::Tip, Grants::Key(key)).unwrap();
        for g in cut.grants.iter().filter(|g| g.revocations.is_empty()) {
            named.live = true;
            for a in &g.grant.authors {
                match a.kind {
                    ActorKind::ExternalEditor => named.editors.insert(a.actor),
                    _ => named.others.insert(a.actor),
                };
            }
        }
        named
    }

    /// The only other actor, unless it is an external editor too.
    fn read(&self) -> AuthorRead {
        let mut others = self.others.iter().copied();
        let author = match (others.next(), others.next()) {
            (Some(one), None) if !self.editors.contains(&one) => Some(one),
            _ => None,
        };
        AuthorRead {
            has_grant: self.live,
            author,
        }
    }
}

fn feed(rows: &[AuthorRow]) -> AuthorRead {
    let mut feeder = AuthorRows::default();
    for row in rows {
        feeder.push(row.clone());
    }
    feeder.read()
}

#[test]
fn author_rows_agree_with_the_ledger_on_random_histories() {
    let root = root(1);
    let signer = RootSigner::new(&root);
    let keys = [who(3), who(4), who(9)];
    // Which corners the histories reached, so the test cannot pass vacuously.
    let (mut none, mut one, mut many, mut revocation_mattered) = (0, 0, 0, 0);
    let (mut beside_an_editor, mut editors_alone, mut both_kinds) = (0, 0, 0);
    for seed in 0..24u64 {
        let mut rng = Lcg(seed + 1);
        let dir = TempDir::new().unwrap();
        let mut s = db(dir.path(), &root);
        submit(&mut s, 2, 1, vec![first(&root, 2, 1)]);
        let mut n = 2;
        let mut grants = Vec::new();
        for _ in 0..1 + rng.below(6) {
            let device = 3 + rng.below(2) as u8;
            let mut actors: Vec<u64> = (0..1 + rng.below(2)).map(|_| 10 + rng.below(3)).collect();
            actors.sort_unstable();
            actors.dedup();
            let mut grant = rights(device, ActorId::from_u64(actors[0]));
            grant.authors = actors
                .iter()
                .map(|&a| AuthorEntry {
                    actor: ActorId::from_u64(a),
                    kind: match rng.below(5) {
                        0 | 1 => ActorKind::ExternalEditor,
                        2 => ActorKind::Agent,
                        _ => ActorKind::Person,
                    },
                    label: "a".into(),
                })
                .collect();
            let entry = entries::grant(
                &s,
                &signer,
                key(2, n),
                &Cut::Tip,
                IntentId::from_u64(n),
                grant,
            )
            .unwrap();
            committed(s.settle(&entry, NOW).unwrap());
            grants.push(id(&entry.frames()[0]));
            n += 1;
        }
        for &g in &grants {
            // None, one, or two revocations of the same grant.
            for _ in 0..[0, 0, 1, 2][rng.below(4) as usize] {
                let entry = entries::revoke_grant(
                    &s,
                    &signer,
                    key(2, n),
                    &Cut::Tip,
                    IntentId::from_u64(n),
                    Revocation {
                        grant: g,
                        reason: if rng.below(2) == 0 {
                            RevocationReason::Revoked
                        } else {
                            RevocationReason::LeaseExpired
                        },
                    },
                )
                .unwrap();
                committed(s.settle(&entry, NOW).unwrap());
                n += 1;
            }
        }
        for key in keys {
            let expected = s.identity_author(key).unwrap();
            let named = Named::at_tip(&s, key);
            assert_eq!(named.read(), expected, "seed {seed} key {key:?}");
            if !named.editors.is_empty() {
                match named.others.len() {
                    0 => editors_alone += 1,
                    1 if expected.author.is_some() => beside_an_editor += 1,
                    1 => both_kinds += 1,
                    _ => {}
                }
            }
            let rows = rows_of(&s, key);
            let live_only: Vec<_> = rows
                .iter()
                .filter(|r| matches!(r, AuthorRow::Grant { .. }))
                .cloned()
                .collect();
            if feed(&live_only) != expected {
                revocation_mattered += 1;
            }
            match (expected.has_grant, expected.author) {
                (false, _) => none += 1,
                (true, Some(_)) => one += 1,
                (true, None) => many += 1,
            }
            let mut order = rows.clone();
            for round in 0..8 {
                match round {
                    0 => {}
                    1 => order.reverse(),
                    _ => rng.shuffle(&mut order),
                }
                assert_eq!(feed(&order), expected, "seed {seed} key {key:?} {order:?}");
                // A revocation of a grant no row names changes nothing.
                let mut feeder = AuthorRows::default();
                feeder.push(AuthorRow::Revocation {
                    grant: OpId::from_u64(987_654),
                });
                for row in &order {
                    feeder.push(row.clone());
                }
                assert_eq!(feeder.read(), expected);
                let cut = sliced(&order, &mut rng);
                assert_eq!(feed(&cut), expected, "seed {seed} sliced {cut:?}");
            }
        }
        s.close().unwrap();
    }
    assert!(none > 0 && one > 0 && many > 0, "{none} {one} {many}");
    assert!(revocation_mattered > 0, "revocations never changed a read");
    assert!(
        beside_an_editor > 0 && editors_alone > 0 && both_kinds > 0,
        "{beside_an_editor} {editors_alone} {both_kinds}"
    );
}

/// The corners a random history may miss: several single-author grants of
/// one actor and then of another, one revoked, all revoked.
#[test]
fn author_rows_agree_with_the_ledger_step_by_step() {
    let root = root(1);
    let signer = RootSigner::new(&root);
    let dir = TempDir::new().unwrap();
    let mut s = db(dir.path(), &root);
    submit(&mut s, 2, 1, vec![first(&root, 2, 1)]);
    let (a, b) = (ActorId::from_u64(10), ActorId::from_u64(11));
    let target = who(3);
    let mut rng = Lcg(7);
    let mut n = 2;
    let mut grants = Vec::new();
    let check = |s: &Store, step: &str, rng: &mut Lcg| -> AuthorRead {
        let expected = s.identity_author(target).unwrap();
        let rows = rows_of(s, target);
        let mut back = rows.clone();
        back.reverse();
        assert_eq!(feed(&rows), expected, "{step}");
        assert_eq!(feed(&back), expected, "{step} reversed");
        assert_eq!(feed(&sliced(&rows, rng)), expected, "{step} sliced");
        expected
    };
    for (actor, step) in [(a, "A"), (a, "A+A"), (b, "A+A+B")] {
        let entry = entries::grant(
            &s,
            &signer,
            key(2, n),
            &Cut::Tip,
            IntentId::from_u64(n),
            rights(3, actor),
        )
        .unwrap();
        committed(s.settle(&entry, NOW).unwrap());
        grants.push(id(&entry.frames()[0]));
        n += 1;
        let read = check(&s, step, &mut rng);
        assert!(read.has_grant);
        // The second actor makes the author ambiguous; one actor does not.
        assert_eq!(read.author.is_some(), step != "A+A+B", "{step}");
    }
    for (which, step, author) in [
        (2, "B revoked", Some(a)),
        (0, "one A revoked", Some(a)),
        (1, "all revoked", None),
    ] {
        let entry = entries::revoke_grant(
            &s,
            &signer,
            key(2, n),
            &Cut::Tip,
            IntentId::from_u64(n),
            Revocation {
                grant: grants[which],
                reason: RevocationReason::Revoked,
            },
        )
        .unwrap();
        committed(s.settle(&entry, NOW).unwrap());
        n += 1;
        let read = check(&s, step, &mut rng);
        assert_eq!(read.has_grant, author.is_some(), "{step}");
        assert_eq!(read.author, author, "{step}");
    }
    s.close().unwrap();
}
