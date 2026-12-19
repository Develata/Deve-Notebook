//! What a base with many heads costs the writer, in ancestry probes.
use super::*;

const N: usize = 60;

fn peer(e: &mut Engine, n: usize, target: Target, below: [Frontier; 2], payload: Payload) -> OpId {
    let mut op = world().get("m1").op.clone();
    op.intent = IntentId::from_u64(70_000 + n as u64);
    op.target = target;
    [op.parents, op.auth_deps] = below;
    op.payload = payload;
    admit(e, &signed(&op, "D1"))
}

/// `N` documents, each created below the last tree head if `chained`, and one
/// text op in each. The creations and the text ops.
fn documents(e: &mut Engine, chained: bool) -> (Vec<OpId>, Vec<OpId>) {
    let mut head = world().id("m1");
    let (mut made, mut texts) = (Vec::new(), Vec::new());
    for i in 0..N {
        let new = Payload::Move(TreeMove {
            child: NodeRef::New(NodeKind::Doc),
            new_parent: NodeId::ROOT,
            name: format!("d{i}"),
        });
        let made_at = [[head].into(), Frontier::root()];
        let doc = peer(e, 2 * i, Target::Tree, made_at, new);
        if chained {
            head = doc;
        }
        let text = Payload::Insert {
            pos: 0,
            text: "x".into(),
        };
        let target = Target::Doc(NodeId(doc.0));
        let below = [Frontier::root(), [doc].into()];
        texts.push(peer(e, 2 * i + 1, target, below, text));
        made.push(doc);
    }
    (made, texts)
}

fn probes(e: &mut Engine, n: u8, cmd: Command<'_>) -> (Receipt, usize) {
    let before = e.test_command_reads().membership;
    let got = receipt(run(e, req("K", n), &request(cmd)));
    (got, (e.test_command_reads().membership - before) as usize)
}

/// An anchor of the whole repository names every document's head. Their maxima
/// are asked for, and cost no probe per pair, which would be `N * N / 2`. A stale
/// command also loads the base's tree, at a few probes per document.
#[test]
fn whole_repository_base_is_linear() {
    let db = Db::host();
    let mut e = db.engine();
    let (made, texts) = documents(&mut e, true);
    let whole = |n| CommandBase {
        base: texts.iter().copied().collect(),
        ..base(n)
    };
    let name = Command::AnchorCreate {
        base: whole(5),
        name: "v1",
        message: "",
    };
    let (got, count) = probes(&mut e, 1, name);
    assert_eq!(got.state, ReceiptState::Committed);
    assert!(count < 10 * N, "{count}");
    let node = NodeId(made[0].0);
    for (i, name) in ["current", "stale"].into_iter().enumerate() {
        let cmd = Command::TreeRename {
            node,
            base: whole(6 + i as u64),
            name,
        };
        let (_, count) = probes(&mut e, 2 + i as u8, cmd);
        assert!(count < 10 * N, "{name}: {count}");
    }
}

/// Whether the base's tree is the current one is asked once, however many
/// times the base's positions are needed.
#[test]
fn concurrent_tree_heads_are_compared_once() {
    let db = Db::host();
    let mut e = db.engine();
    let (made, texts) = documents(&mut e, false);
    let cmd = Command::TreeRestore {
        node: NodeId(made[0].0),
        base: CommandBase {
            base: texts.into_iter().collect(),
            ..base(5)
        },
        dst: NodeId::ROOT,
    };
    let (got, count) = probes(&mut e, 1, cmd);
    assert!(
        matches!(got.state, ReceiptState::Rejected { ref code, .. } if code == Code::NotTrashedInBase.name())
    );
    // At most each of the N tree heads against each of the N text heads.
    assert!(count <= N * N * 3 / 4, "{count}");
}
