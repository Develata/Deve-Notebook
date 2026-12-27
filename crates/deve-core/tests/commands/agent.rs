//! D150. The bind and the command see different cuts. Only the agent's
//! own key may sign, and its chosen actor must still qualify at the latter.

use super::*;
use ActorKind::*;
use std::collections::BTreeSet;

fn authorize(
    e: &mut Engine,
    n: u64,
    device: &str,
    who: ActorId,
    kind: ActorKind,
    lease: u64,
) -> OpId {
    let mut op = grant(n, lease, Frontier::root());
    let Payload::Grant(g) = &mut op.payload else {
        unreachable!()
    };
    g.grantee = key(device);
    g.authors[0].actor = who;
    g.authors[0].kind = kind;
    admit(e, &signed(&op, "R"))
}

fn devices(e: &mut Engine) {
    e.set_agent_keys(|k| {
        ["D2", "D4"]
            .into_iter()
            .find(|d| key(d) == k)
            .map(|d| Box::new(Signer(d)) as Box<dyn DeviceSigner>)
    });
}

fn note(who: ActorId, n: u8, name: &str) -> RequestV1<'_> {
    RequestV1::command(
        repo("R1"),
        who,
        Command::DocCreate {
            parent: NodeId::ROOT,
            base: base(u64::from(n)),
            name,
        },
    )
    .unwrap()
}

fn attempt(
    e: &mut Engine,
    s: &Session,
    n: u8,
    who: ActorId,
    expected: Option<Code>,
) -> Option<Receipt> {
    let name = format!("note-{n}");
    let request = note(who, n, &name);
    let before = signatures();
    let answer = run_in(e, s, [n; 16], &request);
    let request_key = RequestKey {
        creating_key: s.key(),
        request_id: [n; 16],
    };
    if let Some(code) = expected {
        assert_eq!(answer, CommandSettlement::Unrecorded(code));
        assert_eq!(signatures(), before);
        absent(e, request_key, &request);
        return None;
    }
    let r = receipt(answer);
    assert_eq!(r.key, request_key);
    assert_eq!(r.state, ReceiptState::Committed);
    assert_eq!(signatures(), before + 1);
    persisted(e, &r);
    let made = op(e, r.inline_ops[0].id);
    assert_eq!((made.signer, made.author), (s.key(), who));
    Some(r)
}

#[test]
fn the_agent_signs_its_own_command_and_never_an_alias() {
    let db = Db::host();
    let mut e = db.engine();
    devices(&mut e);
    let a = actor("Ada");
    let before = e.open_session(key("D2")).unwrap();
    assert_eq!(before.author(), None);
    let first = authorize(&mut e, 400, "D2", a, Agent, 0);
    attempt(&mut e, &before, 1, a, Some(Code::AuthorNotBound));
    let bound = e.open_session(key("D2")).unwrap();
    assert_eq!(bound.author(), Some(a));
    attempt(&mut e, &bound, 1, actor("P"), Some(Code::AuthorNotBound));
    let r = attempt(&mut e, &bound, 1, a, None).unwrap();
    assert_eq!(op(&e, r.inline_ops[0].id).grant, Some(first));
    let b = BranchId([5; 16]);
    for command in [
        Command::BranchAliasPut {
            name: "branch",
            expected: None,
            to: b,
            intent: base(2).intent,
        },
        Command::BranchAliasRemove {
            name: "branch",
            expected: b,
            intent: base(3).intent,
        },
    ] {
        let request = RequestV1::command(repo("R1"), a, command).unwrap();
        assert_eq!(
            run_in(&mut e, &bound, [2; 16], &request),
            CommandSettlement::Unrecorded(Code::CommandNeedsHostSession)
        );
        absent(&e, req("D2", 2), &request);
    }
    admit(&mut e, &signed(&revoke(first), "R"));
    attempt(&mut e, &bound, 2, a, Some(Code::AuthorNotBound));
    let late = e.open_session(key("D2")).unwrap();
    assert_eq!(late.author(), None);
    // A recorded result precedes even a missing key. Neither opening a key
    // nor selecting an author is necessary to recover the answer.
    e.set_agent_keys(|_| panic!("reopen on replay"));
    for s in [bound, late] {
        assert_eq!(
            receipt(run_in(&mut e, &s, [1; 16], &note(a, 1, "note-1"))),
            r
        );
    }
    devices(&mut e);
    authorize(&mut e, 401, "D4", a, Agent, 0);
    let rotated = e.open_session(key("D4")).unwrap();
    assert_eq!(rotated.author(), Some(a));
    attempt(&mut e, &rotated, 2, a, None);
    let host = e.open_session(key("K")).unwrap();
    assert_eq!(host.author(), Some(actor("P")));
    let human = committed(&mut e, 1, &create("person"));
    assert_eq!(op(&e, human.inline_ops[0].id).signer, key("K"));
    persisted(&db.reopen(e), &r);
}

