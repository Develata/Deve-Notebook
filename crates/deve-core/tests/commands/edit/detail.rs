use super::*;
use codec::{
    Anchor, BaseConflict, Conflict, Hunk, Missing, Overlap, RangeReason::*, Run, Segment,
    Splice as Surviving,
};
use serde_json::Value;

fn cid(op: OpId, offset: u32) -> Anchor {
    Anchor::Char(CharId { op, offset })
}
fn run_id(op: OpId, offset: u32, len: u32) -> Run {
    Run { op, offset, len }
}
fn segment(lo: u32, op: OpId, offset: u32, len: u32) -> Segment {
    Segment {
        lo,
        hi: lo + len,
        runs: vec![run_id(op, offset, len)],
    }
}
fn conflict(r: &Receipt) -> BaseConflict {
    let Detail::BaseConflict(c) = detail(r) else {
        panic!()
    };
    c
}
fn item(i: usize) -> &'static Value {
    static V: OnceLock<Value> = OnceLock::new();
    &V.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../../../docs/research/2026-12-15-p5-vectors/vectors_item6.json"
        ))
        .unwrap()
    })["cases"][i - 1]
}
fn record(
    digest: [u8; 32],
    ops: Vec<codec::ReceiptOp>,
    detail: Detail,
    code: Option<&str>,
) -> codec::EncodedRecord {
    let outcome = if let Some(code) = code {
        codec::Outcome::Rejected {
            code: code.into(),
            failing: None,
            detail,
        }
    } else {
        codec::Outcome::Committed { ops, detail }
    };
    codec::encode(&codec::RequestRecord {
        digest,
        form: codec::Form::Command,
        outcome,
        received: None,
    })
    .unwrap()
}

// Item 6 uses synthetic fixture hashes, not signed operation IDs. Verify
// the live receipt with its own IDs and independently reproduce the frozen
// fingerprint with the fixture envelope over the same generated detail.
fn compare_record(r: &Receipt, i: usize, fixture_detail: Detail) {
    let v = &item(i)["record"];
    let input = &v["inputs"];
    let code = input["code"].as_str();
    let live = record(r.digest, r.inline_ops.clone(), detail(r), code);
    assert_eq!(live.fingerprint, Some(r.fingerprint));
    let (tag, bytes) = codec::encode_detail(&fixture_detail).unwrap();
    assert_eq!(tag, r.detail_tag);
    assert_eq!(bytes, unhex(v["detail_hex"].as_str().unwrap()));
    let ops = input["ops"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| codec::ReceiptOp {
            id: OpId(unhex_array(row[0].as_str().unwrap())),
            new: row[1].as_bool().unwrap(),
        })
        .collect::<Vec<_>>();
    assert_eq!(ops.len(), r.inline_ops.len());
    let fixture = record(
        unhex_array(input["digest"].as_str().unwrap()),
        ops,
        fixture_detail,
        code,
    );
    assert_eq!(
        fixture.fingerprint,
        Some(unhex_array(v["fingerprint"].as_str().unwrap()))
    );
}

fn hidden(i: usize) -> Receipt {
    let (db, mut e, b) = setup("abcde");
    admit(&mut e, &peer(b, 30, del(2, 1)));
    let x = (i != 2).then(|| admit(&mut e, &peer(b, 31, ins(if i == 1 { 2 } else { 3 }, "X"))));
    assert_eq!(read(&mut e).text, item(i)["C"].as_str().unwrap());
    let got = success(&mut e, 1, &edit(b, true, &[(1, 3, "")]), 1);
    let mut e = db.reopen(e);
    persisted(&e, &got);
    assert_eq!(
        got.inline_detail.as_deref().unwrap(),
        unhex(item(i)["record"]["detail_hex"].as_str().unwrap())
    );
    compare_record(&got, i, detail(&got));
    let mut expected = vec![(b, 0)];
    if let Some(x) = x {
        expected.push((x, 0))
    }
    expected.push((b, 4));
    assert_eq!(ids(&read(&mut e)), expected);
    got
}
#[test]
fn hidden_x2() {
    hidden(1);
}
#[test]
fn hidden_mirror() {
    hidden(3);
}
#[test]
fn merge_hidden_receipts() {
    let (a, b) = (hidden(2), hidden(1));
    assert_eq!(a.digest, b.digest);
    assert_eq!(a.inline_ops, b.inline_ops);
    assert_ne!(a.inline_detail, b.inline_detail);
    assert_ne!(a.fingerprint, b.fingerprint);
}

