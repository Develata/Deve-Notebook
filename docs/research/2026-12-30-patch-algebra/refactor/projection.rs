//! Two MAIN heads crossed with two proposal heads. The expected sets use the four
//! input edges alone. No reachability query or admission log constructs the answer.
use crate::fixture::*;
use deve_core::{At, DocumentPage, Engine, Scope, SnapshotPage};
use deve_ledger::{
    encode, op_id,
    store::{
        DeliveryHeads, Reader, Receipt, RequestStatus,
        codec::{self, Detail},
    },
};
use deve_model::{
    BranchId, DocId, Frontier, IntentId, IntentKey, NodeId, Op, OpId, Payload, Target,
    request::{Command, CommandBase},
};
use std::num::NonZeroUsize;

use Edge::*;

struct Case {
    branch: BranchId,
    edge: [[Edge; 2]; 2],
}

impl Case {
    fn new(index: u8) -> Self {
        let mut code = index;
        let edge = std::array::from_fn(|_| {
            std::array::from_fn(|_| {
                let value = [Absent, Evidence, Parent][usize::from(code % 3)];
                code /= 3;
                value
            })
        });
        let mut line = [0x71; 16];
        line[0] = index;
        Self {
            branch: BranchId(line),
            edge,
        }
    }

    fn any(&self, j: usize, relation: Edge) -> bool {
        self.edge.iter().any(|row| row[j] == relation)
    }
}

struct Scene {
    doc: DocId,
    seed: Op,
    p: OpId,
    main: [OpId; 2],
    foreign: [OpId; 2],
}

impl Scene {
    fn new(e: &mut Engine) -> Self {
        // p and both MAIN successors share one intent. Neither successor sees the other.
        let (doc, p) = create(e, 102);
        let seed = e.test_reader().at_cut(|cut| cut.op(p)).unwrap().unwrap();
        let [x, y, s] = [(MAIN, '甲'), (MAIN, '乙'), (PROPOSAL, '外')].map(|(b, c)| {
            insertion(
                &seed,
                b,
                if b == MAIN { 102 } else { 108 },
                c,
                [p].into(),
                Frontier::root(),
            )
        });
        let main = [id(&x), id(&y)];
        let sibling = id(&s);
        receive(e, &[x, y, s], 3, false);
        let tree = submit(
            e,
            3,
            Command::DocCreate {
                base: base(109, [OpId(doc.0)]),
                parent: NodeId::ROOT,
                name: "other",
            },
        )
        .inline_ops[0]
            .id;
        Self {
            doc,
            seed,
            p,
            main,
            foreign: [tree, sibling],
        }
    }

    fn proposals(&self, case: &Case) -> [Vec<u8>; 2] {
        std::array::from_fn(|i| {
            let by = |edge| {
                (0..2)
                    .filter(move |&j| case.edge[i][j] == edge)
                    .map(|j| self.main[j])
            };
            let mut parents: Frontier = by(Parent).collect();
            if parents.is_empty() {
                parents = [self.p].into();
            }
            let auth = by(Evidence).chain([self.foreign[i]]).collect();
            insertion(
                &self.seed,
                case.branch,
                103 + i as u64,
                ['丙', '丁'][i],
                parents,
                auth,
            )
        })
    }
}

fn check_heads(
    rd: &Reader,
    live: &mut DeliveryHeads,
    scene: &Scene,
    b: BranchId,
    admitted: OpId,
    own: Frontier,
    want: Frontier,
) {
    let target = Target::Doc(scene.doc);
    let main = scene.main;
    let groups = [(target, b), (target, MAIN), (target, b)];
    let step = rd.advance_delivery(live).unwrap().unwrap().unwrap();
    assert_eq!(step.admissions, [admitted]);
    assert_eq!(live.position(), step.position);
    let rebuilt = rd.delivery_heads(step.position, &groups).unwrap().unwrap();
    assert_eq!(rebuilt.heads(), &[want.clone(), main.into(), want.clone()]);
    assert_eq!(live.heads(), rebuilt.heads());
    assert_eq!(rd.at_cut(|cut| cut.heads(target, b)).unwrap(), want);
    let main = Frontier::from(main);
    for adapter in crate::screen::ADAPTERS {
        assert_eq!(adapter.read(rd, &own, &main).unwrap(), want);
    }
}

