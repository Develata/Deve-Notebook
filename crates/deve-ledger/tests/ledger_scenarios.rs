//! Ledger scenarios beyond the order tests (`docs/work/1b-b5.md`): the
//! pinned descriptor (§B.2), the upgrade case (§A.7, §F "Rules versions"),
//! S5-1's replay on its cut (§F), copy refusals that change nothing, the
//! kept signature (§A.4), `OutOfRange`, and the retained control levels,
//! node kinds, revocations and branch visibility the ledger keeps.

mod common;
mod harness;
mod support;

use common::fixtures::FIXTURES;
use deve_crdt::text::TextReplica;
use deve_ledger::{
    Descriptor, Ledger, LedgerError, Level, Rejection, State, encode_frame, repo_id,
};
use deve_model::{BranchId, CharId, IntentId, NodeId, NodeKind, OpId, Payload, SignerKey};
use harness::{
    descriptor, forged, frame, frame_with, insert, ledger, node, second, signed, text_op,
    unrecorded_response,
};
use support::{SMALL_ORDER, World, actor, branch, hex, key, repo, unhex_array};

/// Delivers fixture rows in the given order and returns the responses.
fn deliver_rows(l: &mut Ledger, world: &World, rows: &[&str]) -> Vec<String> {
    rows.iter()
        .map(|r| l.deliver(&frame(world.get(r))).to_string())
        .collect()
}

/// All rows in table order, on a ledger supporting rules 1 and the
/// simulated versions `simulated` (the `testkit` seam).
fn full(simulated: &[u16]) -> (World, Ledger) {
    let world = World::build();
    let mut l = ledger(&[1]);
    l.upgrade_simulated(simulated).unwrap();
    for f in FIXTURES {
        l.deliver(&frame(world.get(f.id)));
    }
    (world, l)
}

/// §A.5 check 1 on the root key: a descriptor that hashes to its pin but
/// whose root key is of small order is refused, after the pin check. The
/// all-zero key and the seven other small-order points are tried, each with
/// the correct pin for that key and nonce.
#[test]
fn root_key_must_be_valid() {
    let nonce = [0x00; 16];
    let zero = SignerKey([0x00; 32]);
    assert!(SMALL_ORDER.contains(&hex(&zero.0).as_str()));
    for encoding in SMALL_ORDER {
        let root_key = SignerKey(unhex_array(encoding));
        let d = Descriptor { root_key, nonce };
        assert_eq!(
            Ledger::new(repo_id(&root_key, &nonce), &d, &[1]).err(),
            Some(LedgerError::InvalidRootKey),
            "{encoding}"
        );
        // The pin is checked first.
        assert_eq!(
            Ledger::new(repo("R1"), &d, &[1]).err(),
            Some(LedgerError::DescriptorMismatch),
            "{encoding}"
        );
    }
    // A valid key under its own pin is accepted.
    let d = descriptor();
    assert!(Ledger::new(repo_id(&d.root_key, &d.nonce), &d, &[1]).is_ok());
}

/// §B.2: the descriptor must hash to the pinned `RepoId`.
#[test]
fn descriptor_must_hash_to_the_pin() {
    let wrong_nonce = Descriptor {
        nonce: [0x01; 16],
        ..descriptor()
    };
    assert_eq!(
        Ledger::new(repo("R1"), &wrong_nonce, &[1]).err(),
        Some(LedgerError::DescriptorMismatch)
    );
    let wrong_key = Descriptor {
        root_key: key("D1"),
        ..descriptor()
    };
    assert_eq!(
        Ledger::new(repo("R1"), &wrong_key, &[1]).err(),
        Some(LedgerError::DescriptorMismatch)
    );
    // `R2`'s own descriptor is accepted for `R2`, and then `R1`'s ops are
    // `WrongRepository`.
    let mut r2 = Ledger::new(repo("R2"), &wrong_nonce, &[1]).unwrap();
    let world = World::build();
    assert_eq!(
        r2.deliver(&frame(world.get("g1"))).to_string(),
        "rejected:WrongRepository"
    );
    let l = ledger(&[1, 1]);
    assert_eq!(l.supported_versions(), &[1]);
    assert_eq!(l.repo(), repo("R1"));
    assert_eq!(l.root_key(), key("R"));
}

