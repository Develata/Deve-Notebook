use super::*;
use crate::{
    Engine,
    folder::{
        files::faults::Faults,
        tests::{admit, fixture},
    },
    support::World,
};
use deve_model::{IntentId, NodeRef, Payload, TreeMove};
use std::fs;

const NOW: u64 = 2_000_000;
fn disk() -> Faults {
    let mut fs = Faults::new();
    fs.cannot_ask = true;
    fs
}

fn scan(
    active: &mut Bound<'_, Faults>,
    writer: &mut Engine,
    time: u64,
    limit: usize,
) -> Result<Report> {
    let store = active.fs.location()?;
    active.scan_names(
        writer,
        &store,
        Options {
            now: Some(time),
            full: true,
            again: &BTreeSet::new(),
            limit,
        },
    )
}
fn names(active: &mut Bound<'_, Faults>, e: &mut Engine, time: u64) -> Report {
    let report = scan(active, e, time, names::NAMES_PER_SCAN).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert!(report.blocked.is_empty(), "{:?}", report.blocked);
    assert!(!report.deferred);
    report
}
fn tree(e: &Engine) -> Tree {
    Tree::load(e.reader()).unwrap()
}
fn catalog(active: &Bound<'_, Faults>, e: &Engine) -> Catalog {
    Catalog::load(e.reader(), active.id).unwrap()
}
fn record(active: &Bound<'_, Faults>, e: &Engine, node: NodeId) -> Record {
    Snapshot::read(e, active.id, node).unwrap().record.unwrap()
}
fn id(e: &Engine, name: &str) -> NodeId {
    let tree = tree(e);
    let ids: Vec<_> = tree
        .live
        .iter()
        .filter(|id| tree.nodes[id].at.name == name)
        .copied()
        .collect();
    assert_eq!(ids.len(), 1, "{name}");
    ids[0]
}
pub(in crate::folder) fn shift(
    e: &mut Engine,
    w: &World,
    node: NodeId,
    parent: NodeId,
    name: &str,
    n: u64,
) {
    let mut op = w.get("c0").op.clone();
    op.intent = IntentId::from_u64(n);
    op.parents = tree(e).heads;
    op.auth_deps = Frontier::root();
    op.payload = Payload::Move(TreeMove {
        child: NodeRef::Existing(node),
        new_parent: parent,
        name: name.into(),
    });
    admit(e, &op, "D1");
}
fn put(fs: &Faults, name: &str, body: &str) {
    let path = fs.location().unwrap().join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}
fn take(active: &mut Bound<'_, Faults>, e: &mut Engine, node: NodeId) {
    let fs = active.fs;
    let path = catalog(active, e).paths()[&node].clone();
    let seen = fs.stat(&path).unwrap();
    active
        .take_save(
            e,
            &fs.location().unwrap(),
            &intake::Saved {
                looked: None,
                node,
                old: None,
                path,
                seen,
                quiet: Duration::from_secs(3),
            },
            intake::Limits::default(),
        )
        .unwrap();
}
fn read(e: &Engine, node: NodeId) -> String {
    let heads = e
        .reader()
        .at_cut(|c| c.heads(Target::Doc(node), BranchId::MAIN))
        .unwrap();
    intake::text(e.reader(), node, &heads, BranchId::MAIN).unwrap()
}
fn answer(active: &mut Bound<'_, Faults>, e: &mut Engine, a: Answer) {
    let mut row = active.row.clone();
    row.answer = a;
    row.halt = None;
    active.set(e, row).unwrap();
}

#[test]
fn directory_then_documents_are_one_intent_and_a_directory_move_is_one_op() {
    let (_dir, mut e, _) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "a/b/one.md", "111");
    put(&fs, "a/b/two.md", "222");
    put(&fs, "pictures/image.jpg", "img");
    put(&fs, ".other/x.md", "private");
    put(&fs, "a/b/photo.png", "not markdown");
    names(&mut active, &mut e, NOW);
    let one = id(&e, "one.md");
    let two = id(&e, "two.md");
    let a = id(&e, "a");
    let b = id(&e, "b");
    assert_eq!(tree(&e).live.len(), 4);
    let mut intent = None;
    for node in [a, b, one, two] {
        let op = e
            .reader()
            .at_cut(|c| c.op(deve_model::OpId(node.0)))
            .unwrap()
            .unwrap();
        assert_eq!(*intent.get_or_insert(op.intent), op.intent);
        assert_eq!(op.author, crate::support::actor("E"));
    }
    assert_eq!(read(&e, one), "");
    take(&mut active, &mut e, one);
    take(&mut active, &mut e, two);
    let count = e.store.table_rows("ops").unwrap().len();
    fs::rename(root.join("a"), root.join("z")).unwrap();
    names(&mut active, &mut e, NOW + 1);
    assert_eq!(e.store.table_rows("ops").unwrap().len(), count + 1);
    assert_eq!(id(&e, "z"), a);
    assert_eq!(id(&e, "two.md"), two);
    assert_eq!(record(&active, &e, one).at.parent, b);
    fs::rename(root.join("z/b/one.md"), root.join("temp")).unwrap();
    fs::rename(root.join("z/b/two.md"), root.join("z/b/one.md")).unwrap();
    fs::rename(root.join("temp"), root.join("z/b/two.md")).unwrap();
    put(&fs, "z/b/two.md", "333");
    names(&mut active, &mut e, NOW + 2);
    assert_eq!(id(&e, "one.md"), two);
    assert_eq!(id(&e, "two.md"), one);
    assert!(record(&active, &e, one).doc.unwrap().read.is_none());
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    names(&mut active, &mut e, NOW + 3);
    take(&mut active, &mut e, one);
    assert_eq!(read(&e, one), "333");
    assert_eq!(read(&e, two), "222");
    assert_eq!(
        fs::read(root.join("z/b/photo.png")).unwrap(),
        b"not markdown"
    );
}

#[test]
fn first_miss_replacement_and_return_from_trash() {
    let (_dir, mut e, _) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "a.md", "a");
    names(&mut active, &mut e, NOW);
    let one = id(&e, "a.md");
    take(&mut active, &mut e, one);
    fs::rename(root.join("a.md"), root.join("tmp.txt")).unwrap();
    put(&fs, "a.md", "b");
    names(&mut active, &mut e, NOW + 3_600_000);
    assert_eq!(id(&e, "a.md"), one);
    take(&mut active, &mut e, one);
    fs::rename(root.join("a.md"), root.join("a.txt")).unwrap();
    let first = NOW + 4_000_000;
    for time in [first, first + 9_999] {
        assert!(names(&mut active, &mut e, time).missing.contains(&one));
        assert_eq!(id(&e, "a.md"), one);
    }
    names(&mut active, &mut e, first + 10_000);
    assert!(!tree(&e).live.contains(&one));
    assert!(record(&active, &e, one).gone);
    put(&fs, "a.md", "new");
    names(&mut active, &mut e, first + 11_000);
    let other = id(&e, "a.md");
    assert_ne!(one, other);
    fs::rename(root.join("a.txt"), root.join("b.md")).unwrap();
    names(&mut active, &mut e, first + 12_000);
    assert_eq!(id(&e, "a.md"), other);
    assert_eq!(id(&e, "b.md"), one);
    assert_eq!(read(&e, one), "b");
    assert_eq!(fs::read(root.join("tmp.txt")).unwrap(), b"a");
}

mod more;
mod parked;
mod random;
mod timing;

mod renames;

mod takeover;
