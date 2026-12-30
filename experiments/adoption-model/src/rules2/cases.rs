use super::delivery::{Inbox, orders};
use super::*;
use Body::*;
use Item::*;
use Target::*;

const A: Branch = Branch(1);
const ALL: Caps = Caps::ALL;
const OWN: Caps = Caps::UNDO_OWN;
const REVIEW: Caps = Caps::ADOPT;
const WRITE: Caps = Caps::TEXT.and(Caps::TREE);

fn p(n: u32) -> Key {
    Key {
        author: Actor(1),
        intent: n,
    }
}
fn agent(n: u32) -> Key {
    Key {
        author: Actor(2),
        intent: n,
    }
}
fn one(id: Id) -> Set {
    Set::one(id)
}
fn take(source: Branch, frontier: Set) -> Body {
    Take {
        source,
        frontier,
        start: false,
    }
}
fn start(source: Branch, frontier: Set) -> Body {
    Take {
        source,
        frontier,
        start: true,
    }
}
fn undo(t: Target, k: Key) -> Body {
    Control(vec![(t, Undo(k))])
}
fn cancel(t: Target, addr: Addr) -> Body {
    Control(vec![(t, Cancel(vec![addr]))])
}

struct Story {
    b: Book,
    log: Vec<Frame>,
}

impl Story {
    fn new() -> Self {
        Self {
            b: Book::new(),
            log: vec![],
        }
    }

    fn draft(&self, line: Branch, key: Key, at: Set, body: Body) -> Frame {
        let id = self.log.len();
        let scope = match creation(line) {
            None => Scope::legacy(line),
            Some(i) if i == id => Scope::own(),
            Some(i) => Scope::named(i),
        };
        let mut f = Frame {
            id,
            line,
            key,
            grant: Grant {
                actor: key.author,
                scope,
                caps: ALL,
            },
            deps: at,
            parents: BTreeMap::new(),
            body,
        };
        for (t, _) in self.b.parts(&f.body).unwrap() {
            let ids = self.b.heads(self.b.down(at), line, t).unwrap();
            f.parents.insert(t, ids);
            f.deps |= ids;
        }
        f
    }

    fn record(&mut self, f: Frame) -> Id {
        self.b.apply(&f, true).unwrap();
        self.log.push(f);
        self.log.len() - 1
    }

    fn add(&mut self, line: Branch, key: Key, body: Body) -> Id {
        let f = self.draft(line, key, self.b.all(), body);
        self.record(f)
    }

    fn read(&self, b: Branch, d: Id) -> String {
        self.b.text(self.b.view(self.b.all(), b), d)
    }

    fn check(&self, name: &str) {
        orders(name, &self.log, &self.b);
    }
}

fn two_docs() -> Story {
    let mut s = Story::new();
    s.add(MAIN, p(1), Create("notes".into()));
    s.add(MAIN, p(2), Create("proof".into()));
    s.add(MAIN, p(3), Rename(0, "theorem".into(), false));
    // Neither document depends on the other edit.
    s.record(s.draft(MAIN, p(3), one(2), Insert(0, 0, "甲".into())));
    s.record(s.draft(MAIN, p(3), one(2), Insert(1, 0, "乙".into())));
    s
}

