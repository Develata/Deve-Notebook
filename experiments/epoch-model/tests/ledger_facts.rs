use epoch_model::{
    Kind::*,
    ledger::{Book, Record::Promise, kept::Thin},
    *,
};

fn finish(b: &mut Book, c: Set) -> Id {
    let a = b.ask(0, b.all(), c).unwrap();
    b.sign(0, b.all(), Promise(a)).unwrap();
    b.end(0, b.all(), a, c).unwrap()
}

fn interior(link: bool) -> (Book, Thin, Id, Id, Id, Id) {
    let mut b = Book::default();
    let g = b.grant(1, true, 0);
    let m = bit(b
        .add(Op::new(Move(None, ROOT, "tree"), 0).v2().with(1))
        .unwrap());
    let pad = bit(b.grant(1, false, m));
    let edge = if link { m } else { 1 };
    let x = bit(b
        .add(Op::new(Ins(0, "ab"), 0).v2().under(g).with(edge))
        .unwrap());
    let name = b.add(Op::new(Anchor(x, None), x).v2()).unwrap();
    let tree = b
        .add(Op::new(Move(None, ROOT, "peer"), 0).v2().with(x))
        .unwrap();
    // An earlier cancelled request, its promise and its end survive.
    let a = b.ask(0, 1 | x, x).unwrap();
    let p = b.sign(0, bit(a), Promise(a)).unwrap();
    let k = b.end(0, bit(p), a, 0).unwrap();
    let y = bit(b.add(Op::new(Ins(2, "yz"), x).with(pad).v2()).unwrap());
    finish(&mut b, x | y);
    let thin = b.capture(x | y);
    (b, thin, name, tree, p, k)
}

#[test]
fn same_image_different_name_tree_and_protocol_pasts() {
    let (l, a, name, tree, p, k) = interior(true);
    let (r, b, ..) = interior(false);
    assert_eq!(a, b);
    // Equality modulo an ID renaming, including all surviving frames.
    for i in ids(l.all() & !a.ids) {
        assert_eq!(l.log[i], r.log[i]);
    }
    let named = |s: &Book| s.hot.observe(s.all(), 0).anchors[&name].tree.clone();
    assert_eq!(named(&l).len(), 1);
    assert_eq!(named(&r).len(), 0);
    for i in [tree, p, k] {
        assert_eq!(l.height(i), r.height(i) + 1);
        assert_ne!(l.hot.rows[&i].ledger, r.hot.rows[&i].ledger);
    }
    // The same new tree op is authorized through x in just one world.
    let mut with_grant = Book::default();
    let g = with_grant.grant(1, true, 0);
    let other = with_grant.grant(2, false, 0);
    let mut without = with_grant.clone();
    let try_it = |b: &mut Book, auth| {
        let x = bit(b
            .add(Op::new(Ins(0, "xx"), 0).v2().under(g).with(auth))
            .unwrap());
        let y = bit(b.add(Op::new(Ins(2, "yy"), x).v2().with(2)).unwrap());
        finish_with_two(b, x | y);
        let edit = Op::new(Move(None, ROOT, "m"), 0)
            .by(2, 1)
            .under(other)
            .v2()
            .with(x);
        (b.capture(x | y), b.add(edit))
    };
    let (a, good) = try_it(&mut with_grant, 3);
    let (b, bad) = try_it(&mut without, 1);
    assert_eq!(a, b);
    assert!(good.is_ok());
    assert_eq!(bad, Err(ledger::Refusal::Body(Error::Unauthorized)));
}

fn finish_with_two(b: &mut Book, c: Set) {
    let a = b.ask(0, b.all(), c).unwrap();
    for g in [0, 1] {
        b.sign(g, b.all(), Promise(a)).unwrap();
    }
    b.end(0, b.all(), a, c).unwrap();
}

fn two(intent: u8) -> (Thin, Thin, Op, bool) {
    let mut b = Book::default();
    b.grant(1, true, 0);
    let x = bit(b.add(Op::new(Ins(0, "aλ"), 0).v2().with(1)).unwrap());
    let y = bit(b.add(Op::new(Ins(2, "bc"), x).v2().by(1, 2)).unwrap());
    let old = bit(finish(&mut b, x | y));
    let first = b.capture(x | y);
    let z = bit(b.add(Op::new(Ins(4, "de"), y).v2().by(1, intent)).unwrap());
    let c = x | y | z;
    finish(&mut b, c);
    let live = bit(b.add(Op::new(Ins(6, "fg"), z).with(old).v2()).unwrap());
    let op = Op::new(Undo(1, 1), live).v2();
    let u = bit(b.add(op).unwrap());
    let d = b.display(b.all(), 1).unwrap();
    (first, b.capture(c), op, d.late & u == 0)
}

#[test]
fn even_two_cumulative_dictionaries_lose_a_repeat() {
    let (old, latest, u, allowed) = two(1);
    let (same, image, v, other) = two(2);
    assert_eq!((old, &latest, u), (same, &image, v));
    assert!(!allowed && other);
    assert!(!image.fits(v, false)); // A false refusal without per-layer keys.
}

#[test]
fn a_text_digest_cannot_authenticate_gate_facts_or_freshness() {
    let mut b = Book::default();
    b.grant(1, true, 0);
    let x = bit(b.add(Op::new(Ins(0, "aλ"), 0).v2().with(1)).unwrap());
    let y = bit(b.add(Op::new(Del(0, 1), x).v2().by(1, 2)).unwrap());
    let first = finish(&mut b, x | y);
    let start = b.capture(x | y);
    let mut damaged = start.clone();
    damaged.intents.remove(&(1, 2));
    let restore = Op::new(Undo(1, 2), y).v2();
    assert_eq!(start.letters, damaged.letters);
    assert_ne!(start.fits(restore, false), damaged.fits(restore, false));
    assert_eq!(start.replay(&[]).unwrap().view(x).string(), "λ");
    let z = b
        .add(Op::new(Ins(1, "bc"), y).v2().with(bit(first)))
        .unwrap();
    let second = finish(&mut b, x | y | bit(z));
    assert_ne!(first, second);
    assert_eq!(b.capture(x | y), start);
    assert_ne!(b.floor(b.all()).unwrap(), start.ids);
    let h = start.replay(&[(z, b.log[z])]).unwrap();
    assert_eq!(h.view(h.all).text, b.hot.view(b.all()).text);
}