fn read(e: &mut Engine, d: DocId, b: BranchId, at: At) -> DocumentPage {
    let page = e
        .view_get(b, &at, Scope::Document(d), None, NonZeroUsize::MAX)
        .unwrap();
    assert!(page.next.is_none());
    let SnapshotPage::Document(doc) = page.items else {
        panic!()
    };
    doc
}

fn sources(doc: &DocumentPage, scene: &Scene, q: [OpId; 2]) -> Frontier {
    let known = [scene.p, scene.main[0], scene.main[1], q[0], q[1]];
    let mut text = String::new();
    for r in &doc.runs {
        assert_eq!((r.offset, r.len, r.author), (0, 1, scene.seed.author));
        let at = known.iter().position(|op| *op == r.op).unwrap();
        text.push(['仍', '甲', '乙', '丙', '丁'][at]);
    }
    assert_eq!(doc.text, text);
    let ids: Frontier = doc.runs.iter().map(|r| r.op).collect();
    assert_eq!(ids.len(), doc.runs.len());
    ids
}

#[derive(Debug, PartialEq, Eq)]
struct Observation {
    base: Frontier,
    history: DocumentPage,
    before: DocumentPage,
    redo_page: DocumentPage,
    undone: DocumentPage,
    undo_heads: Frontier,
    undo: Control,
    redo: Control,
    wrong: [bool; 3],
}

#[derive(Debug, PartialEq, Eq)]
struct Control {
    receipt: Receipt,
    frame: Vec<u8>,
}

impl Control {
    fn id(&self) -> OpId {
        self.receipt.inline_ops[0].id
    }

    fn check_stored(&self, e: &Engine) {
        let r = &self.receipt;
        assert_eq!(
            e.request_status(r.key, r.digest).unwrap(),
            RequestStatus::Receipt(r.clone())
        );
        let stored = e
            .test_reader()
            .at_cut(|c| c.original(self.id(), <[u8]>::to_vec))
            .unwrap()
            .unwrap();
        assert_eq!(stored, self.frame);
    }
}

