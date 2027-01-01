use super::*;
use crate::{
    Engine,
    folder::{
        binding::Bound,
        files::faults::Faults,
        jobs,
        tests::{admit, fixture, notices, single_notice},
    },
    support::{World, actor},
};
use deve_ledger::store::folder::{Destination, Place};
use deve_model::{IntentId, NodeId, Payload, Target};

const PATH: &str = "notes.md";
const TIME: u64 = 2_000_000;

fn files() -> Faults {
    let mut fs = Faults::new();
    fs.cannot_ask = true;
    fs
}
impl Taken {
    // Check what was committed, including uniqueness. The worker
    // never needs a copy of the branch after admitting a candidate.
    pub(in crate::folder) fn only_candidate(self, e: &Engine) -> (BranchId, Candidate) {
        assert!(matches!(self, Self::Asked), "{self:?}");
        let mut found = None;
        e.reader()
            .folder(|view| {
                view.visit::<Candidate>(&[], |branch, row| {
                    assert_ne!(branch, BranchId::MAIN);
                    assert!(found.replace((branch, row)).is_none());
                    Ok(true)
                })
            })
            .unwrap();
        found.expect("the candidate was committed")
    }
}

fn doc(w: &World) -> DocId {
    NodeId(w.id("c0").0)
}
fn heads(e: &Engine, w: &World) -> Frontier {
    e.reader()
        .at_cut(|cut| cut.heads(Target::Doc(doc(w)), BranchId::MAIN))
        .unwrap()
}
fn main(e: &Engine, w: &World) -> String {
    text(e.reader(), doc(w), &heads(e, w), BranchId::MAIN).unwrap()
}
fn public(e: &Engine, w: &World, id: Token) -> Document {
    *Snapshot::read(e, id, doc(w))
        .unwrap()
        .record
        .unwrap()
        .doc
        .unwrap()
}
fn marks(e: &Engine, doc: DocId) -> Vec<Mark> {
    let mut result = vec![];
    e.reader()
        .folder(|view| {
            view.visit::<Mark>(&doc.0, |_, m| {
                result.push(m);
                Ok(true)
            })
        })
        .unwrap();
    result
}
fn write_file(fs: &Faults, w: &World, s: &str, quiet: u64) -> Saved {
    let root = fs.location().unwrap();
    std::fs::write(root.join(PATH), s.as_bytes()).unwrap();
    Saved {
        looked: Some(u64::MAX),
        node: doc(w),
        old: None,
        path: PATH.into(),
        seen: fs.stat(Path::new(PATH)).unwrap(),
        quiet: Duration::from_secs(quiet),
    }
}
fn append(e: &mut Engine, w: &World, number: u64, value: &str) {
    let mut op = w.get("t0").op.clone();
    op.intent = IntentId::from_u64(number);
    op.parents = heads(e, w);
    op.auth_deps = Frontier::root();
    op.payload = Payload::Insert {
        pos: main(e, w).chars().count() as u32,
        text: value.into(),
    };
    admit(e, &op, "D1");
}
fn publish_tip(active: &mut Bound<'_, Faults>, e: &mut Engine, w: &World, time: u64) {
    let value = main(e, w);
    let heads = heads(e, w);
    let root = active.fs.location().unwrap();
    let mut batch = active.batch(e, &root).unwrap();
    let at = Place {
        parent: NodeId::ROOT,
        name: PATH.into(),
    };
    batch
        .stage(
            e,
            publish::Target {
                node: doc(w),
                path: PATH.into(),
                to: Destination {
                    at: at.clone(),
                    chosen_for: at,
                },
                missing: false,
            },
            heads,
            &value,
            Some(time),
        )
        .unwrap();
    assert!(batch.publish(e, || Some(time)).unwrap().is_empty());
}
fn start<'a>(e: &mut Engine, w: &World, fs: &'a Faults, initial: &str) -> Bound<'a, Faults> {
    admit(e, &w.get("c0").op, "D1");
    if !initial.is_empty() {
        let mut op = w.get("t0").op.clone();
        op.payload = Payload::Insert {
            pos: 0,
            text: initial.into(),
        };
        admit(e, &op, "D1");
    }
    let mut active = Bound::attach(fs, e, |_| {}).unwrap();
    write_file(fs, w, initial, 3);
    publish_tip(&mut active, e, w, TIME);
    active
}