#[test]
fn whole_or_parked_then_partial_redo() {
    let mut s = two_docs();
    let u = s.add(
        MAIN,
        p(4),
        Control(vec![
            (Tree, Undo(p(3))),
            (Doc(0), Undo(p(3))),
            (Doc(1), Undo(p(3))),
        ]),
    );
    let mut q = Inbox::default();
    let mut b = Book::new();
    for i in [0, 1, 2, 3, u] {
        q.deliver(&mut b, &s.log, i);
    }
    let old = b.view(b.all(), MAIN);
    assert!(!b.all().has(u));
    assert_eq!(b.text(old, 0), "甲");
    assert_eq!(b.h.tree(old)[&Node::Of(0)].name, "theorem");
    q.deliver(&mut b, &s.log, 4);
    let now = b.view(b.all(), MAIN);
    assert_eq!(b.text(now, 0), "");
    assert_eq!(b.text(now, 1), "");
    assert_eq!(b.h.tree(now)[&Node::Of(0)].name, "notes");
    let anchor = s.add(MAIN, p(5), Anchor(one(u)));
    let frozen = s.b.events[&anchor].anchor.unwrap();
    assert_eq!(frozen, s.b.at(MAIN, one(u)).unwrap());
    assert_eq!(s.b.events[&u].slots.len(), 3);
    for t in [Tree, Doc(0), Doc(1)] {
        assert_eq!(s.b.heads(s.b.down(one(u)), MAIN, t), Ok(one(u)));
    }
    let r = s.record(s.draft(MAIN, p(6), one(u), cancel(Doc(1), (u, 2))));
    assert_eq!(s.read(MAIN, 0), "");
    assert_eq!(s.read(MAIN, 1), "乙");
    s.record(s.draft(
        MAIN,
        p(7),
        one(r),
        Control(vec![
            (Tree, Cancel(vec![(u, 0)])),
            (Doc(0), Cancel(vec![(u, 1)])),
        ]),
    ));
    assert_eq!(s.read(MAIN, 0), "甲");
    assert_eq!(s.read(MAIN, 1), "乙");
    assert_eq!(s.b.text(frozen, 1), "");
    assert_eq!(
        s.b.h.tree(s.b.view(s.b.all(), MAIN))[&Node::Of(0)].name,
        "theorem"
    );
    s.check("whole");
}

#[test]
fn duplicate_original_and_two_distinct_undos() {
    let mut s = Story::new();
    s.add(MAIN, p(1), Create("d".into()));
    s.add(MAIN, p(2), Insert(0, 0, "仍".into()));
    let a = s.add(MAIN, p(3), undo(Doc(0), p(2)));
    let b = s.record(s.draft(MAIN, p(4), one(1), undo(Doc(0), p(2))));
    s.b.apply(&s.log[b], false).unwrap();
    assert_eq!(s.b.all().len(), 4);
    s.add(MAIN, p(5), cancel(Doc(0), (a, 0)));
    assert_eq!(s.read(MAIN, 0), "");
    s.add(MAIN, p(6), cancel(Doc(0), (b, 0)));
    assert_eq!(s.read(MAIN, 0), "仍");
    s.check("twice");
}

#[test]
fn fixed_fork_ignores_main_evidence_and_uses_its_own_tree() {
    let mut s = Story::new();
    s.add(MAIN, p(1), Create("d".into()));
    s.add(MAIN, p(2), Insert(0, 0, "old".into()));
    s.add(MAIN, p(3), Insert(0, 3, "!".into()));
    s.add(MAIN, p(4), Rename(0, "renamed".into(), false));
    s.add(MAIN, p(5), Rename(0, "gone".into(), true));
    let f = fork(5);
    s.add(f, p(6), start(MAIN, one(1)));
    assert_eq!(s.read(f, 0), "old");
    let mut bad = s.draft(f, p(7), s.b.all(), Insert(0, 3, "?".into()));
    bad.parents.insert(Doc(0), one(2));
    assert_eq!(
        s.b.apply(&bad, true),
        Err(Error::Replay(Reject::BranchViolation))
    );
    let edit = s.add(f, p(7), Insert(0, 3, "?".into()));
    assert_eq!(s.read(f, 0), "old?");
    assert_eq!(s.read(MAIN, 0), "old!");
    let tree = |b| s.b.h.tree(s.b.view(s.b.all(), b))[&Node::Of(0)].clone();
    assert_eq!(tree(f).name, "d");
    assert_eq!(tree(MAIN).parent, Node::Trash);
    assert_eq!(s.b.at(f, one(2)), Err(Error::Selection));
    s.add(f, p(8), Anchor(one(edit)));
    s.add(f, p(9), take(MAIN, one(4)));
    assert_eq!(
        s.b.h.tree(s.b.view(s.b.all(), f))[&Node::Of(0)].parent,
        Node::Trash
    );
    assert_eq!(s.read(f, 0), "old!?");
    assert_eq!(s.b.text(s.b.events[&7].anchor.unwrap(), 0), "old?");
    s.check("fixed");
}