/// Stage 2 dispatches a supported version to that version's own decoder
/// (§A.7), and B5 has rules 1's only. Without the `testkit` opt-in
/// (`upgrade_simulated`, not called here), a replica asked to support any
/// other version refuses, and stage 2 then refuses every version but 1.
#[test]
fn a_version_without_a_decoder_is_refused() {
    let d = descriptor();
    for (versions, missing) in [
        (&[1, 2][..], 2),
        (&[2], 2),
        (&[3, 1], 3),
        (&[0], 0),
        (&[1, 0], 0),
    ] {
        assert_eq!(
            Ledger::new(repo("R1"), &d, versions).err(),
            Some(LedgerError::NoDecoder(missing)),
            "{versions:?}"
        );
    }
    let empty = Ledger::new(repo("R1"), &d, &[]).unwrap();
    assert_eq!(empty.supported_versions(), &[] as &[u16]);

    let world = World::build();
    let mut l = ledger(&[1]);
    deliver_rows(&mut l, &world, &["g1", "c0", "t0"]);
    let before = l.snapshot();
    assert_eq!(l.upgrade(&[1, 2]), Err(LedgerError::NoDecoder(2)));
    assert_eq!(l.upgrade(&[0]), Err(LedgerError::NoDecoder(0)));
    assert_eq!(l.supported_versions(), &[1], "unchanged");
    assert_eq!(l.snapshot(), before);
    for r in ["n2", "n5"] {
        assert_eq!(
            l.deliver(&frame(world.get(r))).to_string(),
            "copy-refused:UnsupportedRules"
        );
    }
    assert_eq!(l.snapshot(), before, "nothing stored");
    assert_eq!(l.upgrade(&[1]), Ok(()));
    assert_eq!(l.supported_versions(), &[1]);
}

/// §F "Rules versions": a replica supporting `{1}` refuses `n2` and `n5`
/// (nothing stored) and parks `n3`. After upgrading to `{1, 2}` and
/// redelivering `n2` and `n5`, both are admitted, and `n3` becomes
/// `RulesVersionRegression`. Rules 2 is the **simulated** version of §F,
/// registered through the `testkit` seam `upgrade_simulated` and decoded
/// with the rules-1 grammar.
#[test]
fn upgrade_case() {
    let (world, mut l) = full(&[]);
    let (n2, n3, n5) = (world.id("n2"), world.id("n3"), world.id("n5"));
    assert_eq!(l.state(&n2), None);
    assert_eq!(l.state(&n5), None);
    assert_eq!(l.state(&n3), Some(State::Parked));
    let before = l.snapshot();
    for r in ["n2", "n5"] {
        assert_eq!(
            l.deliver(&frame(world.get(r))).to_string(),
            "copy-refused:UnsupportedRules"
        );
    }
    assert_eq!(l.snapshot(), before, "nothing stored");

    assert_eq!(l.upgrade_simulated(&[0]), Err(LedgerError::NoDecoder(0)));
    assert_eq!(l.supported_versions(), &[1]);
    l.upgrade_simulated(&[2]).unwrap();
    assert_eq!(l.supported_versions(), &[1, 2]);
    let mut upgraded = before.clone();
    upgraded.supported = vec![1, 2];
    assert_eq!(
        l.snapshot(),
        upgraded,
        "stored records are not re-validated"
    );

    assert_eq!(deliver_rows(&mut l, &world, &["n2"]), ["new:admitted"]);
    assert_eq!(
        l.state(&n3),
        Some(State::Rejected(Rejection::RulesVersionRegression))
    );
    assert_eq!(deliver_rows(&mut l, &world, &["n5"]), ["new:admitted"]);
    assert_eq!(l.op(&n2).map(|o| o.rules), Some(2));
    assert_eq!(
        deliver_rows(&mut l, &world, &["n3", "n2"]),
        ["duplicate:RulesVersionRegression", "duplicate:admitted"]
    );

    // A replica that supported `{1, 2}` from the start reaches the same
    // state.
    let (_, from_start) = full(&[2]);
    assert_eq!(from_start.snapshot(), l.snapshot());
}

