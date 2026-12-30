use super::{cuts::*, store::Site, wire::*};
use Action::{Cancel, Fork, Hide};

fn issue(s: &Site, context: Id, at: &Version, evidence: Set, n: u128, a: Action) -> Id {
    let r = s.read().history.plan(at, evidence, n, a).unwrap();
    let wire = r.seal(context).unwrap();
    let g = s.submit(&wire, true).unwrap();
    assert_eq!(s.answer(n), Some(g));
    assert_eq!(s.submit(&wire, true), Ok(g));
    g
}

fn main_cut(id: Id) -> Version {
    Version::at(None, id)
}

pub fn run(context: Id) {
    let s = Site::open("source", context);
    let root = Version::default();
    let a = issue(&s, context, &root, Set::new(), 1, Hide(1));
    let b = issue(&s, context, &main_cut(a), Set::new(), 2, Hide(7));
    let first = s.read();
    let c = issue(&s, context, &main_cut(b), Set::new(), 3, Cancel(a, 1));
    let d = issue(&s, context, &main_cut(c), Set::new(), 4, Cancel(b, 1));
    let f = issue(&s, context, &main_cut(b), Set::from([d]), 5, Fork);
    let line = Some(f);
    let g = issue(
        &s,
        context,
        &Version::at(line, f),
        Set::new(),
        6,
        Cancel(b, 2),
    );
    let j = issue(
        &s,
        context,
        &Version::at(line, g),
        Set::new(),
        7,
        Cancel(g, 2),
    );
    let other = issue(&s, context, &main_cut(c), Set::new(), 8, Cancel(b, 4));
    let child = issue(
        &s,
        context,
        &Version::at(line, g),
        Set::from([other]),
        9,
        Fork,
    );
    assert_eq!(first.history.tip(None), Ok(main_cut(b)));
    assert_eq!(first.history.image(&main_cut(b)), Ok(7));
    drop(s);

    let s = Site::open("source", context);
    let snapshot = s.read();
    let h = &snapshot.history;
    let now = Version {
        line: None,
        heads: Set::from([d, other]),
    };
    assert_eq!(h.tip(None), Ok(now.clone()));
    assert_eq!(h.tip(line), Ok(Version::at(line, j)));
    let mut cuts = Vec::new();
    for (v, mask) in [
        (root, 0),
        (main_cut(a), 1),
        (main_cut(b), 7),
        (main_cut(c), 7),
        (main_cut(d), 6),
        (main_cut(other), 3),
        (now.clone(), 2),
        (Version::at(line, f), 7),
        (Version::at(line, g), 5),
        (Version::at(line, j), 7),
        (Version::at(Some(child), child), 5),
    ] {
        assert_eq!(h.image(&v), Ok(mask));
        cuts.push(v.clone());
        assert_eq!(h.exact(&v, &h.members(&v).unwrap()), Ok(()));
    }
    let fork = Version::at(line, g);
    assert_eq!(
        h.members(&fork).unwrap().keys().copied().collect::<Set>(),
        Set::from([a, b, f, g])
    );
    assert_eq!(h.plan(&fork, Set::new(), 20, Cancel(c, 1)), Err("outside"));
    let mixed = Version {
        line,
        heads: Set::from([g, d]),
    };
    assert_eq!(h.image(&mixed), Err("mixed lines"));
    assert_eq!(h.plan(&mixed, Set::new(), 21, Fork), Err("mixed lines"));
    assert_eq!(
        h.image(&Version {
            line: None,
            heads: Set::from([b, c])
        }),
        Err("redundant")
    );
    assert_eq!(h.image(&Version::at(None, g)), Err("line"));
    assert_eq!(h.image(&main_cut([222; 32])), Err("missing"));
    for partial in 0..7 {
        let mut m = h.members(&main_cut(b)).unwrap();
        m.insert(b, partial);
        assert_eq!(h.exact(&main_cut(b), &m), Err("incomplete"));
    }
    let mut missing = h.members(&main_cut(b)).unwrap();
    missing.remove(&a);
    assert_eq!(h.exact(&main_cut(b), &missing), Err("incomplete"));
    let main = snapshot.since(0, None, context);
    assert_eq!(
        main.iter().map(|(n, _, v)| (*n, *v)).collect::<Vec<_>>(),
        [(1, 1), (2, 7), (3, 7), (4, 6), (8, 2)]
    );
    assert_eq!(snapshot.since(2, None, context), main[2..]);
    assert_eq!(
        snapshot
            .since(0, line, context)
            .iter()
            .map(|x| x.2)
            .collect::<Vec<_>>(),
        [7, 5, 7]
    );
    let lengths = snapshot.frames.iter().map(Vec::len).collect::<Vec<_>>();
    println!("signed bytes {lengths:?}, main=[1,7,7,6,2], fork=[7,5,7], nested=5");

    // In another store the concurrent main decision arrives first.
    let r = Site::open("sink", context);
    let raw = &snapshot.frames;
    for (i, bytes) in raw.iter().enumerate() {
        std::fs::write(format!("event-{i}"), bytes).unwrap();
    }
    let mut blocked = 0;
    for bytes in raw.iter().rev().take(8) {
        assert_eq!(r.submit(bytes, false), Err("missing"));
        blocked += 1;
    }
    assert!(r.read().frames.is_empty());
    for k in [0, 1, 2, 7, 3, 4, 5, 8, 6] {
        for _ in 0..2 {
            assert_eq!(r.submit(&raw[k], false), Ok(name(&raw[k])));
        }
        assert!(r.answer((k + 1) as u128).is_none());
    }
    drop(r);
    let replica = Site::open("sink", context).read();
    assert_ne!(h.order, replica.history.order);
    resume_elsewhere(context, &snapshot, &replica);
    assert_eq!(
        crate::project::compare("project-source", context, &snapshot, &cuts, &fork),
        crate::project::compare("project-sink", context, &replica, &cuts, &fork)
    );
    println!(
        "projected {} versions on both engines, continued fork = 新 / 乙",
        cuts.len()
    );
    for v in [now, main_cut(c), fork, Version::at(Some(child), child)] {
        assert_eq!(h.members(&v), replica.history.members(&v));
        assert_eq!(h.image(&v), replica.history.image(&v));
    }
    assert_eq!(
        replica
            .since(0, None, context)
            .iter()
            .map(|x| x.2)
            .collect::<Vec<_>>(),
        [1, 7, 7, 3, 2]
    );
    println!("missing without acknowledgment={blocked}, retry + duplicate + alternate order pass");
    reject_cases(&s, context, [a, b, c, g]);
    partitions(context);
    separate_requests(context, &raw[0]);
    equal_actions(context);
    evidence_is_not_a_version(context);
}