#[test]
fn hidden_restored_and_shared_slot() {
    let (db, mut e, t) = setup("aXb");
    let b = admit(&mut e, &peer(t, 21, del(1, 1)));
    let u = admit(&mut e, &peer(b, 22, undo(21)));
    admit(&mut e, &peer(u, 23, del(2, 1)));
    assert_eq!(ids(&read(&mut e)), [(t, 0), (t, 1)]);
    let r = success(&mut e, 1, &edit(b, true, &[(0, 2, "")]), 1);
    let mut e = db.reopen(e);
    persisted(&e, &r);
    compare_record(&r, 4, detail(&r));
    assert_eq!(ids(&read(&mut e)), [(t, 1)]);
    let (db, mut e, b) = setup("abcdef");
    let x = admit(&mut e, &peer(b, 25, ins(4, "X")));
    let y = admit(&mut e, &peer(b, 26, ins(3, "Y")));
    admit(&mut e, &peer(b, 27, del(1, 4)));
    assert_eq!(ids(&read(&mut e)), [(b, 0), (y, 0), (x, 0), (b, 5)]);
    let r = success(&mut e, 1, &edit(b, true, &[(1, 2, ""), (3, 2, "")]), 2);
    let e = db.reopen(e);
    persisted(&e, &r);
    compare_record(&r, 5, detail(&r));
}

#[test]
fn two_hunk_refusal() {
    let (db, mut e, b) = setup("abc");
    let x = admit(&mut e, &peer(b, 21, ins(2, "X")));
    let d = admit(&mut e, &peer(b, 22, del(1, 1)));
    let r = failure(
        &mut e,
        1,
        &edit(b, false, &[(1, 0, "Y"), (1, 2, "")]),
        Code::BaseConflictGapBroken,
    );
    let mut e = db.reopen(e);
    persisted(&e, &r);
    assert_eq!(ids(&read(&mut e)), [(b, 0), (x, 0), (b, 2)]);
    let actual = conflict(&r);
    let Conflict::Ranges { hunks, .. } = &actual.conflict else {
        panic!()
    };
    assert_eq!(hunks.len(), 3);
    assert_eq!(hunks[0].intruding, [segment(1, x, 0, 1)]);
    assert!(hunks[1..].iter().all(|h| h.intruding.is_empty()));
    let f = &item(6)["record"]["inputs"]["detail"];
    let id = |v: &Value| OpId(unhex_array(v.as_str().unwrap()));
    // Map only the four fixture identities, leaving every coordinate,
    // count and reason exactly as received.
    let mut bytes = r.inline_detail.clone().unwrap();
    for (old, new) in [
        (b, id(&f["B"][0])),
        (x, id(&f["hunks"][0]["intruding_C"][0][2][0][0])),
        (d, id(&f["C"][1])),
        (OpId(doc().0), id(&f["doc"])),
    ] {
        while let Some(at) = bytes.windows(32).position(|w| w == old.0) {
            bytes[at..at + 32].copy_from_slice(&new.0);
        }
    }
    // The order of the real heads can differ from that of the fixtures.
    for start in [80, 152] {
        if bytes[start..start + 32] > bytes[start + 32..start + 64] {
            bytes[start..start + 64].rotate_left(32);
        }
    }
    compare_record(&r, 6, codec::decode_detail(16, &bytes).unwrap());
}