#[test]
fn nested_forks_charge_original_edges_even_on_repeat() {
    let mut s = Story::new();
    s.add(MAIN, p(1), Create("d".into()));
    s.add(MAIN, agent(2), Insert(0, 0, "仍".into()));
    let a = fork(2);
    s.add(a, p(3), start(MAIN, one(1)));
    let u = s.add(a, p(4), undo(Doc(0), agent(2)));
    let b = fork(4);
    s.add(b, p(5), start(a, one(u)));
    assert_eq!(s.read(b, 0), "");
    let r = s.add(b, p(6), cancel(Doc(0), (u, 0)));
    assert_eq!(s.read(b, 0), "仍");
    let mut weak = s.draft(MAIN, p(7), s.b.all(), take(b, one(r)));
    weak.grant.caps = REVIEW.and(OWN);
    assert_eq!(s.b.apply(&weak, true), Err(Error::Rights));
    let first = s.add(MAIN, p(7), take(b, one(r)));
    let mut again = s.draft(MAIN, p(8), s.b.all(), take(b, one(r)));
    again.grant.caps = REVIEW;
    assert_eq!(s.b.apply(&again, true), Err(Error::Rights));
    s.add(MAIN, p(8), take(b, one(r)));
    assert_eq!(s.read(MAIN, 0), "仍");
    let mut guarded = s.draft(MAIN, p(9), s.b.all(), cancel(Doc(0), (r, 0)));
    guarded.grant.caps = Caps::UNDO_ANY;
    assert_eq!(s.b.apply(&guarded, true), Err(Error::Rights));
    let h = s.add(MAIN, p(9), cancel(Doc(0), (r, 0)));
    assert_eq!(s.read(MAIN, 0), "");
    let mut indirect = s.draft(MAIN, p(10), s.b.all(), cancel(Doc(0), (h, 0)));
    indirect.grant.caps = Caps::UNDO_ANY;
    assert_eq!(s.b.apply(&indirect, true), Err(Error::Rights));
    assert_eq!(s.b.text(s.b.at(MAIN, one(first)).unwrap(), 0), "仍");
    s.check("nested");
}

#[test]
fn transfer_charges_only_new_items_on_the_receiving_fork() {
    let mut s = Story::new();
    s.add(MAIN, p(1), Create("d".into()));
    s.add(MAIN, p(2), Insert(0, 0, "x".into()));
    let a = fork(2);
    s.add(a, p(3), start(MAIN, one(1)));
    let b = fork(3);
    s.add(b, p(4), start(MAIN, one(0)));
    let u = s.add(a, p(5), undo(Doc(0), p(2)));
    let mut pull = s.draft(b, p(6), s.b.all(), take(a, one(u)));
    assert_eq!(s.b.apply(&pull, true), Err(Error::Selection));
    let mut follow = s.draft(b, p(7), s.b.all(), take(MAIN, one(1)));
    follow.grant.caps = Caps::TREE;
    assert_eq!(s.b.apply(&follow, true), Err(Error::Rights));
    follow.grant.caps = WRITE;
    s.record(follow);
    assert_eq!(s.read(b, 0), "x");
    pull = s.draft(b, p(8), s.b.all(), take(a, one(u)));
    pull.grant.caps = WRITE;
    assert_eq!(s.b.apply(&pull, true), Err(Error::Rights));
    pull.grant.caps = WRITE.and(OWN);
    s.record(pull);
    assert_eq!(s.read(b, 0), "");
    let mut repeat = s.draft(b, p(9), s.b.all(), take(a, one(u)));
    repeat.grant.caps = WRITE;
    s.record(repeat);
    assert_eq!(s.read(b, 0), "");
    s.check("transfer");
}