/// The host's key stays the host's when it also lies among the agents' keys.
#[test]
fn the_hosts_key_held_as_an_agents_keeps_the_hosts_session() {
    let db = Db::host();
    let mut e = db.engine();
    e.set_agent_keys(|k| (k == key("K")).then(|| Box::new(Signer("K")) as Box<dyn DeviceSigner>));
    let host = e.open_session(key("K")).unwrap();
    assert_eq!(host.author(), Some(actor("P")));
    let made = committed(&mut e, 1, &create("person"));
    assert_eq!(op(&e, made.inline_ops[0].id).signer, key("K"));
}

#[test]
fn a_lease_is_checked_by_signing_and_a_missing_or_different_key_cannot_sign() {
    let db = Db::host();
    let mut e = db.engine();
    devices(&mut e);
    let a = actor("Ada");
    authorize(&mut e, 411, "D2", a, Agent, 1);
    let s = e.open_session(key("D2")).unwrap();
    assert_eq!(s.author(), Some(a));
    e.test_set_clock(Box::new(|| Some(10_000)));
    let expired = receipt(run_in(&mut e, &s, [1; 16], &note(a, 1, "one")));
    assert!(
        matches!(&expired.state, ReceiptState::Rejected { code, .. } if code == Code::SigningRefusedLeaseExpired.name())
    );
    persisted(&e, &expired);
    authorize(&mut e, 412, "D2", a, Agent, 0);
    e.set_agent_keys(|_| None);
    attempt(&mut e, &s, 2, a, Some(Code::AuthorNotBound));
    let unknown = e.open_session(key("D2")).unwrap();
    assert_eq!(unknown.author(), None);
    attempt(&mut e, &unknown, 2, a, Some(Code::CommandNeedsHostSession));
    e.set_agent_keys(|_| Some(Box::new(Signer("K"))));
    assert_eq!(e.open_session(key("D2")).unwrap().author(), None);
    attempt(&mut e, &s, 2, a, Some(Code::AuthorNotBound));
    devices(&mut e);
    attempt(&mut e, &s, 2, a, None);
}

#[test]
fn every_grant_including_a_revoked_grant_to_another_key_counts_for_kind() {
    let db = Db::host();
    let mut e = db.engine();
    devices(&mut e);
    for (i, kind) in [Person, ExternalEditor, Peer, Plugin]
        .into_iter()
        .enumerate()
    {
        let n = 500 + i as u64 * 3;
        let a = ActorId::from_u64(n);
        let grant = authorize(&mut e, n, "D2", a, Agent, 0);
        let s = e.open_session(key("D2")).unwrap();
        assert_eq!(s.author(), Some(a));
        let other = authorize(&mut e, n + 1, "S", a, kind, 0);
        attempt(&mut e, &s, 3, a, Some(Code::AuthorNotBound));
        admit(&mut e, &signed(&revoke(other), "R"));
        assert_eq!(e.open_session(key("D2")).unwrap().author(), None);
        attempt(&mut e, &s, 3, a, Some(Code::AuthorNotBound));
        admit(&mut e, &signed(&revoke(grant), "R"));
    }
}

/// The model retains the input statements, without consulting the grant
/// index, AuthorGrants, command checks or op headers.
struct Statement {
    id: OpId,
    device: &'static str,
    actor: ActorId,
    kind: ActorKind,
    live: bool,
}

fn model(history: &[Statement], device: &str) -> Option<ActorId> {
    let actors: BTreeSet<_> = history
        .iter()
        .filter(|s| s.live && s.device == device && s.kind != ExternalEditor)
        .map(|s| s.actor)
        .collect();
    if actors.len() != 1 {
        return None;
    }
    let a = *actors.first().unwrap();
    history
        .iter()
        .filter(|s| s.actor == a)
        .all(|s| s.kind == Agent)
        .then_some(a)
}