fn control(e: &mut Engine, n: u8, cmd: Command<'_>, expected: Op) -> Control {
    let receipt = submit(e, n, cmd);
    assert_eq!(receipt.op_count, 1);
    assert!(receipt.inline_ops[0].new);
    let (tag, detail) =
        codec::encode_detail(&Detail::VisibleChanged(vec![(expected.target, true)])).unwrap();
    assert_eq!(receipt.detail_tag, tag);
    assert_eq!(receipt.inline_detail.as_ref(), Some(&detail));
    let control = Control {
        receipt,
        frame: original(&expected),
    };
    assert_eq!(control.id(), op_id(&encode(&expected)));
    control.check_stored(e);
    control
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RedoBase {
    OnlyUndo,
    Current,
}
use RedoBase::*;

fn run_case(
    e: &mut Engine,
    scene: &Scene,
    index: u8,
    full: bool,
    reverse: bool,
    redo_base: RedoBase,
) -> Observation {
    let case = Case::new(index);
    let b = case.branch;
    let d = scene.doc;
    let main = scene.main;
    let target = Target::Doc(d);
    let rd = e.test_reader();
    let groups = [(target, b), (target, MAIN), (target, b)];
    let mut live = rd.delivery_tip_heads(&groups).unwrap();
    assert_eq!(live.heads(), vec![Frontier::from(main); 3]);
    let start = live.position();
    let frames = scene.proposals(&case);
    let q = frames.each_ref().map(|f| id(f));
    let order = if reverse { [1, 0] } else { [0, 1] };
    for end in 0..2 {
        receive(e, std::slice::from_ref(&frames[order[end]]), 1, false);
        let seen = &order[..=end];
        let remaining = (0..2)
            .filter(|&j| seen.iter().all(|&i| case.edge[i][j] != Parent))
            .map(|j| main[j]);
        let own: Frontier = seen.iter().map(|&i| q[i]).collect();
        let heads: Frontier = own.iter().copied().chain(remaining).collect();
        if end == 1 {
            // Both proposals are live. A first hit costs one probe, a second
            // hit or no hit costs two, regardless of the order of admission.
            let first = usize::from(q[1] < q[0]);
            let budget = (0..2)
                .map(|j| if case.edge[first][j] == Parent { 1 } else { 2 })
                .sum();
            assert_eq!(crate::command::heads(e, target, b, budget).unwrap(), heads);
        }
        check_heads(&rd, &mut live, scene, b, q[order[end]], own, heads);
    }

    // All expected sets come from the columns, regardless of admission order.
    let selected = |j| full || case.any(j, Evidence) || case.any(j, Parent);
    let matching = |predicate: &dyn Fn(usize) -> bool| -> Frontier {
        q.into_iter()
            .chain((0..2).filter(|&j| predicate(j)).map(|j| main[j]))
            .collect()
    };
    let input = matching(&|j| full && !case.any(j, Parent) && !case.any(j, Evidence));
    let parents = matching(&|j| selected(j) && !case.any(j, Parent));
    let projected = e.project_base(&input, b, target).unwrap();
    assert_eq!(projected.base, input);
    assert_eq!(projected.parents, parents);
    let old: Frontier = matching(&selected)
        .iter()
        .copied()
        .chain([scene.p])
        .collect();
    let history = read(e, d, b, At::Frontier(input.clone()));
    assert_eq!(sources(&history, scene, q), old);
    let before = read(e, d, b, At::Tip);
    assert_eq!(
        sources(&before, scene, q),
        [scene.p, main[0], main[1], q[0], q[1]].into()
    );

    let expected = Op {
        branch: b,
        intent: IntentId::from_u64(110),
        parents,
        auth_deps: Frontier::root(),
        payload: Payload::Undo {
            target: IntentKey {
                author: scene.seed.author,
                intent: IntentId::from_u64(102),
            },
        },
        ..scene.seed.clone()
    };
    let on_branch = |n, version| CommandBase {
        branch: b,
        ..base(n, version)
    };
    let cmd = undo(on_branch(110, input.clone()), 102);
    let undo = control(e, 10 + index, cmd, expected);
    let u = undo.id();
    let with_remaining = |id| -> Frontier {
        [id].into_iter()
            .chain((0..2).filter(|&j| !selected(j)).map(|j| main[j]))
            .collect()
    };
    let undo_heads = with_remaining(u);
    check_heads(&rd, &mut live, scene, b, u, [u].into(), undo_heads.clone());
    let undone = read(e, d, b, At::Tip);
    let visible = sources(&undone, scene, q);
    assert_eq!(visible, matching(&|j| !selected(j)));
    assert_eq!(read(e, d, b, At::Frontier(input.clone())), history);

    // The target is always u. Only the base supplied to the command varies.
    let redo_input = match redo_base {
        OnlyUndo => Frontier::from([u]),
        Current => undo_heads.clone(),
    };
    let expected = Op {
        branch: b,
        intent: IntentId::from_u64(111),
        parents: redo_input.clone(),
        auth_deps: Frontier::root(),
        payload: Payload::Revert { targets: vec![u] },
        ..scene.seed.clone()
    };
    let cmd = redo(on_branch(111, redo_input), &[u]);
    let redo = control(e, 110 + index, cmd, expected);
    let r = redo.id();
    let (tip_heads, selected_page) = match redo_base {
        OnlyUndo => (with_remaining(r), &history),
        Current => (Frontier::from([r]), &before),
    };
    check_heads(&rd, &mut live, scene, b, r, [r].into(), tip_heads);
    assert_eq!(read(e, d, b, At::Tip), before);
    let redo_page = read(e, d, b, At::Frontier([r].into()));
    assert_eq!(&redo_page, selected_page);
    assert_eq!(read(e, d, b, At::Frontier(undo_heads.clone())), undone);
    assert_eq!(
        rd.delivery_heads(start, &groups).unwrap().unwrap().heads(),
        vec![Frontier::from(main); 3]
    );
    let wrong = [
        projected.parents != input,
        projected.parents != matching(&selected),
        visible != Frontier::from(q),
    ];
    Observation {
        base: input,
        history,
        before,
        redo_page,
        undone,
        undo_heads,
        undo,
        redo,
        wrong,
    }
}

fn run(full: bool, reverse: bool, redo_base: RedoBase) -> Vec<Observation> {
    let name = format!("edges-{full}-{reverse}-{redo_base:?}");
    let mut e = open(&name, true);
    let scene = Scene::new(&mut e);
    let mut disagreements = [0; 3];
    let mut observations = Vec::new();
    for index in 0..81 {
        let observed = run_case(&mut e, &scene, index, full, reverse, redo_base);
        for (n, differs) in disagreements.iter_mut().zip(observed.wrong) {
            *n += usize::from(differs);
        }
        observations.push(observed);
    }
    assert_eq!(disagreements, [45, 65, if full { 0 } else { 17 }]);
    println!("redo={redo_base:?} full={full} reverse={reverse} wrong shortcuts={disagreements:?}");
    let mut e = reopen(e, &name);
    for (index, saved) in observations.iter().enumerate() {
        let b = Case::new(index as u8).branch;
        saved.undo.check_stored(&e);
        saved.redo.check_stored(&e);
        let mut page = |at| read(&mut e, scene.doc, b, at);
        assert_eq!(page(At::Tip), saved.before);
        assert_eq!(page(At::Frontier(saved.base.clone())), saved.history);
        assert_eq!(page(At::Frontier(saved.undo_heads.clone())), saved.undone);
        assert_eq!(
            page(At::Frontier([saved.redo.id()].into())),
            saved.redo_page
        );
    }
    e.close().unwrap();
    observations
}

#[test]
fn every_two_by_two_edge_assignment() {
    let mut different = [0, 0];
    let mut distinct = 0;
    let mut first: Option<[[Vec<Observation>; 2]; 2]> = None;
    for reverse in [false, true] {
        let results =
            [false, true].map(|full| [OnlyUndo, Current].map(|base| run(full, reverse, base)));
        let [narrow, full] = &results;
        for i in 0..81 {
            for (a, b) in narrow.iter().zip(full) {
                let (a, b) = (&a[i], &b[i]);
                assert_eq!(a.before, b.before, "case {i}");
                let differs = a.wrong[2];
                assert_eq!(a.base != b.base, differs);
                assert_eq!(a.history != b.history, differs);
                assert_eq!(a.undone != b.undone, differs);
                assert_eq!(a.undo.frame != b.undo.frame, differs);
                assert_eq!(a.redo.frame != b.redo.frame, differs);
            }
            if !reverse {
                distinct += 1 + usize::from(narrow[0][i].base != full[0][i].base);
            }
            for scope in &results {
                let (a, b) = (&scope[0][i], &scope[1][i]);
                assert_eq!(a.base, b.base);
                assert_eq!(a.before, b.before);
                assert_eq!(a.history, b.history);
                assert_eq!(a.undo, b.undo);
                assert_eq!(a.undo_heads, b.undo_heads);
                assert_eq!(a.undone, b.undone);
                assert_eq!(a.redo.frame != b.redo.frame, a.base != full[0][i].base);
                different[0] += usize::from(a.redo_page != a.before);
                different[1] += usize::from(b.redo_page != b.before);
            }
        }
        if let Some(prev) = &first {
            let old = prev.iter().flatten().flatten();
            let new = results.iter().flatten().flatten();
            for (i, (a, b)) in old.zip(new).enumerate() {
                assert_eq!(a, b, "case {i} changed on reverse delivery");
            }
        } else {
            first = Some(results);
        }
    }
    assert_eq!(distinct, 98);
    assert_eq!(different, [34, 0]);
    println!("98 matrix/base pairs, 324 per Redo base, differing pages {different:?}");
}
