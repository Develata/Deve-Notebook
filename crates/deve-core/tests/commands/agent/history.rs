//! Derive binds and signing decisions solely from the input statements,
//! the held keys and the clock. Compare with fresh and delayed commands.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

struct Statement {
    id: OpId,
    device: &'static str,
    authors: Vec<(ActorId, ActorKind)>,
    lease: u64,
    revoked: bool,
}

fn issue(
    engine: &mut Engine,
    n: u64,
    device: &'static str,
    authors: Vec<(ActorId, ActorKind)>,
    lease: u64,
) -> Statement {
    let id = grant_to(engine, n, device, &authors, lease);
    Statement {
        id,
        device,
        authors,
        lease,
        revoked: false,
    }
}

// Expiration affects signing only. Ignore revoked grants for uniqueness.
fn default_author(history: &[Statement], device: &str) -> Option<ActorId> {
    let actors: BTreeSet<_> = history
        .iter()
        .filter(|g| !g.revoked && g.device == device)
        .flat_map(|g| &g.authors)
        .filter_map(|&(id, kind)| (kind != ExternalEditor).then_some(id))
        .collect();
    if actors.len() != 1 {
        return None;
    }
    actors.first().copied()
}

// The kind check also considers other keys and revoked grants.
fn disqualifies(g: &Statement, who: ActorId) -> bool {
    g.authors
        .iter()
        .any(|&(id, kind)| id == who && kind != Agent)
}

fn author(history: &[Statement], device: &str, held: bool) -> Option<ActorId> {
    if !held {
        return None;
    }
    let who = default_author(history, device)?;
    (!history.iter().any(|g| disqualifies(g, who))).then_some(who)
}

// Count only a two-author grant that alone rules out the unique default.
// Grants reach the ledger sorted by actor ID, whatever order we issued.
fn decisive_position(history: &[Statement], device: &str) -> Option<&'static str> {
    let who = default_author(history, device)?;
    let mut bad = history.iter().filter(|g| disqualifies(g, who));
    let only = bad.next()?;
    if bad.next().is_some() || only.authors.len() != 2 {
        return None;
    }
    Some(if only.authors.iter().any(|&(id, _)| id < who) {
        "second author decides"
    } else {
        "first author decides"
    })
}

// All test grants cover tree creation on main. They have no parents,
// so the eligible grant with the least ID wins. If none qualifies,
// a revoked alternative takes precedence over expiry (S2 §2.6).
fn signing(
    history: &[Statement],
    device: &str,
    who: ActorId,
    ms: u64,
) -> Result<(OpId, usize), Code> {
    let mut reason = Code::SigningRefusedLeaseExpired;
    let mut eligible = Vec::new();
    for g in history {
        if g.device != device || !g.authors.iter().any(|&(id, _)| id == who) {
            continue;
        }
        if g.revoked {
            reason = Code::SigningRefusedRevoked;
        } else if g.lease == 0 || ms < 1000 * g.lease {
            eligible.push(g.id);
        }
    }
    let n = eligible.len();
    eligible.into_iter().min().map(|id| (id, n)).ok_or(reason)
}

fn actor_at(n: usize) -> ActorId {
    ActorId::from_u64(50 + n as u64)
}

// External editors sort on both sides of the six actors (50 to 55).
fn editor(n: usize) -> (ActorId, ActorKind) {
    (ActorId::from_u64([49, 60, 61][n]), ExternalEditor)
}

fn random_grant(
    engine: &mut Engine,
    device: &'static str,
    step: u8,
    ms: u64,
    pick: &mut impl FnMut(usize) -> usize,
) -> Statement {
    const KINDS: [ActorKind; 10] = [
        Agent,
        Agent,
        Agent,
        Agent,
        Agent,
        Agent,
        Person,
        ExternalEditor,
        Peer,
        Plugin,
    ];
    let target = if pick(6) == 0 { "S" } else { device };
    let a = pick(6);
    let mut authors = vec![(actor_at(a), KINDS[pick(KINDS.len())])];
    if pick(2) == 0 {
        // Often keep just one default despite the additional author.
        authors.push(if pick(3) == 0 {
            (actor_at((a + 1 + pick(5)) % 6), KINDS[pick(KINDS.len())])
        } else {
            editor(pick(3))
        });
    }
    let lease = match pick(5) {
        0 => 0,
        delta => ms / 1000 + delta as u64 - 1,
    };
    issue(engine, 700 + u64::from(step), target, authors, lease)
}

struct Binding {
    session: Session,
    held: bool,
    author: Option<ActorId>,
    removed: bool,
}

fn bind(e: &mut Engine, history: &[Statement], d: &str, held: bool) -> Binding {
    let author = author(history, d, held);
    let session = e.open_session(key(d)).unwrap();
    assert_eq!(session.author(), author);
    Binding {
        session,
        held,
        author,
        removed: false,
    }
}

struct Model {
    history: Vec<Statement>,
    present: [bool; 2],
    ms: u64,
}

