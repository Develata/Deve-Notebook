use super::*;

fn flags(d: DocId) -> [(Target, bool); 2] {
    [(Target::Tree, true), (Target::Doc(d), true)]
}
fn parent(e: &mut Engine, d: DocId) -> Option<NodeId> {
    tree(e, MAIN).1.iter().find(|n| n.id == d).map(|n| n.parent)
}
fn directory(e: &mut Engine, n: u8, intent: u64, name: &str) -> NodeId {
    let r = request(Command::DirCreate {
        parent: NodeId::ROOT,
        base: base(intent),
        name,
    });
    NodeId(one(&committed(e, n, &r)).0)
}
pub(super) fn created(e: &mut Engine) -> (DocId, OpId) {
    let d = make(e, 1, base(100), NodeId::ROOT, "new");
    let p = write(e, 2, d, at(100, [OpId(d.0)]), 0, 0, "🦀");
    (d, p)
}

#[test]
fn create_undo_redo_and_duplicate_refusal() {
    let db = Db::host();
    let mut e = db.engine();
    let (d, p) = created(&mut e);
    let before = read(&mut e, MAIN, d).1;
    assert_eq!(before.text, "🦀");
    assert_eq!(parent(&mut e, d), Some(NodeId::ROOT));
    let r = undo(at(101, [p]), 100);
    let u = apply(&mut e, 3, &r, &flags(d));
    let mut e = db.reopen(e);
    persisted(&e, &u);
    assert_eq!(parent(&mut e, d), None);
    assert_eq!(read(&mut e, MAIN, d).1.text, "");
    for (id, dag, h) in [
        (ids(&u)[0], Target::Tree, OpId(d.0)),
        (ids(&u)[1], Target::Doc(d), p),
    ] {
        exact(
            &e,
            id,
            Op {
                target: dag,
                ..control_op(101, [h].into(), undo_payload(100))
            },
        );
    }
    let reads = e.test_command_reads();
    reject(
        &mut e,
        4,
        &r,
        Code::TargetUnplaced,
        Detail::TreePositions(vec![TreePositions {
            node: d,
            base: pos(NodeId::ROOT, "new"),
            current: None,
        }]),
    );
    assert_eq!(e.test_command_reads().previews, reads.previews);
    let rr = redo(next_at(&e, &r, &u, 102), ids(&u));
    let v = apply(&mut e, 5, &rr, &flags(d));
    let mut e = db.reopen(e);
    persisted(&e, &v);
    assert_eq!(parent(&mut e, d), Some(NodeId::ROOT));
    assert_eq!(read(&mut e, MAIN, d).1, before);
    for (o, t) in ids(&v).into_iter().zip(ids(&u)) {
        exact(
            &e,
            o,
            Op {
                target: op(&e, t).target,
                ..control_op(102, [t].into(), Payload::Revert { targets: vec![t] })
            },
        );
    }
    let dup = apply(
        &mut e,
        6,
        &rr,
        &[(Target::Tree, false), (Target::Doc(d), false)],
    );
    assert_eq!(ids(&dup), ids(&v));
    assert!(dup.inline_ops.iter().all(|o| !o.new));
    assert_eq!(e.test_command_reads().previews, 0);
}

fn next_at(e: &Engine, r: &RequestV1<'_>, got: &Receipt, n: u64) -> CommandBase {
    at(n, next(e, r, got))
}

#[test]
fn trash_undo_redo() {
    let db = Db::host();
    let mut e = db.engine();
    let d = doc();
    let p = write(&mut e, 1, d, at(70, [world().id("t0")]), 2, 0, "+");
    let t = trash(&mut e, 2, d, at(70, [world().id("m1")]));
    assert_eq!(parent(&mut e, d), Some(NodeId::TRASH));
    let r = undo(at(71, [p, t]), 70);
    let u = apply(&mut e, 3, &r, &flags(d));
    let mut e = db.reopen(e);
    persisted(&e, &u);
    assert_eq!(parent(&mut e, d), Some(NodeId::ROOT));
    assert_eq!(text(&mut e).text, "ab");
    let rr = redo(next_at(&e, &r, &u, 72), ids(&u));
    let got = apply(&mut e, 4, &rr, &flags(d));
    let mut e = db.reopen(e);
    persisted(&e, &got);
    assert_eq!(parent(&mut e, d), Some(NodeId::TRASH));
    let page = text(&mut e);
    assert_eq!(page.text, "ab+");
    assert_eq!(page.runs.last().unwrap().op, p);
}

