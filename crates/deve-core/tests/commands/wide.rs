//! What a base with many heads costs the writer before the trial, in ancestry
//! probes and index entries.
use super::*;
use deve_core::SnapshotPage;
use std::num::NonZeroUsize;

const N: usize = 60;

fn peer(e: &mut Engine, n: usize, target: Target, below: [Frontier; 2], payload: Payload) -> OpId {
    let mut op = world().get("m1").op.clone();
    op.intent = IntentId::from_u64(70_000 + n as u64);
    op.target = target;
    [op.parents, op.auth_deps] = below;
    op.payload = payload;
    admit(e, &signed(&op, "D1"))
}

fn creation(kind: NodeKind, name: String) -> Payload {
    Payload::Move(TreeMove {
        child: NodeRef::New(kind),
        new_parent: NodeId::ROOT,
        name,
    })
}

/// How the documents' creations lie in the tree's history.
#[derive(Clone, Copy, PartialEq)]
enum Made {
    /// Each below the last.
    Chained,
    /// Side by side.
    Concurrent,
    /// Side by side, below one directory that every document's text names. So
    /// each text's ancestors lie on more than `N` chains.
    Joined,
}

/// `N` documents with one text op in each: the creations and the text ops.
fn documents(e: &mut Engine, how: Made) -> (Vec<OpId>, Vec<OpId>) {
    let mut head = world().id("m1");
    let mut made = Vec::new();
    for i in 0..N {
        let new = creation(NodeKind::Doc, format!("d{i}"));
        made.push(peer(
            e,
            2 * i,
            Target::Tree,
            [[head].into(), Frontier::root()],
            new,
        ));
        if how == Made::Chained {
            head = made[i];
        }
    }
    let join = (how == Made::Joined).then(|| {
        let below = [made.iter().copied().collect(), Frontier::root()];
        peer(
            e,
            2 * N,
            Target::Tree,
            below,
            creation(NodeKind::Dir, "all".into()),
        )
    });
    let mut text = |(i, doc): (usize, &OpId)| {
        let text = Payload::Insert {
            pos: 0,
            text: "x".into(),
        };
        let below = [Frontier::root(), [join.unwrap_or(*doc)].into()];
        peer(e, 2 * i + 1, Target::Doc(NodeId(doc.0)), below, text)
    };
    let texts = made.iter().enumerate().map(&mut text).collect();
    (made, texts)
}

/// Every document's heads on `MAIN`, those of the store's own included.
fn whole(e: &mut Engine, n: u64) -> CommandBase {
    let page = e.view_get(MAIN, &At::Tip, Scope::Tree, None, NonZeroUsize::MAX);
    let SnapshotPage::Tree(nodes) = page.unwrap().items else {
        panic!("a tree page")
    };
    let docs = nodes.iter().filter(|n| n.kind == NodeKind::Doc);
    let docs: Vec<_> = docs.map(|n| Target::Doc(n.id)).collect();
    assert!(docs.len() > N);
    let heads = e.test_reader().at_cut(|cut| {
        let heads = docs.iter().map(|&doc| cut.heads(doc, MAIN));
        heads.collect::<Result<Vec<_>, _>>()
    });
    CommandBase {
        base: heads
            .unwrap()
            .iter()
            .flat_map(Frontier::iter)
            .copied()
            .collect(),
        ..base(n)
    }
}

/// The receipt, the ancestry probes and the index entries its maxima visited.
fn cost(e: &mut Engine, n: u8, cmd: Command<'_>) -> (Receipt, [usize; 2]) {
    let before = e.test_command_reads();
    let got = receipt(run(e, req("K", n), &request(cmd)));
    let after = e.test_command_reads();
    let probes = after.membership - before.membership;
    let entries = after.maxima_entries - before.maxima_entries;
    (got, [probes as usize, entries as usize])
}

/// An anchor and two renames of one document at the base that names every
/// document's heads: the first rename finds the base's tree current, the second
/// finds it changed by the first.
fn at_the_whole_repository(how: Made) -> [[usize; 2]; 3] {
    let db = Db::host();
    let mut e = db.engine();
    let (made, _) = documents(&mut e, how);
    let node = NodeId(made[0].0);
    let base = whole(&mut e, 5);
    let name = Command::AnchorCreate {
        base: base.clone(),
        name: "v1",
        message: "",
    };
    let (got, anchor) = cost(&mut e, 1, name);
    assert_eq!(got.state, ReceiptState::Committed);
    let rename = |n, name| Command::TreeRename {
        node,
        base: CommandBase {
            intent: IntentId::from_u64(n),
            ..base.clone()
        },
        name,
    };
    let (got, current) = cost(&mut e, 2, rename(6, "current"));
    assert_eq!(got.state, ReceiptState::Committed);
    let (got, stale) = cost(&mut e, 3, rename(7, "stale"));
    let changed = Code::NodeChangedName.name();
    assert!(matches!(got.state, ReceiptState::Rejected { ref code, .. } if code == changed));
    [anchor, current, stale]
}

/// Where each head's ancestors lie on a few chains, the cost follows the
/// documents. Comparing the heads by height alone takes a probe per pair.
#[test]
fn whole_repository_base_is_linear() {
    let costs = at_the_whole_repository(Made::Chained);
    for [probes, entries] in costs {
        assert!(probes < 10 * N && entries < 10 * N, "{costs:?}");
    }
    let [anchor, current, stale] = costs;
    assert!(anchor[1] > 0 && stale[1] > 0, "a scan: {costs:?}");
    assert_eq!(current[1], 0, "no maxima asked for");
}

/// Where each head's ancestors lie on as many chains as there are documents, the
/// heads' heights are equal and tell them apart. Their index entries number
/// `N * N` and are not visited.
#[test]
fn whole_repository_base_below_a_wide_history() {
    let costs = at_the_whole_repository(Made::Joined);
    for [probes, entries] in costs {
        assert!(probes < 10 * N && entries == 0, "{costs:?}");
    }
}

/// Whether the base's tree is the current one is asked once, however many
/// times the base's positions are needed.
#[test]
fn concurrent_tree_heads_are_compared_once() {
    let db = Db::host();
    let mut e = db.engine();
    let (made, texts) = documents(&mut e, Made::Concurrent);
    let cmd = Command::TreeRestore {
        node: NodeId(made[0].0),
        base: CommandBase {
            base: texts.into_iter().collect(),
            ..base(5)
        },
        dst: NodeId::ROOT,
    };
    let (got, [probes, _]) = cost(&mut e, 1, cmd);
    assert!(
        matches!(got.state, ReceiptState::Rejected { ref code, .. } if code == Code::NotTrashedInBase.name())
    );
    // At most each of the N tree heads against each of the N text heads.
    assert!(probes <= N * N * 3 / 4, "{probes}");
}
