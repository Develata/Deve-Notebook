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

/// `N` documents created side by side, with one text op in each: the creations
/// and the text ops.
fn documents(e: &mut Engine) -> (Vec<OpId>, Vec<OpId>) {
    let head = world().id("m1");
    let (mut made, mut texts) = (Vec::new(), Vec::new());
    for i in 0..N {
        let new = Payload::Move(TreeMove {
            child: NodeRef::New(NodeKind::Doc),
            new_parent: NodeId::ROOT,
            name: format!("d{i}"),
        });
        let made_at = [[head].into(), Frontier::root()];
        let doc = peer(e, 2 * i, Target::Tree, made_at, new);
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

/// Whether the base's tree is the current one is asked once, however many
/// times the base's positions are needed: here by the judgment and by the
/// refusal's detail.
#[test]
fn concurrent_tree_heads_are_compared_once() {
    let db = Db::host();
    let mut e = db.engine();
    let (made, texts) = documents(&mut e);
    let cmd = Command::TreeRestore {
        node: NodeId(made[0].0),
        base: CommandBase {
            base: texts.into_iter().collect(),
            ..base(5)
        },
        dst: NodeId::ROOT,
    };
    let before = e.test_command_reads().membership;
    let got = receipt(run(&mut e, req("K", 1), &request(cmd)));
    let probes = (e.test_command_reads().membership - before) as usize;
    let want = Code::NotTrashedInBase.name();
    assert!(matches!(got.state, ReceiptState::Rejected { ref code, .. } if code == want));
    // Only its own text covers a creation. So one comparison of the N tree heads
    // with the N text heads takes 1 + 2 + .. + N probes, in whatever order.
    let once = N * (N + 1) / 2;
    assert!((once..once + 2 * N).contains(&probes), "{probes}");
}
