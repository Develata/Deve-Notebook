use super::*;

#[test]
fn touching_splices_and_same_point() {
    for (text, len, insert, result) in [("abcd", 2, "", "aXd"), ("ab", 0, "Y", "aXYb")] {
        let (db, mut e, b) = setup(text);
        let got = success(
            &mut e,
            1,
            &edit(b, false, &[(1, 0, "X"), (1, len, insert)]),
            2,
        );
        let (first, last) = (got.inline_ops[0].id, got.inline_ops[1].id);
        let mut e = db.reopen(e);
        assert_eq!(
            op(&e, first).payload,
            if len == 0 {
                ins(1, insert)
            } else {
                del(1, len)
            }
        );
        assert_eq!(op(&e, last).parents, [first].into());
        let d = read(&mut e);
        assert_eq!(d.text, result);
        let mut want = vec![(b, 0), (last, 0)];
        if len == 0 {
            want.push((first, 0))
        }
        want.push((b, len + 1));
        assert_eq!(ids(&d), want);
    }
}

#[test]
fn replace_outer_insertions_and_clean_gap() {
    for (text, len, left, right, k, result) in [
        ("LbcR", 2, true, true, 2, "LXZYR"),
        ("LbR", 1, true, false, 2, "LXZR"),
        ("LbR", 1, false, true, 1, "LZYR"),
    ] {
        let (db, mut e, b) = setup(text);
        let mut want = vec![(b, 0)];
        if left {
            want.push((admit(&mut e, &peer(b, 20, ins(1, "X"))), 0))
        }
        let y = right.then(|| admit(&mut e, &peer(b, 21, ins(1 + len, "Y"))));
        let got = success(&mut e, 1, &edit(b, false, &[(1, len, "Z")]), 2);
        let (del_id, z) = (got.inline_ops[0].id, got.inline_ops[1].id);
        let mut e = db.reopen(e);
        assert_eq!(op(&e, del_id).payload, del(1, len));
        assert_eq!(op(&e, z).payload, ins(k, "Z"));
        for id in [del_id, z] {
            assert_eq!(op(&e, id).parents, [b].into())
        }
        want.push((z, 0));
        if let Some(id) = y {
            want.push((id, 0))
        }
        want.push((b, 1 + len));
        let d = read(&mut e);
        assert_eq!(d.text, result);
        assert_eq!(ids(&d), want);
    }
}

#[test]
fn replace_both_dirty_and_pure_delete() {
    for merge in [false, true] {
        let (db, mut e, b) = setup("LbR");
        let x = admit(&mut e, &peer(b, 20, ins(1, "X")));
        let y = admit(&mut e, &peer(b, 21, ins(2, "Y")));
        failure(
            &mut e,
            1,
            &edit(b, false, &[(1, 1, "Z")]),
            Code::BaseConflictGapBroken,
        );
        let r = success(
            &mut e,
            2,
            &edit(b, merge, &[(1, 1, if merge { "Z" } else { "" })]),
            if merge { 2 } else { 1 },
        );
        let mut e = db.reopen(e);
        let d = read(&mut e);
        if merge {
            let z = r.inline_ops[1].id;
            assert_eq!(op(&e, z).payload, ins(1, "Z"));
            check_detail(
                &r,
                Detail::Overlaps(vec![codec::Overlap {
                    splice_index: 0,
                    lo: 1,
                    hi: 1,
                    reason: codec::RangeReason::GapBroken,
                }]),
            );
            let mut expected = [(x, 0), (z, 0)];
            expected.sort();
            let mut actual = ids(&d)[1..3].to_vec();
            actual.sort();
            assert_eq!(actual, expected);
            assert_eq!(ids(&d)[3..], [(y, 0), (b, 2)]);
        } else {
            assert_eq!(d.text, "LXYR");
            assert_eq!(ids(&d), [(b, 0), (x, 0), (y, 0), (b, 2)]);
        }
    }
}