#[test]
fn evidence_is_not_a_replay_parent_but_is_in_a_proposal_receipt() {
    let mut s = Story::new();
    s.add(MAIN, p(1), Create("d".into()));
    s.add(MAIN, p(2), Insert(0, 0, "仍".into()));
    let u = s.add(A, agent(3), undo(Doc(0), p(2)));
    let mut edit = s.draft(A, p(4), one(1), Insert(0, 0, "甲".into()));
    edit.deps = edit.deps.with(u);
    let e = s.record(edit);
    assert_eq!(
        s.b.text(s.b.h.replay_past(s.b.slot((e, 0)).unwrap()), 0),
        "仍"
    );
    assert_eq!(s.read(A, 0), "甲");
    let mut take = s.draft(MAIN, p(5), s.b.all(), take(A, one(e)));
    take.grant.caps = REVIEW;
    assert_eq!(s.b.apply(&take, true), Err(Error::Rights));
    take.grant.caps = ALL;
    s.record(take);
    assert_eq!(s.read(MAIN, 0), "甲");
    s.check("proposal");
}

#[test]
fn spike_four_keeps_the_human_edit() {
    let mut s = Story::new();
    s.add(MAIN, p(1), Create("d".into()));
    s.add(MAIN, p(2), Insert(0, 0, "ab".into()));
    let e = s.add(A, agent(3), Insert(0, 2, "1122".into()));
    let m = s.add(A, p(4), Control(vec![(Doc(0), Mask(e, 0, 2))]));
    assert_eq!(s.read(MAIN, 0), "ab");
    let mut unapproved = s.draft(MAIN, p(5), s.b.all(), take(A, one(m)));
    unapproved.grant.caps = WRITE.and(Caps::UNDO_ANY);
    assert_eq!(s.b.apply(&unapproved, true), Err(Error::Rights));
    s.add(MAIN, p(5), take(A, one(m)));
    assert_eq!(s.read(MAIN, 0), "ab22");
    s.add(MAIN, p(6), Delete(0, 2, 1));
    s.add(MAIN, p(6), Insert(0, 2, "3".into()));
    assert_eq!(s.read(MAIN, 0), "ab32");
    let n = s.add(A, agent(7), Insert(0, 4, "!".into()));
    s.add(MAIN, p(8), take(A, one(n)));
    assert_eq!(s.read(MAIN, 0), "ab32!");
    s.add(MAIN, p(9), cancel(Doc(0), (m, 0)));
    assert_eq!(s.read(MAIN, 0), "ab3112!");
    s.add(
        MAIN,
        p(10),
        Control(vec![(Doc(0), Undo(agent(3))), (Doc(0), Undo(agent(7)))]),
    );
    assert_eq!(s.read(MAIN, 0), "ab3");
    s.check("spike");
}

#[test]
fn first_show_is_one_signing_check_for_the_whole_command() {
    let mut s = Story::new();
    s.add(MAIN, p(1), Create("d".into()));
    s.add(A, agent(6), Insert(0, 0, "x".into()));
    s.add(A, agent(2), Delete(0, 0, 1));
    let d = s.record(s.draft(A, agent(3), one(1), Delete(0, 0, 1)));
    s.add(MAIN, p(2), take(A, one(2).with(d)));
    let cut = s.b.all();
    let rows = Control(vec![(Doc(0), Undo(agent(2))), (Doc(0), Undo(agent(3)))]);
    let mut reveal = s.draft(MAIN, agent(4), cut, rows);
    reveal.grant.caps = OWN;
    assert_eq!(s.b.apply(&reveal, true), Err(Error::FirstShow));
    assert_eq!(s.b.all(), cut);
    let mut receiver = s.b.clone();
    receiver.apply(&reveal, false).unwrap();
    assert_eq!(receiver.text(receiver.view(receiver.all(), MAIN), 0), "x");
    reveal.grant.caps = OWN.and(REVIEW);
    s.record(reveal);
    assert_eq!(s.read(MAIN, 0), "x");
    s.check("first show");
    // A visible intermediate prefix would overcharge this command.
    let mut hide = s.draft(
        MAIN,
        agent(5),
        cut,
        Control(vec![
            (Doc(0), Undo(agent(2))),
            (Doc(0), Undo(agent(3))),
            (Doc(0), Undo(agent(6))),
        ]),
    );
    hide.grant.caps = OWN;
    s.record(hide);
    assert_eq!(s.read(MAIN, 0), "");
}