fn reject_cases(s: &Site, context: Id, [a, b, c, g]: [Id; 4]) {
    let original = s.read().frames;
    let bytes = &original[1];
    for end in 0..bytes.len() {
        assert!(s.submit(&bytes[..end], false).is_err());
    }
    let mut bad = bytes.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert_eq!(s.submit(&bad, false), Err("signature"));
    assert_eq!(decode([99; 32], bytes), Err("context"));
    assert!(deve_ledger::decode_frame(bytes).is_err());
    let mk = |action, data: Set, proof: Set| Record {
        nonce: 10,
        action,
        data,
        proof,
    };
    for (r, error) in [
        (mk(Hide(0), Set::new(), Set::new()), "slots"),
        (mk(Cancel(a, 4), Set::new(), Set::new()), "outside slots"),
        (mk(Cancel(a, 1), Set::from([a]), Set::new()), "data heads"),
        (mk(Hide(1), Set::from([a, b]), Set::new()), "data heads"),
        (mk(Fork, Set::from([c, g]), Set::new()), "mixed lines"),
        (mk(Fork, Set::from([c]), Set::from([a])), "evidence heads"),
        (
            mk(Fork, Set::from([a]), Set::from([b, c])),
            "evidence heads",
        ),
    ] {
        let wire = r.seal(context).unwrap();
        assert_eq!(s.submit(&wire, false), Err(error));
    }
    // Sign the malformed payloads so that validation must reach the grammar.
    let mut prefix = mk(Hide(1), Set::new(), Set::new()).body(context).unwrap();
    prefix.truncate(prefix.len() - 2);
    let sealed =
        |body: &[u8], key| deve_ledger::encode_frame(body, &deve_ledger::sign_op(&[key; 32], body));
    for pair in [[a, a], [a.max(b), a.min(b)]] {
        let mut body = prefix.clone();
        body.push(2);
        body.extend(pair.into_iter().flatten());
        body.push(0);
        assert_eq!(s.submit(&sealed(&body, 3), false), Err("order"));
    }
    prefix.extend([0, 0]);
    assert_eq!(s.submit(&sealed(&prefix, 4), false), Err("signature"));
    prefix.push(0);
    assert_eq!(s.submit(&sealed(&prefix, 3), false), Err("trailing"));
    prefix.resize(4097, 0);
    assert_eq!(s.submit(&sealed(&prefix, 3), false), Err("limit"));
    let wide = (0..128).map(|i| [i; 32]).collect();
    assert_eq!(mk(Fork, wide, Set::new()).body(context), Err("limit"));
    let mut changed = decode(context, bytes).unwrap().1;
    changed.action = Hide(3);
    assert_eq!(
        s.submit(&changed.seal(context).unwrap(), true),
        Err("request conflict")
    );
    assert_eq!(s.answer(2), Some(b));
    assert_eq!(s.answer(10), None);
    assert_eq!(s.read().frames, original);
    println!(
        "truncations={}, malformed and incompatible cases pass",
        bytes.len()
    );
}