/// S5-1 (§F): on the cut `{t0, tX, e1}`, with `tX` in `e1`'s ledger past
/// (through `g7`) but not in its replay past, `e1` deletes `CharId (t0, 1)`,
/// the old buffer's `b`, and the text is "Xa". `e1b`, which differs only in
/// `auth_deps`, deletes the same character.
#[test]
fn s5_1_on_its_cut() {
    let world = World::build();
    let doc = node(&world, "c0");
    let t0 = world.id("t0");
    let b = CharId { op: t0, offset: 1 };
    for delete in ["e1", "e1b"] {
        let mut l = ledger(&[1]);
        let before = deliver_rows(&mut l, &world, &["g1", "c0", "t0", "tX", "g7"]);
        assert!(before.iter().all(|r| r == "new:admitted"));
        assert_eq!(l.text(&doc).as_deref(), Some("Xab"));
        let ids_before: Vec<CharId> = visible_ids(&l, &doc);
        assert!(ids_before.contains(&b));

        assert_eq!(
            deliver_rows(&mut l, &world, &[delete]),
            ["new:admitted"],
            "{delete}"
        );
        assert_eq!(l.text(&doc).as_deref(), Some("Xa"), "{delete}");
        let ids_after = visible_ids(&l, &doc);
        let deleted: Vec<CharId> = ids_before
            .into_iter()
            .filter(|c| !ids_after.contains(c))
            .collect();
        assert_eq!(deleted, [b], "{delete} deletes (t0, 1)");
        assert_eq!(
            ids_after,
            [
                CharId {
                    op: world.id("tX"),
                    offset: 0
                },
                CharId { op: t0, offset: 0 },
            ]
        );
    }
    // Both on one replica: the same character, deleted twice.
    let mut l = ledger(&[1]);
    deliver_rows(&mut l, &world, &["g1", "c0", "t0", "tX", "g7", "e1", "e1b"]);
    assert_eq!(l.text(&doc).as_deref(), Some("Xa"));
}

fn visible_ids(l: &Ledger, doc: &NodeId) -> Vec<CharId> {
    l.text_replica(doc)
        .expect("the document has admitted ops")
        .visible()
        .into_iter()
        .map(|c| c.id)
        .collect()
}

/// Bad framing, a bad signature and an unsupported version are
/// copy-refused and leave the whole stored state unchanged; so are stage
/// 2–4 rejections. A later full copy is judged afresh.
#[test]
fn refused_copies_change_nothing() {
    let (world, mut l) = full(&[]);
    let t0 = world.id("t0");
    let fresh = text_op(&world, "c0", insert(0, "!"), &[t0], &[], 1100);
    let genuine = frame(&fresh);
    let before = l.snapshot();

    let mut truncated_sig = genuine.clone();
    truncated_sig.pop();
    let mut over_long = genuine.clone();
    over_long.push(0);
    let short_body = encode_frame(&[0x00], &[0; 64]);
    let empty_body = encode_frame(&[], &[0; 64]);
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (Vec::new(), "copy-refused:Malformed{framing}"),
        (vec![0, 0, 0], "copy-refused:Malformed{framing}"),
        (truncated_sig, "copy-refused:Malformed{framing}"),
        (over_long, "copy-refused:Malformed{framing}"),
        (short_body, "copy-refused:Malformed{framing}"),
        (empty_body, "copy-refused:Malformed{framing}"),
        (
            frame_with(&fresh, &forged(&fresh)),
            "copy-refused:BadSignature",
        ),
        (frame(world.get("n2")), "copy-refused:UnsupportedRules"),
        (frame(world.get("zero")), "rejected:Malformed{rules}"),
        (frame(world.get("x8")), "rejected:WrongRepository"),
        (frame(world.get("rcpt")), "rejected:ReservedKind"),
        (frame(world.get("gRoot")), "rejected:Malformed{grantee}"),
    ];
    for (bytes, want) in &cases {
        assert_eq!(l.deliver(bytes).to_string(), *want);
        assert_eq!(l.snapshot(), before, "{want}");
    }
    assert_eq!(l.state(&fresh.id), None);
    // The full copy, after a truncated and a forged one, is admitted.
    assert_eq!(l.deliver(&genuine).to_string(), "new:admitted");
    assert_eq!(l.kept_signature(&fresh.id), Some(&fresh.signature));
    // Stage 2–4 rejections are judged again, with the same answer.
    for f in FIXTURES.iter().filter(|f| !f.recorded) {
        assert_eq!(
            l.deliver(&frame(world.get(f.id))).to_string(),
            unrecorded_response(f)
        );
    }
}