#[test]
fn every_group_must_pass_against_the_same_old_cut() {
    let mut s = two_docs();
    let mut broken = s.draft(
        MAIN,
        p(4),
        s.b.all(),
        Control(vec![(Tree, Undo(p(3))), (Doc(0), Undo(p(99)))]),
    );
    let before = s.b.h.len();
    assert_eq!(
        s.b.apply(&broken, true),
        Err(Error::Replay(Reject::EmptyUndo))
    );
    assert_eq!(s.b.h.len(), before);
    assert_eq!(s.b.names.len(), before);
    broken.body = Control(vec![(Tree, Undo(p(3))), (Doc(0), Cancel(vec![(5, 0)]))]);
    assert_eq!(s.b.apply(&broken, true), Err(Error::Address));
    let u = s.add(MAIN, p(5), undo(Tree, p(3)));
    let mut bad = s.draft(MAIN, p(6), s.b.all(), cancel(Doc(0), (u, 0)));
    assert_eq!(
        s.b.apply(&bad, true),
        Err(Error::Replay(Reject::InvalidRevert))
    );
    bad.body = cancel(Tree, (u, 1));
    assert_eq!(s.b.apply(&bad, true), Err(Error::Address));
    bad.body = Control(vec![(Tree, Cancel(vec![(u, 0), (u, 0)]))]);
    assert_eq!(s.b.apply(&bad, true), Err(Error::Order));
    bad.body = Control(vec![(Doc(0), Undo(p(3))), (Tree, Undo(p(3)))]);
    assert_eq!(s.b.apply(&bad, true), Err(Error::Order));
    bad.body = Control(vec![(Doc(0), Undo(p(3))), (Doc(0), Undo(p(3)))]);
    assert_eq!(s.b.apply(&bad, true), Err(Error::Order));
    bad.body = Anchor(one(u).with(0));
    assert_eq!(s.b.apply(&bad, true), Err(Error::Selection));
}

#[test]
fn masks_are_local_normal_runs_and_sibling_guards_stay_separate() {
    let mut s = Story::new();
    s.add(MAIN, p(1), Create("d".into()));
    s.add(MAIN, p(2), Insert(0, 0, "a".into()));
    let i = s.add(A, agent(1), Insert(0, 1, "123".into()));
    let mut f = s.draft(A, p(3), s.b.all(), Control(vec![(Doc(0), Mask(i, 0, 1))]));
    f.body = Control(vec![(Doc(0), Mask(i, 0, 1)), (Doc(0), Mask(i, 1, 2))]);
    assert_eq!(s.b.apply(&f, true), Err(Error::Order));
    f.body = Control(vec![(Doc(0), Mask(1, 0, 1))]);
    assert_eq!(
        s.b.apply(&f, true),
        Err(Error::Replay(Reject::InvalidDecline))
    );
    f.body = Control(vec![(Doc(0), Mask(i, 0, 4))]);
    assert_eq!(s.b.apply(&f, true), Err(Error::Selection));
    let m = s.add(
        A,
        p(3),
        Control(vec![(Doc(0), Mask(i, 0, 1)), (Doc(0), Mask(i, 2, 3))]),
    );
    s.add(MAIN, p(4), take(A, one(m)));
    assert_eq!(s.read(MAIN, 0), "a2");
    let both = Control(vec![(Doc(0), Undo(p(2))), (Doc(0), Cancel(vec![(m, 1)]))]);
    let mut mixed = s.draft(MAIN, p(5), s.b.all(), both);
    mixed.grant.caps = OWN.and(REVIEW);
    assert_eq!(s.b.apply(&mixed, true), Err(Error::Rights));
    mixed.grant.caps = Caps::UNDO_ANY;
    assert_eq!(s.b.apply(&mixed, true), Err(Error::Rights));
    assert_eq!(s.read(MAIN, 0), "a2");
    mixed.grant.caps = ALL;
    let r = s.record(mixed);
    assert_eq!(s.read(MAIN, 0), "23");
    let mut cheap = s.draft(MAIN, p(6), s.b.all(), cancel(Doc(0), (r, 0)));
    cheap.grant.caps = OWN;
    s.record(cheap);
    assert_eq!(s.read(MAIN, 0), "a23");
    s.check("siblings");
}