fn partitions(context: Id) {
    let mut versions = Set::new();
    let mut steps = 0;
    for a in 1_u8..8 {
        for b in 0..8 {
            if a & b != 0 || (a == 7) != (b == 0) {
                continue;
            }
            let mut h = History::default();
            let mut prior = Version::default();
            let mut expected = 0;
            for (j, m) in [a, b, 7 ^ a ^ b].into_iter().enumerate() {
                if m == 0 {
                    continue;
                }
                let r = h.plan(&prior, Set::new(), j as u128 + 1, Hide(m)).unwrap();
                let wire = r.seal(context).unwrap();
                let (id, r) = decode(context, &wire).unwrap();
                h.add(id, r).unwrap();
                expected |= m;
                prior = h.tip(None).unwrap();
                assert_eq!(h.image(&prior), Ok(expected));
                steps += 1;
            }
            assert!(versions.insert(*prior.heads.first().unwrap()));
        }
    }
    assert_eq!((versions.len(), steps), (13, 31));
    println!("13 partitions: distinct final IDs, 31 prefixes");
}

// Two equal actions on the same cut are independently addressable.
fn equal_actions(context: Id) {
    let s = Site::open("same", context);
    let root = Version::default();
    let a = issue(&s, context, &root, Set::new(), 1, Hide(1));
    let b = issue(&s, context, &root, Set::new(), 2, Hide(1));
    assert_ne!(a, b);
    let both = s.read().history.tip(None).unwrap();
    assert_eq!(both.heads, Set::from([a, b]));
    let c = issue(&s, context, &both, Set::new(), 3, Cancel(a, 1));
    let d = issue(&s, context, &main_cut(c), Set::new(), 4, Cancel(b, 1));
    drop(s);
    let h = Site::open("same", context).read().history;
    assert_eq!(h.image(&main_cut(c)), Ok(1));
    assert_eq!(h.image(&main_cut(d)), Ok(0));
}