#[test]
fn stale_overlap() {
    let (db, mut e, b) = setup("a🙂bc");
    let q = admit(&mut e, &peer(b, 21, ins(0, "Q")));
    let x = admit(&mut e, &peer(b, 22, ins(2, "X")));
    let r = failure(
        &mut e,
        1,
        &edit(b, false, &[(1, 2, ""), (4, 0, "never")]),
        Code::BaseConflictRunBroken,
    );
    let mut e = db.reopen(e);
    persisted(&e, &r);
    let heads: Frontier = [q, x].into();
    let current: Vec<_> = heads.iter().copied().collect();
    check_detail(
        &r,
        Detail::BaseConflict(BaseConflict {
            doc: doc(),
            base: vec![b],
            current: current.clone(),
            text_heads: current,
            tree_heads: vec![world().id("c0")],
            conflict: Conflict::Ranges {
                splices: vec![Surviving {
                    index: 0,
                    surviving: vec![segment(2, b, 1, 1), segment(4, b, 2, 1)],
                }],
                hunks: vec![Hunk {
                    range: Overlap {
                        splice_index: 0,
                        lo: 2,
                        hi: 2,
                        reason: RunBroken,
                    },
                    splice_lo: 1,
                    splice_hi: 3,
                    left: cid(b, 1),
                    right: cid(b, 2),
                    intruding: vec![segment(3, x, 0, 1)],
                    missing: vec![],
                    candidate_starts: vec![],
                }],
            },
        }),
    );
    let page = read(&mut e);
    assert_eq!(page.text, "Qa🙂Xbc");
    assert_eq!(ids(&page), [(q, 0), (b, 0), (b, 1), (x, 0), (b, 2), (b, 3)]);
}

#[test]
fn x9_repeated_missing_and_merged_offsets() {
    for len in [1, 2] {
        let (db, mut e, b) = setup("LabcR");
        let d = admit(&mut e, &peer(b, 21, del(1, len)));
        let r = failure(
            &mut e,
            1,
            &edit(b, false, &[(1, len, ""), (1 + len, 0, "X")]),
            Code::BaseConflictRunBroken,
        );
        let e = db.reopen(e);
        persisted(&e, &r);
        assert_eq!(r.detail_bytes, 699);
        let c = conflict(&r);
        assert_eq!(c.current, [d]);
        let Conflict::Ranges { hunks, .. } = c.conflict else {
            panic!()
        };
        for (h, n) in hunks.iter().zip([len, 1]) {
            assert_eq!(
                h.missing,
                [Missing {
                    run: run_id(b, 1 + len - n, n),
                    left: cid(b, 0),
                    right: cid(b, 1 + len)
                }]
            );
        }
    }
}

#[test]
fn conflict_detail_pages() {
    let (db, mut e, b) = setup("ab");
    let x = admit(&mut e, &peer(b, 21, ins(1, "X")));
    let y = admit(&mut e, &peer(x, 22, ins(2, "Y")));
    let r = failure(
        &mut e,
        1,
        &edit(b, false, &vec![(1, 0, "Z"); 1100]),
        Code::BaseConflictGapBroken,
    );
    assert!(r.inline_detail.is_none());
    let e = db.reopen(e);
    persisted(&e, &r);
    let mut bytes = vec![];
    for page in 0..r.detail_bytes.div_ceil(65536) {
        let deve_ledger::store::PageAnswer::Page(chunk) = e
            .request_detail(r.key, r.digest, r.fingerprint, codec::Section::Detail, page)
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(
            chunk.len() as u64,
            (r.detail_bytes - page * 65536).min(65536)
        );
        bytes.extend(chunk);
    }
    let expected = Detail::BaseConflict(BaseConflict {
        doc: doc(),
        base: vec![b],
        current: vec![y],
        text_heads: vec![y],
        tree_heads: vec![world().id("c0")],
        conflict: Conflict::Ranges {
            splices: (0..1100)
                .map(|index| Surviving {
                    index,
                    surviving: vec![],
                })
                .collect(),
            hunks: (0..1100)
                .map(|splice_index| Hunk {
                    range: Overlap {
                        splice_index,
                        lo: 1,
                        hi: 1,
                        reason: GapBroken,
                    },
                    splice_lo: 1,
                    splice_hi: 1,
                    left: cid(b, 0),
                    right: cid(b, 1),
                    intruding: if splice_index == 0 {
                        vec![Segment {
                            lo: 1,
                            hi: 3,
                            runs: vec![run_id(x, 0, 1), run_id(y, 0, 1)],
                        }]
                    } else {
                        vec![]
                    },
                    missing: vec![],
                    candidate_starts: vec![],
                })
                .collect(),
        },
    });
    assert_eq!(bytes, codec::encode_detail(&expected).unwrap().1);
    assert_eq!(codec::decode_detail(16, &bytes).unwrap(), expected);
    let full = record(
        r.digest,
        vec![],
        expected,
        Some(Code::BaseConflictGapBroken.name()),
    );
    assert_eq!(full.fingerprint, Some(r.fingerprint));
}