#[test]
fn retyped_is_not_restored() {
    for retype in [true, false] {
        let (db, mut e, b) = setup("LbcR");
        let gone = admit(&mut e, &peer(b, 40, del(1, 1)));
        let r = edit(b, false, &[(1, 2, "Z")]);
        failure(&mut e, 1, &r, Code::BaseConflictRunBroken);
        let id = admit(
            &mut e,
            &peer(gone, 41, if retype { ins(1, "b") } else { undo(40) }),
        );
        let d = read(&mut e);
        assert_eq!(d.text, "LbcR");
        if retype {
            assert_eq!(ids(&d)[1], (id, 0));
            let bad = failure(&mut e, 2, &r, Code::BaseConflictRunBroken);
            persisted(&db.reopen(e), &bad);
        } else {
            assert_eq!(ids(&d)[1], (b, 1));
            let z = success(&mut e, 2, &r, 2).inline_ops[1].id;
            assert_eq!(ids(&read(&mut db.reopen(e))), [(b, 0), (z, 0), (b, 3)]);
        }
    }
}

#[test]
fn merge_real_delete_and_interrupted_run() {
    for hidden in [true, false] {
        let (db, mut e, b) = setup("abc");
        let other = admit(
            &mut e,
            &peer(b, 31, if hidden { del(1, 1) } else { ins(2, "X") }),
        );
        let (p, len) = if hidden { (1, 1) } else { (0, 3) };
        let r = success(&mut e, 1, &edit(b, true, &[(p, len, "")]), 1);
        let mut e = db.reopen(e);
        let d = op(&e, r.inline_ops[0].id);
        assert_eq!(d.parents, [b].into());
        assert_eq!(d.payload, del(p, len));
        assert!(r.inline_ops[0].new);
        if hidden {
            assert_eq!(ids(&read(&mut e)), [(b, 0), (b, 2)]);
            admit(&mut e, &peer(other, 32, undo(31)));
            assert_eq!(ids(&read(&mut e)), [(b, 0), (b, 2)]);
        } else {
            assert_eq!(ids(&read(&mut e)), [(other, 0)]);
        }
    }
}

#[test]
fn merge_missing_insert_neighbors() {
    for (pos, len) in [(0, 1), (1, 1), (0, 2)] {
        let (db, mut e, b) = setup("ab");
        admit(&mut e, &peer(b, 25, del(pos, len)));
        failure(
            &mut e,
            1,
            &edit(b, false, &[(1, 0, "X")]),
            Code::BaseConflictGapBroken,
        );
        let x = success(&mut e, 2, &edit(b, true, &[(1, 0, "X")]), 1).inline_ops[0].id;
        let mut want = vec![];
        if pos == 1 {
            want.push((b, 0))
        }
        want.push((x, 0));
        if pos + len == 1 {
            want.push((b, 1))
        }
        assert_eq!(ids(&read(&mut db.reopen(e))), want);
    }
}

#[test]
fn diff_counterexample() {
    let (db, mut e, b) = setup("ab");
    let x = admit(&mut e, &peer(b, 20, ins(0, "X")));
    let r = success(&mut e, 1, &whole(b, false, "ba"), 2);
    let mut e = db.reopen(e);
    let a = r.inline_ops[0].id;
    assert_eq!(op(&e, a).payload, ins(2, "a"));
    assert_eq!(op(&e, r.inline_ops[1].id).payload, del(0, 1));
    let d = read(&mut e);
    assert_eq!(d.text, "Xba");
    assert_eq!(ids(&d), [(x, 0), (b, 1), (a, 0)]);
}

#[test]
fn diff_slide_lf() {
    let (db, mut e, b) = setup("x\ny\nz\n");
    let r = success(&mut e, 1, &whole(b, false, "x\nz\n"), 1);
    let mut e = db.reopen(e);
    assert_eq!(op(&e, r.inline_ops[0].id).payload, del(1, 2));
    assert_eq!(ids(&read(&mut e)), [(b, 0), (b, 3), (b, 4), (b, 5)]);
}

#[test]
fn slide_insert_leftmost_and_clean_merge() {
    let (db, mut e, b) = setup("aab");
    let x = admit(&mut e, &peer(b, 55, ins(3, "X")));
    let r = success(&mut e, 1, &whole(b, true, "aaab"), 1);
    check_detail(&r, Detail::None);
    let mut e = db.reopen(e);
    let z = r.inline_ops[0].id;
    assert_eq!(op(&e, z).payload, ins(0, "a"));
    assert_eq!(ids(&read(&mut e)), [(z, 0), (b, 0), (b, 1), (b, 2), (x, 0)]);
}