#[test]
fn a_legacy_or_foreign_scope_cannot_start_or_write_a_fork() {
    let mut s = Story::new();
    let f = fork(0);
    let mut open = s.draft(f, p(1), Set::EMPTY, start(MAIN, Set::EMPTY));
    open.grant.scope = Scope::legacy(f);
    assert_eq!(s.b.apply(&open, true), Err(Error::Rights));
    open.grant.scope = Scope::own();
    open.grant.caps = Caps::NONE;
    s.record(open);
    let mut write = s.draft(f, agent(2), one(0), Create("fork".into()));
    write.grant.scope = Scope::own();
    assert_eq!(s.b.apply(&write, true), Err(Error::Rights));
    write.grant.scope = Scope::named(1);
    assert_eq!(s.b.apply(&write, true), Err(Error::Rights));
    write.grant.scope = Scope::named(0);
    write.grant.actor = p(2).author;
    assert_eq!(s.b.apply(&write, true), Err(Error::Rights));
    write.grant.actor = agent(2).author;
    write.deps = Set::EMPTY;
    assert_eq!(s.b.apply(&write, true), Err(Error::Line));
    s.add(MAIN, p(2), Create("elsewhere".into()));
    let not_seen = s.draft(f, p(3), one(0), take(MAIN, one(1)));
    assert_eq!(s.b.apply(&not_seen, true), Err(Error::Selection));
}

#[test]
fn only_a_signed_incoming_step_moves_data_between_forks() {
    let mut s = Story::new();
    s.add(MAIN, p(1), Create("d".into()));
    let a = fork(1);
    s.add(a, p(2), start(MAIN, one(0)));
    let x = s.add(a, p(3), Insert(0, 0, "甲".into()));
    let b = fork(3);
    s.add(b, p(4), start(a, one(x)));
    let y = s.add(a, p(5), Insert(0, 1, "乙".into()));
    s.add(b, p(6), Insert(0, 1, "丙".into()));
    assert_eq!(s.read(b, 0), "甲丙");
    let mut wrong = s.draft(b, p(7), s.b.all(), take(a, one(5)));
    assert_eq!(s.b.apply(&wrong, true), Err(Error::Selection));
    wrong.body = take(b, one(5));
    assert_eq!(s.b.apply(&wrong, true), Err(Error::Selection));
    s.add(b, p(8), take(a, one(y)));
    assert_eq!(s.read(b, 0), "甲乙丙");
    assert_eq!(s.read(MAIN, 0), "");
    s.check("explicit");
}

#[test]
fn connected_vectors_and_retry_of_an_old_review() {
    // §2. Grant handling is resolved in this model. The ID order for
    // the two mask targets follows the model's own stable IDs.
    let mut s = Story::new();
    s.add(MAIN, p(6), Create("notes.md".into()));
    let t0 = s.add(MAIN, p(7), Insert(0, 0, "ab".into()));
    let k = s.add(A, agent(12), Insert(0, 0, "z".into()));
    let i = s.add(A, agent(13), Insert(0, 3, "甲🙂乙".into()));
    let d = s.add(
        A,
        p(14),
        Control(vec![(Doc(0), Mask(k, 0, 1)), (Doc(0), Mask(i, 1, 2))]),
    );
    let r = s.add(MAIN, p(15), take(A, one(d)));
    assert_eq!(s.read(MAIN, 0), "ab甲乙");
    let f = fork(6);
    let start_id = s.add(f, p(16), start(MAIN, one(t0)));
    assert_eq!(s.read(f, 0), "ab");
    let u = s.add(
        f,
        p(17),
        Control(vec![(Tree, Undo(p(6))), (Doc(0), Undo(p(7)))]),
    );
    assert!(s.b.h.tree(s.b.view(s.b.all(), f)).is_empty());
    assert_eq!(s.read(f, 0), "");
    s.add(f, p(18), cancel(Tree, (u, 0)));
    assert_eq!(s.read(f, 0), "");
    let mut redo = s.draft(f, p(19), s.b.all(), cancel(Doc(0), (u, 1)));
    redo.grant.caps = OWN;
    let e = s.record(redo);
    let old = s.b.all();
    assert_eq!(s.read(f, 0), "ab");
    let t = s.add(f, p(20), take(MAIN, one(r)));
    assert_eq!(s.read(f, 0), "ab甲乙");
    s.add(MAIN, p(21), take(f, one(t)));
    assert_eq!(s.read(MAIN, 0), "ab甲乙");
    assert_eq!(s.b.line_heads(s.b.down(one(start_id)), f), one(start_id));
    assert_eq!(s.b.line_heads(old, f), one(e));
    assert_eq!(s.b.text(s.b.at(f, one(e)).unwrap(), 0), "ab");
    s.check("vectors");
}