#[test]
fn one_intent_keeps_both_heads_of_a_replacement_across_a_restart() {
    let (store, mut e, w) = fixture();
    let fs = files();
    let mut active = start(&mut e, &w, &fs, "before");
    let initial = heads(&e, &w);
    let saved = write_file(&fs, &w, "中\0\r\n", 2);
    let conn = e.connect_folder(|_| false).unwrap();
    fs.calls.borrow_mut().clear();
    assert!(matches!(
        active
            .take_save(&mut e, store.path(), &saved, Limits::default())
            .unwrap(),
        Taken::Edited
    ));
    assert_eq!(single_notice(&conn).docs.as_ref(), [doc(&w)]);
    let doc_heads = heads(&e, &w);
    assert_eq!(doc_heads.len(), 2);
    let version = public(&e, &w, active.id);
    let last = version.history.visits.last().unwrap();
    assert!(last.save);
    assert_eq!(last.version.heads, doc_heads);
    let mut intent = None;
    for id in doc_heads.iter() {
        let op = e.reader().at_cut(|c| c.op(*id)).unwrap().unwrap();
        assert_eq!(op.author, actor("E"));
        assert_eq!(op.parents, initial);
        assert_eq!(op.intent, *intent.get_or_insert(op.intent));
        assert_eq!(op.branch, BranchId::MAIN);
        assert_eq!(op.grant, Some(w.id("g1")));
    }
    let calls = fs.calls.borrow();
    let names: Vec<_> = calls.iter().map(|(c, _)| *c).collect();
    assert!(
        names
            .windows(3)
            .any(|w| w == ["sync file", "sync dir", "stat"])
    );
    drop(calls);
    assert_eq!(main(&e, &w), "中\0\r\n");
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    assert!(matches!(
        active
            .take_save(&mut e, store.path(), &saved, Limits::default())
            .unwrap(),
        Taken::Recorded
    ));
    assert_eq!(heads(&e, &w), doc_heads);
    assert!(notices(&conn).is_empty());
    e.store.test_audit_primary().unwrap();
}

#[test]
fn a_quiet_short_write_has_one_proposal_on_n_and_no_edit_on_main() {
    for length in [0, 4096] {
        let (store, mut e, w) = fixture();
        let fs = files();
        let original = "a".repeat(10_000);
        let mut active = start(&mut e, &w, &fs, &original);
        let n = heads(&e, &w);
        append(&mut e, &w, 992, "latest");
        let current = heads(&e, &w);
        let draft = &original[..length];
        let mut saved = write_file(&fs, &w, draft, 59);
        let conn = e.connect_folder(|_| false).unwrap();
        let actual = active
            .take_save(&mut e, store.path(), &saved, Limits::default())
            .unwrap();
        assert!(
            matches!(actual,Taken::Wait(t) if t==Duration::from_secs(1)),
            "length {length}: {actual:?}, script {:?}",
            lines::Comparisons::new(&original, draft)
                .unwrap()
                .latest
                .iter()
                .last()
        );
        saved.quiet = LONG;
        let (branch, row) = active
            .take_save(&mut e, store.path(), &saved, Limits::default())
            .unwrap()
            .only_candidate(&e);
        assert_eq!(row.doc, doc(&w));
        assert_eq!(row.reason, Reason::CutShort);
        assert_eq!(row.base, n);
        assert_eq!(
            text(e.reader(), row.doc, &row.version.heads, branch).unwrap(),
            draft
        );
        assert_eq!(heads(&e, &w), current);
        assert!(notices(&conn).is_empty());
        let observed = public(&e, &w, active.id);
        assert_eq!(observed.history.visits.last().unwrap().version.heads, n);
        assert_eq!(observed.observed, row.version.text);
        drop(active);
        let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
        publish_tip(&mut active, &mut e, &w, TIME + 70_000);
        let again = write_file(&fs, &w, draft, 65);
        assert!(matches!(
            active
                .take_save(&mut e, store.path(), &again, Limits::default())
                .unwrap(),
            Taken::Recorded
        ));
        let mut count = 0;
        e.reader()
            .folder(|v| {
                v.visit::<Candidate>(&[], |_, _| {
                    count += 1;
                    Ok(true)
                })
            })
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(heads(&e, &w), current);
    }
}