// Smallest case where two distinct data cuts collapse to one evidence frontier.
fn evidence_is_not_a_version(context: Id) {
    let source = Site::open("proof", context);
    let root = Version::default();
    let x = issue(&source, context, &root, Set::new(), 1, Hide(1));
    let y = issue(&source, context, &root, Set::from([x]), 2, Hide(2));
    let snapshot = source.read();
    let h = &snapshot.history;
    let full = h.tip(None).unwrap();
    assert_eq!(full.heads, Set::from([x, y]));
    assert_eq!(h.inventory(), Set::from([y]));
    assert!(h.remaining(&main_cut(y).heads).unwrap().is_empty());
    assert_eq!(h.image(&main_cut(y)), Ok(2));
    assert_eq!(h.image(&full), Ok(3));
    let peer = Site::open("proof-peer", context);
    assert_eq!(peer.submit(&snapshot.frames[1], false), Err("missing"));
    assert_eq!(peer.submit(&snapshot.frames[0], false), Ok(x));
    assert_eq!(peer.submit(&snapshot.frames[1], false), Ok(y));
    drop(peer);
    let remote = Site::open("proof-peer", context).read();
    assert_eq!(remote.since(0, None, context)[1], (2, full, 3));
    assert_eq!(remote.history.image(&main_cut(y)), Ok(2));
}

// Same request key is local to the writer. A peer must not choose a winner by arrival.
fn separate_requests(context: Id, first: &[u8]) {
    let mut changed = decode(context, first).unwrap().1;
    changed.action = Hide(2);
    let second = changed.seal(context).unwrap();
    let expected = Set::from([name(first), name(&second)]);
    for (path, order) in [
        ("peer-1", [first, second.as_slice()]),
        ("peer-2", [&second, first]),
    ] {
        let site = Site::open(path, context);
        for x in order {
            site.submit(x, false).unwrap();
        }
        let snap = site.read();
        let v = snap.history.tip(None).unwrap();
        assert_eq!(v.heads, expected);
        assert_eq!(snap.history.image(&v), Ok(3));
        assert_eq!(site.answer(1), None);
    }
}

fn resume_elsewhere(context: Id, source: &super::store::Snapshot, peer: &super::store::Snapshot) {
    // Reusing a local offset on another replica skips 'other', replays 'd'
    // and cannot satisfy its dependent nested fork.
    let s = Site::open("offset", context);
    for w in &source.frames[..4] {
        s.submit(w, false).unwrap();
    }
    let mut waiting = 0;
    for w in &peer.frames[4..] {
        if let Err(e) = s.submit(w, false) {
            assert_eq!(e, "missing");
            waiting += 1;
        }
    }
    let stale = s.read();
    assert_eq!(waiting, 1);
    assert_eq!(
        stale.history.image(&stale.history.tip(None).unwrap()),
        Ok(6)
    );
    assert_eq!(stale.frames.len(), 7);

    for n in 0..=source.frames.len() {
        let path = format!("prefix-{n}");
        let r = Site::open(&path, context);
        for w in &source.frames[..n] {
            r.submit(w, false).unwrap();
        }
        drop(r);
        let r = Site::open(&path, context);
        let local = r.read();
        let ack = local.history.inventory();
        if n < source.frames.len() {
            assert_eq!(
                local.history.remaining(&peer.history.inventory()),
                Err("missing")
            );
        }
        let send = peer.history.remaining(&ack).unwrap();
        assert_eq!(send.len(), source.frames.len() - n);
        if n == 4 {
            assert_eq!(send, [3, 5, 6, 7, 8]);
        }
        for i in send {
            r.submit(&peer.frames[i], false).unwrap();
        }
        let complete = r.read();
        assert_eq!(complete.history.inventory(), peer.history.inventory());
        assert_eq!(
            complete.history.image(&complete.history.tip(None).unwrap()),
            Ok(2)
        );
        assert_eq!(complete.frames.len(), source.frames.len());
    }
    let redundant = Set::from([name(&source.frames[0]), name(&source.frames[1])]);
    assert_eq!(peer.history.remaining(&redundant), Err("inventory"));
    println!("cursor migration: offset missed two decisions, all ten closed prefixes recovered");
}