/// §A.4: the kept signature is the first that verified. A second valid
/// signature arriving first is kept; the deterministic one then answers
/// `duplicate` and is not kept. A forged copy of an admitted op is refused,
/// not answered `duplicate`.
#[test]
fn kept_signature_is_the_first_that_verified() {
    let world = World::build();
    let t0 = world.get("t0");
    let other = second(&world, "t0");
    let mut l = ledger(&[1]);
    deliver_rows(&mut l, &world, &["g1", "c0"]);
    assert_eq!(
        l.deliver(&frame_with(t0, &other)).to_string(),
        "new:admitted"
    );
    assert_eq!(l.kept_signature(&t0.id), Some(&other));
    let before = l.snapshot();
    assert_eq!(l.deliver(&frame(t0)).to_string(), "duplicate:admitted");
    assert_eq!(
        l.deliver(&frame_with(t0, &forged(t0))).to_string(),
        "copy-refused:BadSignature"
    );
    assert_eq!(l.snapshot(), before);
    assert_eq!(l.kept_signature(&t0.id), Some(&other));
    assert_eq!(l.kept_body(&t0.id), Some(t0.body.as_slice()));
}

/// §F "Double errors" that need the ledger: a parent both in the wrong DAG
/// and invisible gives `WrongParentDag` (stage 9's order), and an empty
/// insert with a missing parent gives `EmptyOperation` (stage 3, before
/// stage 7), not recorded.
#[test]
fn double_errors_through_the_ledger() {
    let world = World::build();
    let mut l = ledger(&[1]);
    let admitted = deliver_rows(&mut l, &world, &["g1", "c0", "t0", "m1", "m2", "m8"]);
    assert!(admitted.iter().all(|r| r == "new:admitted"));
    // `m8` is a tree op on branch `B`: the wrong DAG for `Doc(c0)`, and not
    // visible on `MAIN`.
    let both = text_op(&world, "c0", insert(0, "z"), &[world.id("m8")], &[], 1300);
    assert_eq!(l.deliver(&frame(&both)).to_string(), "new:WrongParentDag");

    let absent = text_op(&world, "c0", insert(0, "?"), &[world.id("t0")], &[], 1301);
    let empty = text_op(&world, "c0", insert(0, ""), &[absent.id], &[], 1302);
    let before = l.snapshot();
    for _ in 0..2 {
        assert_eq!(
            l.deliver(&frame(&empty)).to_string(),
            "rejected:EmptyOperation"
        );
    }
    assert_eq!(l.snapshot(), before);
    assert_eq!(l.state(&empty.id), None);
}

/// The size boundary through the whole pipeline (§F "Size boundary"; L4
/// review): after `g1, c0`, the `t0` variant whose text is 1,048,331 ASCII
/// `a` has a body of exactly 1 MiB and is admitted; with one more `a` it is
/// `rejected:Malformed{size}`, not recorded. The bound is on the body, not
/// the frame, and nothing after stage 3 adds another.
#[test]
fn one_mib_body_through_deliver() {
    let world = World::build();
    let mut l = ledger(&[1]);
    deliver_rows(&mut l, &world, &["g1", "c0"]);
    let variant = |len: usize| {
        let mut op = world.get("t0").op.clone();
        op.payload = Payload::Insert {
            pos: 0,
            text: "a".repeat(len),
        };
        signed(op, "D1")
    };
    let exact = variant(1_048_331);
    assert_eq!(exact.body.len(), 1_048_576);
    assert_eq!(
        hex(&exact.id.0),
        "b7e5fee17dfd83aaeac8ae670a40498e0fb25abf0c68eb090e856e7ff33820ad"
    );
    assert_eq!(l.deliver(&frame(&exact)).to_string(), "new:admitted");
    assert_eq!(l.kept_body(&exact.id), Some(exact.body.as_slice()));

    let over = variant(1_048_332);
    assert_eq!(over.body.len(), 1_048_577);
    let before = l.snapshot();
    assert_eq!(
        l.deliver(&frame(&over)).to_string(),
        "rejected:Malformed{size}"
    );
    assert_eq!(l.state(&over.id), None, "not recorded");
    assert_eq!(l.snapshot(), before);
}