#[test]
fn main_undo_is_free_but_a_fork_crossing_survives_every_relay() {
    let mut s = Story::new();
    s.add(MAIN, p(1), Create("d".into()));
    s.add(MAIN, agent(2), Insert(0, 0, "still".into()));
    let a = fork(2);
    s.add(a, p(3), start(MAIN, one(1)));
    let m = s.add(MAIN, agent(4), undo(Doc(0), agent(2)));
    let mut follow = s.draft(a, p(5), s.b.all(), take(MAIN, one(m)));
    follow.grant.caps = Caps::TEXT.and(OWN);
    s.record(follow);
    assert_eq!(s.read(a, 0), "");
    let b = fork(5);
    s.add(b, agent(6), start(MAIN, one(1)));
    let u = s.add(b, agent(7), undo(Doc(0), agent(2)));
    let mut import = s.draft(a, p(8), s.b.all(), take(b, one(u)));
    import.grant.caps = WRITE.and(OWN);
    assert_eq!(s.b.apply(&import, true), Err(Error::Rights));
    import.grant.caps = WRITE.and(Caps::UNDO_ANY);
    let r = s.record(import);
    let c = fork(8);
    s.add(c, p(9), start(a, one(r)));
    let mut weak = s.draft(MAIN, p(10), s.b.all(), take(c, one(8)));
    weak.grant.caps = REVIEW.and(OWN);
    assert_eq!(s.b.apply(&weak, true), Err(Error::Rights));
    assert!(!s.b.view(s.b.all(), MAIN).has(s.b.slot((u, 0)).unwrap()));
    weak.grant.caps = REVIEW.and(Caps::UNDO_ANY);
    s.record(weak);
    s.add(MAIN, agent(11), cancel(Doc(0), (m, 0)));
    assert_eq!(s.read(MAIN, 0), "");
    s.check("main crossing");
}

#[test]
fn a_local_fork_undo_costs_no_extra_undo_level() {
    let mut s = Story::new();
    s.add(MAIN, p(1), Create("d".into()));
    let a = fork(1);
    s.add(a, p(2), start(MAIN, one(0)));
    let b = fork(2);
    s.add(b, agent(3), start(MAIN, one(0)));
    s.add(b, agent(4), Insert(0, 0, "word".into()));
    let u = s.add(b, agent(5), undo(Doc(0), agent(4)));
    let mut import = s.draft(a, p(6), s.b.all(), take(b, one(u)));
    import.grant.caps = Caps::TEXT;
    s.record(import);
    assert_eq!(s.read(a, 0), "");
    s.check("local undo");
}