#[test]
fn unrelated_directory() {
    let db = Db::host();
    let mut e = db.engine();
    let a = directory(&mut e, 1, 70, "a");
    let b = directory(&mut e, 2, 71, "b");
    let d = make(&mut e, 3, at(72, [OpId(b.0)]), b, "file");
    let p = write(&mut e, 4, d, at(73, [OpId(d.0)]), 0, 0, "x");
    let t = trash(&mut e, 5, a, at(73, [OpId(d.0)]));
    let current = trash(&mut e, 6, b, at(74, [t]));
    let before = tree(&mut e, MAIN);
    let got = reject(
        &mut e,
        7,
        &undo(at(75, [p, t]), 73),
        Code::BaseConflictMovedToTrash,
        Detail::BaseConflict(BaseConflict {
            doc: d,
            base: sorted([p, t]),
            current: sorted([p, current]),
            text_heads: vec![p],
            tree_heads: vec![current],
            conflict: Conflict::MovedToTrash(b),
        }),
    );
    let mut e = db.reopen(e);
    persisted(&e, &got);
    assert_eq!(tree(&mut e, MAIN), before);
    assert_eq!(parent(&mut e, a), Some(NodeId::TRASH));
    assert_eq!(parent(&mut e, b), Some(NodeId::TRASH));
    assert_eq!(parent(&mut e, d), Some(b));
    assert_eq!(read(&mut e, MAIN, d).1.text, "x");
}
pub(super) fn sorted(mut pair: [OpId; 2]) -> Vec<OpId> {
    pair.sort();
    pair.into()
}

#[test]
fn e12_unplaced_in_base_trashed_now() {
    let db = Db::host();
    let mut e = db.engine();
    let x = directory(&mut e, 1, 70, "x");
    let d = make(&mut e, 2, at(71, [OpId(x.0)]), x, "file");
    let p = write(&mut e, 3, d, at(72, [OpId(d.0)]), 0, 0, "x");
    let flags = [(Target::Tree, true)];
    let u = one(&apply(&mut e, 4, &undo(at(73, [OpId(d.0)]), 70), &flags));
    assert_eq!(parent(&mut e, x), None);
    assert_eq!(parent(&mut e, d), Some(x));
    let v = one(&apply(&mut e, 5, &redo(at(74, [u]), [u]), &flags));
    trash(&mut e, 6, x, at(75, [v]));
    let got = reject(
        &mut e,
        7,
        &undo(at(76, [p, u]), 72),
        Code::TargetTrashed,
        Detail::TreePositions(vec![
            TreePositions {
                node: x,
                base: None,
                current: pos(NodeId::TRASH, "x"),
            },
            TreePositions {
                node: d,
                base: pos(x, "file"),
                current: pos(x, "file"),
            },
        ]),
    );
    let mut e = db.reopen(e);
    persisted(&e, &got);
    assert_eq!(parent(&mut e, x), Some(NodeId::TRASH));
    assert_eq!(parent(&mut e, d), Some(x));
    assert_eq!(read(&mut e, MAIN, d).1.text, "x");
}

#[test]
fn dead_in_both_reason_from_t0() {
    let db = Db::host();
    let mut e = db.engine();
    let x = directory(&mut e, 1, 70, "x");
    let d = make(&mut e, 2, at(71, [OpId(x.0)]), x, "file");
    let p = write(&mut e, 3, d, at(71, [OpId(d.0)]), 0, 0, "x");
    let t = trash(&mut e, 4, x, at(72, [OpId(d.0)]));
    // T0: trashed via x. T1: d no longer has a position.
    reject(
        &mut e,
        5,
        &undo(at(73, [p, t]), 71),
        Code::TargetTrashed,
        Detail::TreePositions(vec![
            TreePositions {
                node: x,
                base: pos(NodeId::TRASH, "x"),
                current: pos(NodeId::TRASH, "x"),
            },
            TreePositions {
                node: d,
                base: pos(x, "file"),
                current: pos(x, "file"),
            },
        ]),
    );
}

