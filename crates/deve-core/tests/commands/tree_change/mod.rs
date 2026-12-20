//! S2 §2.5. D1 supplies independent tree history. K sends commands against
//! explicit older cuts. All refusal details use independent snapshot reads.
use super::*;
use codec::{Position, TreePositions};
use deve_core::{Node, SnapshotPage};
use std::num::NonZeroUsize;

mod priority;
mod states;

const ROOT: NodeId = NodeId::ROOT;
const TRASH: NodeId = NodeId::TRASH;

fn at(head: OpId) -> CommandBase {
    CommandBase {
        base: [head].into(),
        ..base(990)
    }
}
fn rename(head: OpId, node: NodeId, name: &str) -> Command<'_> {
    Command::TreeRename {
        node,
        base: at(head),
        name,
    }
}
fn mv(head: OpId, node: NodeId, dst: NodeId) -> Command<'static> {
    Command::TreeMove {
        node,
        base: at(head),
        dst,
    }
}
fn delete(head: OpId, node: NodeId) -> Command<'static> {
    Command::TreeDelete {
        node,
        base: at(head),
    }
}
fn restore(head: OpId, node: NodeId, dst: NodeId) -> Command<'static> {
    Command::TreeRestore {
        node,
        base: at(head),
        dst,
    }
}
fn create_under(head: OpId, parent: NodeId) -> Command<'static> {
    Command::DirCreate {
        parent,
        base: at(head),
        name: "x",
    }
}
fn on_branch(mut cmd: Command<'_>, on: BranchId) -> Command<'_> {
    match &mut cmd {
        Command::TreeRename { base, .. }
        | Command::TreeMove { base, .. }
        | Command::TreeDelete { base, .. }
        | Command::TreeRestore { base, .. } => base.branch = on,
        _ => unreachable!(),
    }
    cmd
}
fn base_of(cmd: &Command<'_>) -> CommandBase {
    match cmd {
        Command::DocCreate { base, .. }
        | Command::DirCreate { base, .. }
        | Command::TreeRename { base, .. }
        | Command::TreeMove { base, .. }
        | Command::TreeDelete { base, .. }
        | Command::TreeRestore { base, .. } => base.clone(),
        _ => unreachable!(),
    }
}

fn snapshot(e: &mut Engine, at: At) -> (Frontier, Vec<Node>) {
    snapshot_on(e, MAIN, at)
}
fn snapshot_on(e: &mut Engine, on: BranchId, at: At) -> (Frontier, Vec<Node>) {
    let page = e
        .view_get(on, &at, Scope::Tree, None, NonZeroUsize::MAX)
        .unwrap();
    assert!(page.next.is_none());
    let SnapshotPage::Tree(nodes) = page.items else {
        unreachable!()
    };
    (page.version, nodes)
}
fn position(rows: &[Node], node: NodeId) -> Option<Position> {
    rows.iter().find(|n| n.id == node).map(|n| Position {
        parent: n.parent,
        name: n.name.clone(),
    })
}

struct Case {
    e: Engine,
    db: Db,
    s: Session,
    head: OpId,
    seq: u8,
    /// The branch of the peer's ops.
    on: BranchId,
}

impl Case {
    fn open(db: Db) -> Self {
        let e = db.engine();
        let s = e.open_session(key("K")).unwrap();
        Self {
            db,
            e,
            s,
            head: world().id("m1"),
            seq: 0,
            on: MAIN,
        }
    }

    fn peer(&mut self, payload: Payload) -> OpId {
        self.seq += 1;
        let mut op = world().get("c0").op.clone();
        op.intent = base(3000 + u64::from(self.seq)).intent;
        op.branch = self.on;
        op.author = actor("P");
        op.parents = [self.head].into();
        op.auth_deps = Frontier::root();
        op.payload = payload;
        self.head = admit(&mut self.e, &signed(&op, "D1"));
        self.head
    }

    fn place(&mut self, child: NodeRef, parent: NodeId, name: &str) -> NodeId {
        NodeId(
            self.peer(Payload::Move(TreeMove {
                child,
                new_parent: parent,
                name: name.into(),
            }))
            .0,
        )
    }
    fn dir(&mut self, parent: NodeId, name: &str) -> NodeId {
        self.place(NodeRef::New(NodeKind::Dir), parent, name)
    }
    fn doc(&mut self, parent: NodeId, name: &str) -> NodeId {
        self.place(NodeRef::New(NodeKind::Doc), parent, name)
    }
    fn change(&mut self, node: NodeId, parent: NodeId, name: &str) {
        self.place(NodeRef::Existing(node), parent, name);
    }
    fn undo(&mut self, node: NodeId) -> OpId {
        let target = op(&self.e, OpId(node.0));
        self.peer(Payload::Undo {
            target: IntentKey {
                author: target.author,
                intent: target.intent,
            },
        })
    }

    fn send(&mut self, r: &RequestV1<'_>) -> Receipt {
        self.seq += 1;
        let count = signatures();
        let answer = receipt(run_in(&mut self.e, &self.s, [self.seq; 16], r));
        assert_eq!(answer.digest, r.digest());
        assert_eq!(signatures() - count, answer.op_count as usize);
        persisted(&self.e, &answer);
        answer
    }

    #[track_caller]
    fn reject(&mut self, cmd: Command<'_>, code: Code, nodes: &[NodeId]) {
        let on = base_of(&cmd).branch;
        let tip = snapshot_on(&mut self.e, on, At::Tip);
        let detail = if nodes.is_empty() {
            Detail::None
        } else {
            let (_, old) = snapshot_on(&mut self.e, on, At::Frontier(base_of(&cmd).base));
            let mut rows: Vec<_> = nodes
                .iter()
                .map(|&node| TreePositions {
                    node,
                    base: position(&old, node),
                    current: position(&tip.1, node),
                })
                .collect();
            rows.sort_by_key(|row| row.node);
            Detail::TreePositions(rows)
        };
        let r = self.send(&request(cmd));
        rejected(&r, code, detail);
        assert_eq!(snapshot_on(&mut self.e, on, At::Tip), tip);
    }

    fn achieved(&mut self, cmd: Command<'_>) {
        let CommandBase {
            base: b,
            branch: on,
            ..
        } = base_of(&cmd);
        let tip = snapshot_on(&mut self.e, on, At::Tip);
        let r = request(cmd);
        let got = self.send(&r);
        assert_eq!(got.state, ReceiptState::Committed);
        assert_eq!(got.op_count, 0);
        check_detail(&got, Detail::AlreadyAchieved);
        assert_eq!(next(&self.e, &r, &got), b);
        assert_eq!(snapshot_on(&mut self.e, on, At::Tip), tip);
    }

    fn apply(self, cmd: Command<'_>, node: NodeId, parent: NodeId, name: &str) -> Self {
        let want = expected([self.head].into(), base_of(&cmd).intent, node, parent, name);
        apply_and_reopen(self, &request(cmd), want)
    }
}

fn expected(parents: Frontier, intent: IntentId, node: NodeId, parent: NodeId, name: &str) -> Op {
    let grant = id(&fixture("gH"));
    Op {
        rules: 1,
        repo: repo("R1"),
        target: Target::Tree,
        branch: MAIN,
        signer: key("K"),
        author: actor("P"),
        grant: Some(grant),
        intent,
        parents,
        auth_deps: [grant].into(),
        payload: Payload::Move(TreeMove {
            child: NodeRef::Existing(node),
            new_parent: parent,
            name: name.into(),
        }),
    }
}

fn apply_and_reopen(mut c: Case, r: &RequestV1<'_>, want: Op) -> Case {
    let result = c.send(r);
    let id = op_id(&encode(&want));
    assert_eq!(result.state, ReceiptState::Committed);
    check_detail(&result, Detail::None);
    assert_eq!(result.inline_ops, [codec::ReceiptOp { id, new: true }]);
    assert_eq!(next(&c.e, r, &result), [id].into());
    c.e = c.db.reopen(c.e);
    c.s = c.e.open_session(key("K")).unwrap();
    c.head = id;
    let e = &mut c.e;
    persisted(e, &result);
    assert_eq!(op(e, id), want);
    let Payload::Move(TreeMove {
        child: NodeRef::Existing(node),
        new_parent,
        name,
    }) = want.payload
    else {
        unreachable!()
    };
    let (version, rows) = snapshot(e, At::Tip);
    assert_eq!(version, [id].into());
    assert_eq!(
        position(&rows, node),
        Some(Position {
            parent: new_parent,
            name
        })
    );
    c
}

fn setup() -> (Case, NodeId, NodeId, NodeId, OpId) {
    let mut c = Case::open(Db::host());
    let a = c.dir(ROOT, "A");
    let d = c.dir(ROOT, "D");
    let n = c.doc(a, "x");
    let b = c.head;
    (c, a, d, n, b)
}

fn resolve(e: &mut Engine, root: NodeId, path: &[&str]) -> NodeId {
    e.tree_resolve(MAIN, &At::Tip, root, path).unwrap().1
}

#[test]
fn t3_to_t7() {
    for name in ["T3", "T4", "T5", "T6", "T7"] {
        let mut c = Case::open(Db::host());
        let raw = vector_request(name);
        let r = RequestV1::decode_command(&raw).unwrap();
        let m = NodeId(c.head.0);
        let doc = NodeId(world().id("c0").0);
        match name {
            "T4" => c.reject(method(&r).clone(), Code::NotADirectoryTargetDst, &[doc]),
            "T7" => c.reject(method(&r).clone(), Code::NotTrashedInBase, &[m]),
            _ => {
                let (n, p, label, i) = if name == "T3" {
                    (doc, ROOT, "renamed.md", 2003)
                } else {
                    (m, TRASH, "a.md", 2005)
                };
                let want = expected([c.head].into(), base(i).intent, n, p, label);
                apply_and_reopen(c, &r, want);
            }
        }
    }
}

#[test]
fn rename_keeps_doc_id_and_current_parent() {
    let (mut c, _, d, n, b) = setup();
    assert_eq!(resolve(&mut c.e, ROOT, &["A", "x"]), n);
    c.change(n, d, "x");
    let mut reopened = c.apply(rename(b, n, "y"), n, d, "y");
    let e = &mut reopened.e;
    assert_eq!(
        e.tree_resolve(MAIN, &At::Tip, ROOT, &["D", "y"]).unwrap().2,
        NodeKind::Doc
    );
    assert_eq!(resolve(e, ROOT, &["D", "y"]), n);
}

#[test]
fn move_keeps_current_name() {
    let (mut c, a, d, n, b) = setup();
    c.change(n, a, "z");
    let mut reopened = c.apply(mv(b, n, d), n, d, "z");
    let e = &mut reopened.e;
    assert_eq!(resolve(e, ROOT, &["D", "z"]), n);
}

#[test]
fn move_follows_moved_destination() {
    let (mut c, a, d, n, b) = setup();
    c.change(d, a, "D");
    let mut reopened = c.apply(mv(b, n, d), n, d, "x");
    let e = &mut reopened.e;
    assert_eq!(resolve(e, ROOT, &["A", "D", "x"]), n);
}

#[test]
fn delete_live_node() {
    let (c, _, _, n, b) = setup();
    let mut reopened = c.apply(delete(b, n), n, TRASH, "x");
    let e = &mut reopened.e;
    assert_eq!(resolve(e, TRASH, &["x"]), n);
}

#[test]
fn restore_keeps_current_name() {
    let (mut c, _, d, n, _) = setup();
    c.change(n, TRASH, "x");
    let b = c.head;
    c.change(n, TRASH, "z");
    let mut reopened = c.apply(restore(b, n, d), n, d, "z");
    let e = &mut reopened.e;
    assert_eq!(resolve(e, ROOT, &["D", "z"]), n);
}

#[test]
fn stale_delete_spares_replacement() {
    let mut c = Case::open(Db::host());
    let old = c.dir(ROOT, "old");
    let (b, node, _) = c.e.tree_resolve(MAIN, &At::Tip, ROOT, &["old"]).unwrap();
    assert_eq!(node, old);
    c.change(old, TRASH, "old");
    let new = c.dir(ROOT, "old");
    let child = c.doc(new, "child");
    c.achieved(Command::TreeDelete {
        node,
        base: CommandBase {
            base: b,
            ..base(45)
        },
    });
    let e = &mut c.db.reopen(c.e);
    assert_eq!(resolve(e, ROOT, &["old"]), new);
    assert_eq!(resolve(e, ROOT, &["old", "child"]), child);
    assert_eq!(resolve(e, TRASH, &["old"]), old);
}

#[test]
fn next_base_and_resend_after_revocation() {
    let (mut c, a, _, n, b) = setup();
    let t = world().id("t0");
    let r = request(Command::TreeRename {
        node: n,
        base: CommandBase {
            base: [b, t].into(),
            ..base(12)
        },
        name: "y",
    });
    let got = c.send(&r);
    let id = got.inline_ops[0].id;
    let want = expected([b].into(), base(12).intent, n, a, "y");
    assert_eq!(op(&c.e, id), want);
    assert_eq!(next(&c.e, &r, &got), [id, t].into());
    committed(&mut c.e, 100, &create("later"));
    admit(&mut c.e, &signed(&revoke(want.grant.unwrap()), "R"));
    let mut e = c.db.reopen(c.e);
    let count = signatures();
    let resent = receipt(run(&mut e, got.key, &r));
    assert_eq!(resent, got);
    assert_eq!(signatures(), count);
    assert_eq!(next(&e, &r, &resent), [id, t].into());
}

#[test]
fn exact_current_tree_heads() {
    let (mut c, a, _, n, b) = setup();
    let mut sibling = world().get("m1").op.clone();
    sibling.intent = base(991).intent;
    sibling.auth_deps = [b].into();
    let concurrent = admit(&mut c.e, &signed(&sibling, "D1"));
    let want = expected([b, concurrent].into(), base(990).intent, n, a, "y");
    apply_and_reopen(c, &request(rename(b, n, "y")), want);
}