#[test]
fn main_even_when_crossing_and_one_grant_on_every_line() {
    let mut s = Story::new();
    let device = Grant {
        actor: p(1).author,
        scope: Scope {
            main: true,
            proposal: Some(A),
            own_forks: true,
            forks: one(1),
        },
        caps: ALL,
    };
    let mut create = s.draft(MAIN, p(1), Set::EMPTY, Create("notes".into()));
    create.grant = device;
    s.record(create);
    let theirs = fork(1);
    s.add(theirs, agent(2), start(MAIN, one(0)));
    let mut edit = s.draft(theirs, p(3), s.b.all(), Insert(0, 0, "draft".into()));
    edit.grant = device;
    s.record(edit);
    let mut proposal = s.draft(A, p(4), s.b.all(), Insert(0, 0, "word".into()));
    proposal.grant = device;
    let i = s.record(proposal);
    let r = s.add(MAIN, p(5), take(A, one(i)));
    let f = fork(5);
    let mut open = s.draft(f, p(6), s.b.all(), start(MAIN, one(r)));
    open.grant = device;
    s.record(open);
    assert_eq!(s.read(f, 0), "word");
    let m = s.add(MAIN, agent(7), undo(Doc(0), p(4)));
    let mut follow = s.draft(f, p(8), s.b.all(), take(MAIN, one(m)));
    // A second device for P. The creation carries the same actor.
    follow.grant.scope = Scope::own();
    follow.grant.caps = Caps::TEXT;
    s.record(follow);
    assert_eq!(s.read(f, 0), "");
    s.check("main native");
}

#[test]
fn a_cut_passes_a_decision_one_projection_at_a_time() {
    let mut s = two_docs();
    let u = s.add(
        MAIN,
        p(4),
        Control(vec![(Doc(0), Undo(p(3))), (Doc(1), Undo(p(3)))]),
    );
    s.add(MAIN, p(5), Insert(0, 0, "after".into()));
    assert_eq!(s.read(MAIN, 0), "after");
    assert_eq!(s.read(MAIN, 1), "");
    let mut starts = cut::Starts::default();
    assert!(!starts.advance(&s.b, 0, one(3))); // Undo reaches the cut.
    assert!(starts.advance(&s.b, 0, one(u)));
    assert!(starts.original(&s.b, u));
    assert!(starts.cancel_needs_history(&s.b, (u, 0)));
    assert!(!starts.cancel_needs_history(&s.b, (u, 1)));
    assert!(starts.advance(&s.b, 1, one(u)));
    assert!(!starts.original(&s.b, u));
    assert!(starts.cancel_needs_history(&s.b, (u, 1)));
    assert!(starts.original(&s.b, 2));
    // An older giver supplies both prefixes before either item can act.
    s.add(
        MAIN,
        p(6),
        Control(vec![
            (Doc(0), Cancel(vec![(u, 0)])),
            (Doc(1), Cancel(vec![(u, 1)])),
        ]),
    );
    assert_eq!(s.read(MAIN, 0), "after甲");
    assert_eq!(s.read(MAIN, 1), "乙");
    assert!(!cut::Starts::default().advance(&s.b, 0, one(u)));
    s.check("cut and recover");
}

#[test]
fn restore_a_mask_that_main_has_already_cancelled() {
    let mut s = Story::new();
    s.add(MAIN, p(1), Create("d".into()));
    let f = fork(1);
    s.add(f, p(2), start(MAIN, one(0)));
    let i = s.add(f, agent(3), Insert(0, 0, "private".into()));
    let m = s.add(f, p(4), Control(vec![(Doc(0), Mask(i, 0, 7))]));
    let addr = (m, 0);
    assert_eq!(s.b.restore_lines(f, addr), Ok(vec![f]));
    s.add(MAIN, p(5), take(f, one(m)));
    assert_eq!(s.b.restore_lines(f, addr), Ok(vec![f, MAIN]));
    assert_eq!(s.read(MAIN, 0), "");
    s.add(MAIN, p(6), cancel(Doc(0), addr));
    assert_eq!(s.read(MAIN, 0), "private");
    assert_eq!(s.read(f, 0), "");
    let lines = s.b.restore_lines(f, addr).unwrap();
    assert_eq!(lines, vec![f]);
    for line in lines {
        s.add(line, p(7), cancel(Doc(0), addr));
    }
    assert_eq!(s.read(f, 0), "private");
    assert_eq!(s.b.restore_lines(f, addr), Err(Error::Selection));
    assert_eq!(s.b.restore_lines(f, (i, 0)), Err(Error::Selection));
    s.check("restore");
}