#[test]
fn redo_preview_preserves_an_unplaced_ancestor_before_it_moves_to_trash() {
    let db = Db::host();
    let mut e = db.engine();
    let x = directory(&mut e, 1, 70, "x");
    let d = make(&mut e, 2, at(71, [OpId(x.0)]), x, "file");
    let p = write(&mut e, 3, d, at(72, [OpId(d.0)]), 0, 0, "x");
    let text = one(&apply(
        &mut e,
        4,
        &undo(at(73, [p]), 72),
        &[(Target::Doc(d), true)],
    ));
    let t = trash(&mut e, 5, x, at(70, [OpId(d.0)]));
    let movement = one(&apply(
        &mut e,
        6,
        &undo(at(74, [t]), 70),
        &[(Target::Tree, true)],
    ));
    // Both the creation and the trash move of x were undone. A joint
    // redo would place x in TRASH, but the refusal names the old hole.
    assert_eq!(parent(&mut e, x), None);
    assert_eq!(parent(&mut e, d), Some(x));
    let mut positions = vec![
        TreePositions {
            node: x,
            base: None,
            current: None,
        },
        TreePositions {
            node: d,
            base: pos(x, "file"),
            current: pos(x, "file"),
        },
    ];
    positions.sort_by_key(|p| p.node);
    for (n, branch) in [(7, MAIN), (8, B)] {
        let base = CommandBase {
            branch,
            ..at(75, [text, movement])
        };
        reject(
            &mut e,
            n,
            &redo(base, [text, movement]),
            Code::TargetUnplaced,
            Detail::TreePositions(positions.clone()),
        );
    }
    let mut e = db.reopen(e);
    assert_eq!(parent(&mut e, x), None);
    assert_eq!(parent(&mut e, d), Some(x));
}

#[test]
fn tree_only_while_trashed() {
    let db = Db::host();
    let mut e = db.engine();
    let t = trash(&mut e, 1, doc(), at(70, [world().id("m1")]));
    apply(&mut e, 2, &undo(at(71, [t]), 70), &[(Target::Tree, true)]);
    assert_eq!(parent(&mut e, doc()), Some(NodeId::ROOT));
    assert_eq!(text(&mut e).text, "ab");
}

#[test]
fn mixed_flags_and_next_base_resend() {
    let db = Db::host();
    let mut e = db.engine();
    let mut docs = [doc(), NodeId(world().id("m1").0)];
    docs.sort();
    let [a, b] = docs;
    let mut heads = Vec::new();
    for (n, d) in [(1, b), (2, a)] {
        let h = if d == doc() {
            world().id("t0")
        } else {
            OpId(d.0)
        };
        heads.push(write(&mut e, n, d, at(80, [h]), 0, 0, "x"));
    }
    let other = one(&apply(
        &mut e,
        3,
        &undo(at(81, [heads[0]]), 80),
        &[(Target::Doc(b), true)],
    ));
    // Neither document control covers this tree head. A next base
    // reconstructed from the receipt alone would silently lose it.
    let independent = OpId(directory(&mut e, 7, 85, "independent").0);
    let r = undo(at(82, [heads[0], heads[1], independent]), 80);
    let got = apply(
        &mut e,
        4,
        &r,
        &[(Target::Doc(a), true), (Target::Doc(b), false)],
    );
    let want: Frontier = ids(&got).into_iter().chain([independent]).collect();
    assert_eq!(next(&e, &r, &got), want);
    let later = write(&mut e, 5, b, at(83, [ids(&got)[1], other]), 0, 0, "later");
    write(&mut e, 6, a, at(84, [ids(&got)[0]]), 0, 0, "new");
    let mut e = db.reopen(e);
    let before = signatures();
    let again = receipt(run(&mut e, req("K", 4), &r));
    assert_eq!(again, got);
    assert_eq!(signatures(), before);
    assert_eq!(next(&e, &r, &again), want);
    assert!(!want.contains(&later));
    assert!(read(&mut e, MAIN, b).1.text.starts_with("later"));
}