/// `Ledger::text` and `Ledger::tree` are test diagnostics over every branch,
/// not branch views (§B.3). On `g1, g2, c0, t0, k1`, the proposal op `k1`
/// (branch `B`, inserting "z" at 0) is in the diagnostic text.
#[test]
fn diagnostic_text_covers_every_branch() {
    let world = World::build();
    let mut l = ledger(&[1]);
    let admitted = deliver_rows(&mut l, &world, &["g1", "g2", "c0", "t0", "k1"]);
    assert!(admitted.iter().all(|r| r == "new:admitted"));
    let doc = node(&world, "c0");
    // Every branch: `MAIN`'s "ab" and `B`'s "z".
    assert_eq!(l.text(&doc).as_deref(), Some("zab"));
    // `k1` is not visible on `MAIN`, so `view(V, MAIN)` would read "ab", and
    // only `view(V, B)` reads "zab". B5 has no branch-view read API to
    // assert either directly.
    assert_eq!(l.is_visible(&world.id("k1"), BranchId::MAIN), Some(false));
    assert_eq!(l.is_visible(&world.id("k1"), branch("B")), Some(true));
}

/// Past walks are lazy (L4 review): a chain of root-signed grants, each
/// with the previous one as its only parent, walks no past in either
/// arrival order, so the chain costs Θ(n) rather than Θ(n²). A text op
/// walks its ledger past once, shared by stages 9 and 10. The reverse
/// dependency index keeps no entry for an op that reached a final state.
#[test]
fn past_walks_are_lazy() {
    const N: u64 = 200;
    let world = World::build();
    let base = world.get("g1").op.clone();
    let mut chain = Vec::new();
    let mut prev: Option<OpId> = None;
    for k in 0..N {
        let mut op = base.clone();
        op.intent = IntentId::from_u64(2000 + k);
        op.parents = prev.into_iter().collect();
        let s = signed(op, "R");
        prev = Some(s.id);
        chain.push(s);
    }

    let mut forward = ledger(&[1]);
    for s in &chain {
        assert_eq!(forward.deliver(&frame(s)).to_string(), "new:admitted");
    }
    assert_eq!(forward.past_walks(), 0);
    assert_eq!(forward.waiting_entries(), 0);

    // Reverse: every grant but the first parks on its parent, then the
    // first admits them all through the fixpoint.
    let mut reverse = ledger(&[1]);
    for s in chain.iter().skip(1).rev() {
        assert_eq!(reverse.deliver(&frame(s)).to_string(), "new:parked");
    }
    assert_eq!(reverse.waiting_entries(), N as usize - 1);
    assert_eq!(
        reverse.deliver(&frame(&chain[0])).to_string(),
        "new:admitted"
    );
    assert!(
        chain
            .iter()
            .all(|s| reverse.state(&s.id) == Some(State::Admitted))
    );
    assert_eq!(reverse.past_walks(), 0);
    assert_eq!(reverse.waiting_entries(), 0, "final states leave the index");
    assert_eq!(reverse.snapshot(), forward.snapshot());

    // A text op walks its ledger past once.
    let mut l = ledger(&[1]);
    deliver_rows(&mut l, &world, &["g1"]);
    assert_eq!(l.past_walks(), 0);
    deliver_rows(&mut l, &world, &["c0"]);
    assert_eq!(l.past_walks(), 1, "c0: its grant (a New move under ROOT)");
    deliver_rows(&mut l, &world, &["t0"]);
    assert_eq!(
        l.past_walks(),
        2,
        "t0: its document and its grant, one walk"
    );
    // A parked op walks nothing until its dependencies are admitted.
    deliver_rows(&mut l, &world, &["e1"]);
    assert_eq!(l.past_walks(), 2);
    assert_eq!(l.waiting_entries(), 1, "e1 waits on g7");
}

/// Stage 11's `OutOfRange` is recorded, for an insert and a delete, and a
/// resend gets the recorded answer.
#[test]
fn out_of_range_is_recorded() {
    let world = World::build();
    let t0 = world.id("t0");
    let ins = text_op(&world, "c0", insert(3, "z"), &[t0], &[], 1200);
    let del = text_op(
        &world,
        "c0",
        Payload::Delete { pos: 1, len: 2 },
        &[t0],
        &[],
        1201,
    );
    let edge = text_op(&world, "c0", insert(2, "z"), &[t0], &[], 1202);
    let mut l = ledger(&[1]);
    deliver_rows(&mut l, &world, &["g1", "c0", "t0"]);
    assert_eq!(l.deliver(&frame(&ins)).to_string(), "new:OutOfRange");
    assert_eq!(l.deliver(&frame(&del)).to_string(), "new:OutOfRange");
    assert_eq!(l.deliver(&frame(&ins)).to_string(), "duplicate:OutOfRange");
    assert_eq!(l.deliver(&frame(&edge)).to_string(), "new:admitted");
    assert_eq!(l.text(&node(&world, "c0")).as_deref(), Some("abz"));
}