impl Model {
    fn start(e: &mut Engine) -> Self {
        let history = KEYS
            .iter()
            .enumerate()
            .map(|(i, &d)| {
                issue(
                    e,
                    690 + i as u64,
                    d,
                    vec![(actor_at(i), Agent), editor(i)],
                    if i == 0 { 2 } else { 0 },
                )
            })
            .collect();
        devices(e);
        let ms = 1_999;
        e.test_set_clock(Box::new(move || Some(ms)));
        Self {
            history,
            present: [true; 2],
            ms,
        }
    }

    fn change(
        &mut self,
        e: &mut Engine,
        i: usize,
        step: u8,
        pick: &mut impl FnMut(usize) -> usize,
    ) {
        let action = pick(12);
        if action == 0 || (!self.present[i] && action < 7) {
            self.present[i] = !self.present[i];
            install(e, self.present);
        } else if action < 3 {
            self.ms = (self.ms / 1000 + 1 + pick(3) as u64) * 1000;
        } else if action < 7 && self.history.iter().any(|g| !g.revoked) {
            let mut live: Vec<_> = self.history.iter_mut().filter(|g| !g.revoked).collect();
            let n = pick(live.len());
            let g = &mut live[n];
            admit(e, &signed(&revoke(g.id), "R"));
            g.revoked = true;
        } else {
            self.history
                .push(random_grant(e, KEYS[i], step, self.ms, pick));
        }
        let ms = self.ms;
        e.test_set_clock(Box::new(move || Some(ms)));
    }

    fn current(&self, i: usize) -> Option<ActorId> {
        author(&self.history, KEYS[i], self.present[i])
    }

    fn decide(&self, i: usize, bound: &Binding) -> Result<(OpId, usize), Code> {
        if !bound.held {
            return Err(Code::CommandNeedsHostSession);
        }
        let who = bound
            .author
            .filter(|&a| self.current(i) == Some(a))
            .ok_or(Code::AuthorNotBound)?;
        signing(&self.history, KEYS[i], who, self.ms)
    }
}

pub(super) fn compare() {
    let mut counts = BTreeMap::new();
    let mut count = |what: &'static str| *counts.entry(what).or_insert(0usize) += 1;
    // Use short histories so some actors stay eligible. A single non-agent
    // entry rules out that actor forever, even if the grant is revoked.
    for seed in 1..=24_u64 {
        let db = Db::host();
        let mut e = db.engine();
        let mut model = Model::start(&mut e);
        let mut bindings = KEYS.map(|d| bind(&mut e, &model.history, d, true));
        let mut state = seed;
        let mut pick = |n: usize| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 32) as usize % n
        };
        for step in 1..=24_u8 {
            let i = pick(2);
            let d = KEYS[i];
            let bound = &mut bindings[i];
            if pick(3) == 0 {
                *bound = bind(&mut e, &model.history, d, model.present[i]);
            }
            let could_sign = model.decide(i, bound).is_ok();
            model.change(&mut e, i, step, &mut pick);
            bound.removed |= !model.present[i];
            for (j, device) in KEYS.into_iter().enumerate() {
                let expected = model.current(j);
                assert_eq!(
                    e.open_session(key(device)).unwrap().author(),
                    expected,
                    "fresh {seed} {step} {device}"
                );
                if model.present[j]
                    && expected.is_none()
                    && let Some(position) = decisive_position(&model.history, device)
                {
                    count(position);
                }
            }
            let now = model.current(i);
            let who = bound.author.or(now).unwrap_or(actor("P"));
            let verdict = model.decide(i, bound);
            let answer = attempt(&mut e, &bound.session, step, who, verdict.err());
            match verdict {
                Ok((grant, n)) => {
                    if n > 1 {
                        count("multiple eligible grants");
                    }
                    let r = answer.unwrap();
                    assert_eq!(
                        op(&e, r.inline_ops[0].id).grant,
                        Some(grant),
                        "grant {seed} {step}"
                    );
                    count("committed");
                    if bound.removed {
                        count("committed after return");
                    }
                }
                Err(Code::CommandNeedsHostSession) if now.is_some() => count("unheld at bind"),
                Err(Code::AuthorNotBound) => match (bound.author, now) {
                    (Some(_), Some(_)) => count("changed"),
                    (None, Some(_)) => count("late"),
                    (Some(_), None) if !model.present[i] => count("removed"),
                    (Some(_), None) => count("lost"),
                    (None, None) => (),
                },
                Err(Code::SigningRefusedLeaseExpired) => {
                    count("expired");
                    if could_sign
                        && model.history.iter().any(|g| {
                            g.device == d
                                && !g.revoked
                                && g.lease * 1000 == model.ms
                                && g.authors.contains(&(who, Agent))
                        })
                    {
                        count("expired at boundary while bound");
                    }
                }
                Err(Code::SigningRefusedRevoked) => count("revoked before expired"),
                _ => (),
            }
        }
    }
    println!("{counts:?}");
    for case in [
        "late",
        "lost",
        "changed",
        "committed",
        "expired at boundary while bound",
        "multiple eligible grants",
        "first author decides",
        "second author decides",
        "removed",
        "committed after return",
        "unheld at bind",
        "revoked before expired",
    ] {
        assert!(counts.contains_key(case), "uncovered: {case}");
    }
}