#[test]
fn random_grants_rebinds_and_delayed_commands_match_the_plain_model() {
    let (mut yes, mut lost, mut late, mut changed) = (0, 0, 0, 0);
    for seed in 1..=12_u64 {
        let db = Db::host();
        let mut e = db.engine();
        devices(&mut e);
        let mut history = Vec::<Statement>::new();
        let mut state = seed;
        let mut pick = |n: usize| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 32) as usize % n
        };
        let keys = ["D2", "D4"];
        let mut held = keys.map(|d| (e.open_session(key(d)).unwrap(), None));
        for step in 1..=48_u8 {
            let i = pick(2);
            let d = keys[i];
            if pick(3) == 0 {
                let expected = model(&history, d);
                let binding = e.open_session(key(d)).unwrap();
                assert_eq!(binding.author(), expected, "bind {seed} {step}");
                held[i] = (binding, expected);
            }
            let live: Vec<_> = history.iter_mut().filter(|s| s.live).collect();
            if !live.is_empty() && pick(5) < 2 {
                let j = pick(live.len());
                let statement = live.into_iter().nth(j).unwrap();
                admit(&mut e, &signed(&revoke(statement.id), "R"));
                statement.live = false;
            } else {
                let who = ActorId::from_u64(50 + pick(7) as u64);
                let kind = [
                    Agent,
                    Agent,
                    Agent,
                    Agent,
                    Agent,
                    Person,
                    ExternalEditor,
                    Plugin,
                    Peer,
                ][pick(9)];
                let target = if pick(6) == 0 { "S" } else { d };
                let id = authorize(&mut e, 700 + u64::from(step), target, who, kind, 0);
                history.push(Statement {
                    id,
                    device: target,
                    actor: who,
                    kind,
                    live: true,
                });
            }
            for device in keys {
                assert_eq!(
                    e.open_session(key(device)).unwrap().author(),
                    model(&history, device),
                    "fresh {seed} {step}"
                );
            }
            let now = model(&history, d);
            let (binding, then) = held[i];
            let allow = match (then, now) {
                (Some(a), Some(b)) if a == b => {
                    yes += 1;
                    true
                }
                (Some(_), Some(_)) => {
                    changed += 1;
                    false
                }
                (Some(_), None) => {
                    lost += 1;
                    false
                }
                (None, Some(_)) => {
                    late += 1;
                    false
                }
                (None, None) => false,
            };
            let who = then.or(now).unwrap_or(actor("P"));
            attempt(
                &mut e,
                &binding,
                step,
                who,
                (!allow).then_some(Code::AuthorNotBound),
            );
        }
    }
    assert!(
        yes > 0 && lost > 0 && late > 0 && changed > 0,
        "{yes} {lost} {late} {changed}"
    );
}

#[test]
fn each_grant_can_name_several_actors() {
    let db = Db::host();
    let mut e = db.engine();
    devices(&mut e);
    let a = actor("Ada");
    let b = actor("Bob");
    let grant_two = |e: &mut Engine, n, device: &str, kinds: [ActorKind; 2]| {
        let mut op = grant(n, 0, Frontier::root());
        let Payload::Grant(g) = &mut op.payload else {
            unreachable!()
        };
        g.grantee = key(device);
        g.authors = [a, b]
            .into_iter()
            .zip(kinds)
            .map(|(actor, kind)| AuthorEntry {
                actor,
                kind,
                label: String::new(),
            })
            .collect();
        admit(e, &signed(&op, "R"))
    };
    grant_two(&mut e, 600, "D2", [ExternalEditor, Agent]);
    let s = e.open_session(key("D2")).unwrap();
    assert_eq!(s.author(), Some(b));
    attempt(&mut e, &s, 7, b, None);
    let second = authorize(&mut e, 601, "D2", b, Agent, 0);
    let extra = authorize(&mut e, 602, "D2", actor("Cy"), Agent, 0);
    assert_eq!(e.open_session(key("D2")).unwrap().author(), None);
    attempt(&mut e, &s, 8, b, Some(Code::AuthorNotBound));
    for id in [second, extra] {
        admit(&mut e, &signed(&revoke(id), "R"));
    }
    attempt(&mut e, &s, 8, b, None);
    // A later entry in somebody else's grant is still a judgment on b.
    grant_two(&mut e, 603, "S", [Agent, Person]);
    assert_eq!(e.open_session(key("D2")).unwrap().author(), None);
    attempt(&mut e, &s, 9, b, Some(Code::AuthorNotBound));
}

/// A revoked agent may still be named as an external editor by a live
/// grant. Ordinary capability selection would accept this old actor, and
/// the new default is an agent too. Compare the two IDs before signing.
#[test]
fn changing_the_default_while_the_old_actor_still_has_capabilities() {
    let db = Db::host();
    let mut e = db.engine();
    devices(&mut e);
    let (a, b) = (actor("Ada"), actor("Bob"));
    let original = authorize(&mut e, 620, "D2", a, Agent, 0);
    let old = e.open_session(key("D2")).unwrap();
    assert_eq!(old.author(), Some(a));
    admit(&mut e, &signed(&revoke(original), "R"));
    authorize(&mut e, 621, "D2", a, ExternalEditor, 0);
    authorize(&mut e, 622, "D2", b, Agent, 0);
    let fresh = e.open_session(key("D2")).unwrap();
    assert_eq!(fresh.author(), Some(b));
    attempt(&mut e, &old, 8, a, Some(Code::AuthorNotBound));
    attempt(&mut e, &old, 8, b, Some(Code::AuthorNotBound));
    attempt(&mut e, &fresh, 8, b, None);
}