/// The base holds a head of each document, and a refusal reads its tree
/// without asking every one of them about every row.
#[test]
fn a_refusal_reads_the_base_tree_at_its_own_head() {
    let db = Db::host();
    let mut e = db.engine();
    let mut docs = Vec::new();
    let mut heads = Vec::new();
    for n in 0..12 {
        let d = make(&mut e, n, base(90), NodeId::ROOT, &format!("doc{n}"));
        docs.push(d);
        heads.push(write(&mut e, 20 + n, d, at(91, [OpId(d.0)]), 0, 0, "x"));
    }
    // Rows the base does not cover.
    for n in 40..60 {
        directory(&mut e, n, 92, &format!("dir{n}"));
    }
    let t = trash(&mut e, 60, docs[0], at(92, [heads[0]]));
    let reads = e.test_command_reads();
    let mut sorted_heads = heads.clone();
    sorted_heads.sort();
    reject(
        &mut e,
        61,
        &undo(at(93, heads.iter().copied().collect::<Frontier>()), 91),
        Code::BaseConflictMovedToTrash,
        Detail::BaseConflict(BaseConflict {
            doc: docs[0],
            base: sorted_heads,
            current: sorted([heads[0], t]),
            text_heads: vec![heads[0]],
            tree_heads: vec![t],
            conflict: Conflict::MovedToTrash(docs[0]),
        }),
    );
    let got = e.test_command_reads();
    assert_eq!(got.scanned - reads.scanned, 35);
    let probes = got.membership - reads.membership;
    assert!(probes < 2 * 35, "{probes}");
}

/// The other way round: one member of the base stands for many heads of the
/// tree.
#[test]
fn a_refusal_reads_the_base_tree_at_one_member_above_many_heads() {
    let db = Db::host();
    let mut e = db.engine();
    let d = make(&mut e, 1, base(90), NodeId::ROOT, "doc");
    let p = write(&mut e, 2, d, at(91, [OpId(d.0)]), 0, 0, "p");
    let mut beside = op(&e, OpId(d.0));
    beside.parents = [OpId(d.0)].into();
    beside.auth_deps = Frontier::root();
    let mut q = op(&e, p);
    let mut deps = Vec::new();
    for n in 0..65 {
        beside.payload = Payload::Move(TreeMove {
            child: NodeRef::New(NodeKind::Dir),
            new_parent: NodeId::ROOT,
            name: format!("dir{n}"),
        });
        deps.push(admit(&mut e, &signed(&beside, "K")));
    }
    q.parents = [p].into();
    q.auth_deps = deps.into_iter().collect();
    let q = admit(&mut e, &signed(&q, "K"));
    let t = trash(&mut e, 3, d, at(92, [q]));
    let reads = e.test_command_reads();
    reject(
        &mut e,
        4,
        &undo(at(93, [q]), 91),
        Code::BaseConflictMovedToTrash,
        Detail::BaseConflict(BaseConflict {
            doc: d,
            base: vec![q],
            current: sorted([q, t]),
            text_heads: vec![q],
            tree_heads: vec![t],
            conflict: Conflict::MovedToTrash(d),
        }),
    );
    let got = e.test_command_reads();
    let (rows, probes) = (
        got.scanned - reads.scanned,
        got.membership - reads.membership,
    );
    assert!(rows > 65 && probes < 4 * rows, "{rows} {probes}");
}

/// Two documents below one trashed directory. The undo brings the first back
/// and takes the second's position: what the first's path showed must refuse
/// the second.
#[test]
fn a_shared_dead_ancestor_stops_a_later_document() {
    let db = Db::host();
    let mut e = db.engine();
    let x = directory(&mut e, 1, 70, "x");
    let y = NodeId(
        one(&committed(
            &mut e,
            2,
            &request(Command::DirCreate {
                parent: x,
                base: at(71, [OpId(x.0)]),
                name: "y",
            }),
        ))
        .0,
    );
    let one = make(&mut e, 3, at(72, [OpId(y.0)]), y, "72");
    let two = make(&mut e, 4, at(73, [OpId(one.0)]), y, "73");
    // The undo takes the intent that made the later of them by raw ID.
    let (first, last, n) = if one < two {
        (one, two, 73)
    } else {
        (two, one, 72)
    };
    let p = write(&mut e, 5, first, at(n, [OpId(first.0)]), 0, 0, "p");
    let q = write(&mut e, 6, last, at(n, [OpId(last.0)]), 0, 0, "q");
    let t = trash(&mut e, 7, x, at(n, [OpId(two.0)]));
    let before = tree(&mut e, MAIN);
    reject(
        &mut e,
        8,
        &undo(at(74, [p, q, t]), n),
        Code::TargetTrashed,
        Detail::TreePositions({
            let mut rows = [(x, NodeId::TRASH, "x".into()), (last, y, format!("{n}"))].map(
                |(node, parent, name): (_, _, String)| TreePositions {
                    node,
                    base: pos(parent, &name),
                    current: pos(parent, &name),
                },
            );
            rows.sort_by_key(|row| row.node);
            rows.into()
        }),
    );
    assert_eq!(tree(&mut e, MAIN), before);
}