#[test]
fn a_late_file_write_uses_its_own_version_even_if_the_document_advanced() {
    let (store, mut e, w) = fixture();
    let fs = files();
    let mut active = start(&mut e, &w, &fs, "base");
    let initial = heads(&e, &w);
    let root = fs.location().unwrap();
    let p = Path::new(PATH);
    let mut late = std::fs::OpenOptions::new()
        .write(true)
        .open(root.join(p))
        .unwrap();
    append(&mut e, &w, 991, " plus");
    publish_tip(&mut active, &mut e, &w, TIME + 100_000);
    std::io::Write::write_all(&mut late, b"case").unwrap();
    late.sync_all().unwrap();
    drop(late);
    let mut name = None;
    e.reader()
        .folder(|view| {
            view.visit::<Old>(&active.id, |(_, n), _| {
                name = Some(n);
                Ok(false)
            })
        })
        .unwrap();
    let file = Displaced::read(&e, active.id, name.unwrap()).unwrap();
    let saved = Saved {
        looked: Some(u64::MAX),
        node: doc(&w),
        old: name,
        path: file.path(),
        seen: fs.stat(&file.path()).unwrap(),
        quiet: QUIET,
    };
    let current = public(&e, &w, active.id);
    let (taken, counts) = deve_ledger::store::with_hook_counts(|| {
        active
            .take_save(&mut e, store.path(), &saved, Limits::default())
            .unwrap()
    });
    assert!(matches!(taken, Taken::Edited));
    assert_eq!(counts.diff_since_named, 1);
    let changed = Displaced::read(&e, active.id, file.name).unwrap();
    let visits = &changed.row.history.visits;
    assert_eq!(visits[0].version.heads, initial);
    assert_eq!(
        visits.last().unwrap().version.text,
        Fingerprint::of(b"case")
    );
    assert_eq!(main(&e, &w), "case plus");
    assert_eq!(public(&e, &w, active.id), current);
    assert_eq!(std::fs::read(root.join(p)).unwrap(), b"base plus");
    assert!(matches!(
        changed
            .retire(&mut active, &mut e, Some(TIME + 800_000))
            .unwrap(),
        publish::Inspection::Retire(_)
    ));
    assert!(stat_missing(&fs, &file.path()));
}
fn stat_missing(fs: &Faults, p: &Path) -> bool {
    publish::stat(fs, p).unwrap().is_none()
}

#[test]
fn cutoff_and_overwrite_are_distinct_from_a_stale_buffer() {
    use store::folder::Kind;
    for (exact, external, kind) in [
        (false, false, Kind::Kept),
        (true, false, Kind::TakenBack),
        (false, true, Kind::SavedOver),
    ] {
        let (store, mut e, w) = fixture();
        let fs = files();
        let first = "alpha\nbeta\n";
        let suffix = "a whole paragraph that was added in the client\n";
        let mut active = start(&mut e, &w, &fs, first);
        if external {
            let one = write_file(&fs, &w, &format!("{first}{suffix}"), 3);
            assert!(matches!(
                active
                    .take_save(&mut e, store.path(), &one, Limits::default())
                    .unwrap(),
                Taken::Edited
            ));
        } else {
            append(&mut e, &w, 981, suffix);
            publish_tip(&mut active, &mut e, &w, TIME + 50_000);
        }
        let draft = if exact {
            first.to_owned()
        } else {
            format!("start\n{first}")
        };
        let saved = write_file(&fs, &w, &draft, 3);
        let outcome = active
            .take_save(&mut e, store.path(), &saved, Limits::default())
            .unwrap();
        assert!(matches!(outcome, Taken::Edited), "{outcome:?}");
        let desired = if exact || external {
            draft
        } else {
            draft + suffix
        };
        assert_eq!(main(&e, &w), desired);
        let records = marks(&e, doc(&w));
        let m = records
            .iter()
            .find(|m| m.kind == kind)
            .unwrap_or_else(|| panic!("{records:?} need {kind:?}"));
        assert_eq!(m.intent.unwrap().author, actor("E"));
        // A file edit aligns to the left and retains the pre-existing
        // final LF. The explicit app insertion came after that LF.
        let start = (first.len() - usize::from(external)) as u64;
        assert_eq!(m.range, start..start + suffix.len() as u64);
        assert_eq!(
            text(e.reader(), doc(&w), &m.heads, BranchId::MAIN).unwrap(),
            format!("{first}{suffix}")
        );
    }
}