/// What the ledger retains (undo spec V3, §B.1, §B.3): every admitted
/// control op's level and author, node kinds, the revocation index and
/// branch visibility.
#[test]
fn retained_levels_kinds_revocations_and_views() {
    let (world, l) = full(&[]);
    let p = actor("P");
    for (op, level, author) in [
        ("uP", Level::UndoOwn, p),
        ("uA", Level::UndoOwn, actor("A")),
        ("v1", Level::UndoAny, p),
        ("u", Level::UndoAny, p),
        ("su", Level::UndoOwn, actor("U1")),
        ("tu", Level::UndoOwn, p),
        ("rr", Level::UndoAny, p),
    ] {
        assert_eq!(
            l.control_level(&world.id(op)),
            Some((level, author)),
            "{op}"
        );
    }
    for op in ["t0", "g1", "m1", "v2", "w", "uE", "rvL"] {
        assert_eq!(l.control_level(&world.id(op)), None, "{op}");
    }
    for (n, kind) in [
        ("c0", Some(NodeKind::Doc)),
        ("m1", Some(NodeKind::Doc)),
        ("m3", Some(NodeKind::Dir)),
        ("m8", Some(NodeKind::Doc)),
        ("m2", None),
        ("t0", None),
    ] {
        assert_eq!(l.node_kind(&node(&world, n)), kind, "{n}");
    }
    assert_eq!(l.node_kind(&NodeId([0x5a; 32])), None);
    assert_eq!(l.revocations_of(&world.id("g1")), [world.id("rv1")]);
    assert_eq!(l.revocations_of(&world.id("g2")), [world.id("r1")]);
    assert_eq!(l.revocations_of(&world.id("g3")), [world.id("r3")]);
    assert_eq!(l.revocations_of(&world.id("g5")), []);
    // `rvt` named a non-grant and was rejected: not indexed.
    assert_eq!(l.revocations_of(&world.id("t0")), []);
    let (main, b) = (BranchId::MAIN, branch("B"));
    assert_eq!(l.is_visible(&world.id("k1"), b), Some(true));
    assert_eq!(l.is_visible(&world.id("k1"), main), Some(false));
    assert_eq!(l.is_visible(&world.id("k1"), branch("C")), Some(false));
    assert_eq!(l.is_visible(&world.id("t0"), b), Some(true));
    assert_eq!(l.is_visible(&world.id("m8"), main), Some(false));
    assert_eq!(l.is_visible(&world.id("g1"), main), None, "no branch view");
    assert_eq!(l.is_visible(&world.id("AN2"), b), None, "no branch view");
    // Stored ops in arrival order: the 68 recorded rows.
    assert_eq!(l.ops().count(), 68);
    assert!(l.ops().all(|(id, s)| l.state(&id) == Some(s)));
}

/// `revocations_of` keeps arrival order when the fixpoint admits its
/// revocations together in `OpId` order (joint review of S1+S2, C3 code
/// review). `r1` and `r2` both revoke `g2` and park on it; `g2` wakes them
/// in one fixpoint. Delivered `r2, r1`, the answer is `[r2, r1]` whichever
/// `OpId` is smaller.
#[test]
fn revocations_of_keeps_arrival_order_when_woken_together() {
    let world = World::build();
    let (g2, r1) = (world.get("g2"), world.get("r1"));
    let mut op = r1.op.clone();
    let Payload::Revocation(rv) = &mut op.payload else {
        panic!("r1 is a revocation");
    };
    rv.reason = deve_model::RevocationReason::LeaseExpired;
    let r2 = signed(op, "R");
    assert_ne!(r2.id, r1.id);

    let mut l = ledger(&[1]);
    for (s, want) in [
        (&r2, "new:parked"),
        (r1, "new:parked"),
        (g2, "new:admitted"),
    ] {
        assert_eq!(l.deliver(&frame(s)).to_string(), want);
    }
    assert_eq!(l.state(&r1.id), Some(State::Admitted));
    assert_eq!(l.state(&r2.id), Some(State::Admitted));
    assert_eq!(l.revocations_of(&g2.id), [r2.id, r1.id]);
}

/// With `testkit` on, the walk diagnostic must not cost `Ledger` its `Sync`
/// (L4 delta review): the counter is atomic.
#[test]
fn ledger_is_send_and_sync_with_testkit() {
    fn check<T: Send + Sync>() {}
    check::<deve_ledger::Ledger>();
}