#[test]
fn replace_internal_break() {
    let (db, mut e, b) = setup("LbcR");
    let x = admit(&mut e, &peer(b, 55, ins(2, "X")));
    let r = failure(
        &mut e,
        1,
        &edit(b, false, &[(1, 2, "Z")]),
        Code::BaseConflictRunBroken,
    );
    let Detail::BaseConflict(c) = detail(&r) else {
        panic!()
    };
    let codec::Conflict::Ranges { hunks, .. } = c.conflict else {
        panic!()
    };
    assert_eq!((hunks[0].range.lo, hunks[0].range.hi), (2, 2));
    assert_eq!(hunks[0].intruding[0].runs[0].op, x);
    let mut e = db.reopen(e);
    assert_eq!(ids(&read(&mut e)), [(b, 0), (b, 1), (x, 0), (b, 2), (b, 3)]);
}

#[test]
fn ambiguous_slide_range_boundaries_anchors_and_merge() {
    for change in [
        ins(1, "X"),
        ins(2, "X"),
        ins(3, "X"),
        del(0, 1),
        del(3, 1),
        del(2, 1),
    ] {
        let (db, mut e, b) = setup("aααR");
        admit(&mut e, &peer(b, 33, change.clone()));
        for merge in [false, true] {
            let r = failure(
                &mut e,
                1 + u8::from(merge),
                &whole(b, merge, "aαR"),
                Code::BaseConflictAmbiguousSlide,
            );
            let Detail::BaseConflict(c) = detail(&r) else {
                panic!()
            };
            let codec::Conflict::Ranges { splices, hunks } = c.conflict else {
                panic!()
            };
            let h = &hunks[0];
            assert_eq!(
                (h.splice_lo, h.splice_hi, h.range.lo, h.range.hi),
                (1, 2, 1, 3)
            );
            assert_eq!(h.candidate_starts, [1, 2]);
            if change == del(2, 1) {
                assert_eq!(
                    h.missing[0].run,
                    codec::Run {
                        op: b,
                        offset: 2,
                        len: 1
                    }
                );
                assert_eq!(
                    splices[0].surviving[0].runs,
                    [codec::Run {
                        op: b,
                        offset: 1,
                        len: 1
                    }]
                );
            }
        }
        e.close().unwrap();
        drop(db);
    }
    let (_, mut e, b) = setup("aa");
    let x = admit(&mut e, &peer(b, 24, ins(1, "X")));
    let r = failure(
        &mut e,
        1,
        &whole(b, true, "a"),
        Code::BaseConflictAmbiguousSlide,
    );
    let Detail::BaseConflict(c) = detail(&r) else {
        panic!()
    };
    let codec::Conflict::Ranges { hunks, .. } = c.conflict else {
        panic!()
    };
    assert_eq!(hunks[0].candidate_starts, [0, 1]);
    assert_eq!(hunks[0].intruding[0].runs[0].op, x);
}

#[test]
fn signed_whole_keeps_the_middle_and_replays_the_receipt() {
    // Distance 3,002 with exactly one common scalar. The old 3,000
    // candidate or a 10^6 work budget replaces the entire middle.
    let old = format!("{}中b", "a".repeat(1500));
    let draft = format!("{}中d", "c".repeat(1500));
    let (db, base) = seed_db(&old);
    let mut e = db.engine();
    assert!(e.accepts_whole_text());
    let request = whole(base, false, &draft);
    let calls = deve_core::diff::calls_on_this_thread();
    let r = success(&mut e, 1, &request, 4);
    let mut e = db.reopen(e);
    let page = read(&mut e);
    assert_eq!(page.text, draft);
    assert_eq!(ids(&page)[1500], (base, 1500));
    persisted(&e, &r);
    let signed = signatures();
    e.test_fail_next_diff_check();
    assert_eq!(receipt(run(&mut e, req("K", 1), &request)), r);
    assert_eq!(signatures(), signed);
    assert_eq!(deve_core::diff::calls_on_this_thread(), calls + 1);
}