mod more;

mod restart;

#[test]
fn no_old_text_replayed_if_n_only_gets_a_suffix() {
    let (_dir, mut e, w) = fixture();
    let fs = files();
    let mut active = start(&mut e, &w, &fs, "first");
    for i in 1..=4 {
        append(&mut e, &w, 3_000 + i, " step");
        publish_tip(&mut active, &mut e, &w, TIME + i * 40_000);
    }
    let draft = main(&e, &w) + " done";
    let saved = write_file(&fs, &w, &draft, 3);
    let file = Source::load(&e, active.id, &active.row, &saved).unwrap();
    assert_eq!(file.history().visits.len(), 5);
    e.test_take_a3_counters();
    let decision = versions::decide(
        e.reader(),
        active.id,
        &file,
        &draft,
        Fingerprint::of(draft.as_bytes()),
    )
    .unwrap();
    assert!(matches!(decision.choice, Choice::Edit { .. }));
    assert_eq!(e.test_take_a3_counters().view_replay.read_load.completed, 1);
}
#[test]
fn a_displaced_visit_of_this_file_is_not_a_save_from_another_file() {
    let (dir, mut e, w) = fixture();
    let fs = files();
    let mut active = start(&mut e, &w, &fs, "entry");
    let draft = write_file(&fs, &w, "external", 3);
    assert!(matches!(
        active
            .take_save(&mut e, dir.path(), &draft, Limits::default())
            .unwrap(),
        Taken::Edited
    ));
    append(&mut e, &w, 4331, " and app");
    publish_tip(&mut active, &mut e, &w, TIME + 40_000);
    assert_eq!(main(&e, &w), "external and app");
    let inv = publish::Inventory::load(&fs, &e, active.id).unwrap();
    assert_eq!(inv.old(doc(&w)).len(), 1);
    // The displaced file still carries the public visit. Reverting
    // the public text is an exact undo even before that file retires.
    let undo = write_file(&fs, &w, "external", 3);
    let got = active
        .take_save(&mut e, dir.path(), &undo, Limits::default())
        .unwrap();
    assert!(matches!(got, Taken::Edited), "{got:?}");
    assert_eq!(main(&e, &w), "external");
    assert!(
        marks(&e, doc(&w))
            .iter()
            .any(|m| m.kind == store::folder::Kind::TakenBack)
    );
}

#[test]
fn a_nonblock_prefix_and_a_block_with_a_preserved_suffix_are_edits() {
    for (n, suffix) in [(4000, ""), (4096, "!")] {
        let (dir, mut e, w) = fixture();
        let fs = files();
        let initial = "a".repeat(10_000 - suffix.len()) + suffix;
        let mut active = start(&mut e, &w, &fs, &initial);
        let draft = "a".repeat(n - suffix.len()) + suffix;
        let saved = write_file(&fs, &w, &draft, 2);
        let got = active
            .take_save(&mut e, dir.path(), &saved, Limits::default())
            .unwrap();
        assert!(matches!(got, Taken::Edited), "{got:?}");
        assert_eq!(main(&e, &w), draft);
    }
}

mod edges;
mod large;