#[test]
fn diff_fallback_run_broken() {
    let (db, b) = seed_db("azzzb");
    let mut e = diff_engine(&db, 16);
    let x = admit(&mut e, &peer(b, 22, ins(2, "X")));
    let draft = whole(b, false, "czzzd");
    let bad = failure(&mut e, 1, &draft, Code::BaseConflictRunBroken);
    e.close().unwrap();
    let mut e = diff_engine(&db, 17);
    persisted(&e, &bad);
    assert_eq!(read(&mut e).text, "azXzzb");
    let ok = success(&mut e, 2, &draft, 4);
    let mut e = db.reopen(e);
    persisted(&e, &ok);
    let d = read(&mut e);
    assert_eq!(d.text, "czXzzd");
    assert_eq!(
        ids(&d),
        [
            (ok.inline_ops[3].id, 0),
            (b, 1),
            (x, 0),
            (b, 2),
            (b, 3),
            (ok.inline_ops[1].id, 0)
        ]
    );
}

#[test]
fn chunk_parents() {
    // The first chunk needs gH. The second inherits it. At 278 bytes
    // even a mutant adding the Delete to Y's parents still fits.
    let mut first = world().get("t0").op.clone();
    first.payload = ins(0, "LbcR");
    let frame = signed(&first, "D1");
    let b = id(&frame);
    let db = Db::new(&[fixture("g1"), fixture("c0"), fixture("gH"), frame]);
    let mut e = db.engine();
    e.test_set_chunk_bound(278);
    let r = success(&mut e, 1, &edit(b, false, &[(1, 2, "XY")]), 3);
    let mut e = db.reopen(e);
    let d = read(&mut e);
    assert_eq!(d.text, "LXYR");
    let g = id(&fixture("gH"));
    let (delete, x, y) = (r.inline_ops[0].id, r.inline_ops[1].id, r.inline_ops[2].id);
    for (id, parent, payload) in [
        (delete, b, del(1, 2)),
        (x, b, ins(2, "X")),
        (y, x, ins(3, "Y")),
    ] {
        let built = op(&e, id);
        assert_eq!(built.parents, [parent].into());
        assert_eq!(built.payload, payload);
        assert_eq!(
            built.auth_deps,
            if id == y {
                Frontier::root()
            } else {
                [g].into()
            }
        );
    }
    assert_eq!(ids(&d), [(b, 0), (x, 0), (y, 0), (b, 3)]);
}

#[test]
fn chunk_chain_then_earlier_splice() {
    let (db, mut e, b) = setup("LbcR");
    e.test_set_chunk_bound(278);
    let text = "🙂".repeat(10);
    let got = success(&mut e, 1, &edit(b, false, &[(0, 0, "!"), (1, 2, &text)]), 4);
    let [delete, x, y, z] = std::array::from_fn(|i| got.inline_ops[i].id);
    let mut e = db.reopen(e);
    assert_eq!(op(&e, x).payload, ins(2, &"🙂".repeat(8)));
    let last = op(&e, y);
    assert_eq!(last.parents, [x].into());
    assert_eq!(last.payload, ins(10, "🙂🙂"));
    assert_eq!(op(&e, z).parents, [delete, y].into());
    let page = read(&mut e);
    assert_eq!(page.text, format!("!L{text}R"));
    assert_eq!(ids(&page)[10..], [(y, 0), (y, 1), (b, 3)]);
}

#[test]
fn chunked_insert() {
    let db = Db::host();
    let mut e = db.engine();
    let cap = (1 << 20) - 277;
    let prefix = "λ".repeat((cap - 1) / 2);
    let input = format!("{prefix}🙂{}", "y".repeat(400));
    assert!(input.len() > 1 << 20);
    let t = world().id("t0");
    let r = success(&mut e, 1, &edit(t, false, &[(1, 0, &input)]), 2);
    let mut e = db.reopen(e);
    persisted(&e, &r);
    let (x, y) = (r.inline_ops[0].id, r.inline_ops[1].id);
    let first = op(&e, x);
    assert_eq!(first.parents, [t].into());
    assert_eq!(first.auth_deps, [id(&fixture("gH"))].into());
    assert_eq!(first.payload, ins(1, &prefix));
    let last = op(&e, y);
    assert_eq!(last.parents, [x].into());
    assert!(last.auth_deps.is_empty());
    assert_eq!(
        last.payload,
        ins(1 + prefix.chars().count() as u32, &input[prefix.len()..])
    );
    assert_eq!(first.intent, last.intent);
    assert_eq!(read(&mut e).text, format!("a{input}b"));
}
