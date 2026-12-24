//! Changes against a plain model, in which a text is a list of characters that
//! each have an identity.

use deve_editor::{
    Builder, ChangeError, Changes, OwnRun, Pos, Role, Selection, Splice, Text, correct, rebase,
    replaced_middle,
};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::collections::BTreeSet;

/// A character: who made it, its number, its value. Characters of the first
/// text have the maker 0.
type Char = (u8, u32, char);

const PIECES: &[&str] = &[
    "a",
    "bc",
    " ",
    "\r\n",
    "数",
    "学习",
    "e\u{301}",
    "\u{301}",
    "👨‍👩‍👧",
    "🇨🇳",
    "𝄞",
    "",
];

fn config(cases: u32, seed: u64) -> ProptestConfig {
    ProptestConfig {
        cases,
        rng_seed: RngSeed::Fixed(seed),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

/// A list of edits, their places as shares of the length.
type Edits = Vec<(u16, u8, String)>;

fn string(pieces: std::ops::Range<usize>) -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(PIECES), pieces).prop_map(|all| all.concat())
}

fn edits(count: usize) -> impl Strategy<Value = Edits> {
    prop::collection::vec((any::<u16>(), 0..5u8, string(0..3)), 0..count)
}

fn first(string: &str) -> Vec<Char> {
    string.chars().zip(0..).map(|(c, i)| (0, i, c)).collect()
}

fn text(chars: &[Char]) -> Text {
    let string: String = chars.iter().map(|char| char.2).collect();
    Text::try_from(string.as_str()).unwrap()
}

/// Applies edits one after another, to the list and as `Changes`.
fn edited(before: &[Char], edits: &Edits, maker: u8) -> (Vec<Char>, Changes) {
    let mut chars = before.to_vec();
    let mut builder = Builder::new(before.len() as u32);
    let mut number = 0;
    for (share, deleted, inserted) in edits {
        let at = usize::from(*share) * (chars.len() + 1) / 65536;
        let end = (at + usize::from(*deleted)).min(chars.len());
        let new: Vec<Char> = inserted
            .chars()
            .map(|c| {
                number += 1;
                (maker, number, c)
            })
            .collect();
        builder
            .delete(Pos(at as u32), (end - at) as u32)
            .and_then(|()| builder.insert(Pos(at as u32), inserted, None))
            .unwrap();
        chars.splice(at..end, new);
    }
    (chars, builder.finish().unwrap())
}

/// For each scalar after the changes, where it was before, if it was there.
fn origins(changes: &Changes) -> Vec<Option<u32>> {
    let mut all = Vec::new();
    let mut at = 0;
    for hunk in changes.hunks() {
        all.extend((at..hunk.at.0).map(Some));
        all.extend((0..hunk.inserted_len).map(|_| None));
        at = hunk.at.0 + hunk.deleted;
    }
    all.extend((at..changes.len_before()).map(Some));
    all
}

/// The changes lead from one list to the other, and keep exactly the
/// characters that are in both.
fn leads(changes: &Changes, before: &[Char], after: &[Char]) -> Result<(), TestCaseError> {
    prop_assert_eq!(
        text(before).changed(changes).unwrap().to_string(),
        text(after).to_string()
    );
    prop_assert_eq!(changes.len_after() as usize, after.len());
    let stay: BTreeSet<_> = before.iter().collect();
    for (char, origin) in after.iter().zip(origins(changes)) {
        let kept = origin.map(|at| &before[at as usize]);
        prop_assert_eq!(kept, stay.contains(char).then_some(char));
    }
    Ok(())
}

/// The rule of `rebase`, written as a sort: which character of either side
/// stands where, for the text both changes apply to.
fn both(before: &[Char], queued: &Changes, step: &Changes) -> Vec<(char, bool)> {
    let mut items = Vec::new();
    let mut gone = vec![false; before.len()];
    for (changes, mine) in [(queued, true), (step, false)] {
        for hunk in changes.hunks() {
            let (at, end) = (hunk.at.0, hunk.at.0 + hunk.deleted);
            gone[at as usize..end as usize].fill(true);
            // In one gap: what replaces the stretch before it, then queued
            // text, then a plain insertion, then what replaces the stretch
            // behind it, then the next character.
            let key = match (mine, at < end) {
                (false, true) => (end, 0),
                (true, false) => (at, 1),
                (false, false) => (at, 2),
                (true, true) => (at, 3),
            };
            items.extend(hunk.inserted.chars().map(|c| (key, c, mine)));
        }
    }
    for (index, char) in before.iter().enumerate() {
        if !gone[index] {
            items.push(((index as u32, 4), char.2, false));
        }
    }
    items.sort_by_key(|item| item.0);
    items.into_iter().map(|(_, c, mine)| (c, mine)).collect()
}

proptest! {
    #![proptest_config(config(3000, 0x6a_e0_01))]

    #[test]
    fn edits_build_the_changes_they_make(start in string(0..12), list in edits(9)) {
        let before = first(&start);
        let (after, changes) = edited(&before, &list, 1);
        leads(&changes, &before, &after)?;
        let mut end = None;
        for hunk in changes.hunks() {
            prop_assert!(hunk.deleted > 0 || hunk.inserted_len > 0);
            prop_assert!(end.is_none_or(|end| end < hunk.at.0), "hunks touch");
            prop_assert_eq!(hunk.inserted.chars().count() as u32, hunk.inserted_len);
            end = Some(hunk.at.0 + hunk.deleted);
        }
        let splices = changes.splices();
        prop_assert_eq!(Changes::from_splices(changes.len_before(), &splices).unwrap(), changes);
    }

    #[test]
    fn joining_is_doing_one_after_the_other(
        start in string(0..12), one in edits(6), two in edits(6), three in edits(6),
    ) {
        let a = first(&start);
        let (b, ab) = edited(&a, &one, 1);
        let (c, bc) = edited(&b, &two, 2);
        let (d, cd) = edited(&c, &three, 3);
        let ac = ab.then(&bc).unwrap();
        leads(&ac, &a, &c)?;
        let ad = ac.then(&cd).unwrap();
        leads(&ad, &a, &d)?;
        prop_assert_eq!(ad, ab.then(&bc.then(&cd).unwrap()).unwrap());
    }

    #[test]
    fn queued_edits_and_a_step_pass_each_other(
        start in string(0..12), mine in edits(6), theirs in edits(6),
    ) {
        let before = first(&start);
        let (shown, queued) = edited(&before, &mine, 1);
        let (host, step) = edited(&before, &theirs, 2);
        let over = rebase(&queued, &step).unwrap();
        let joined = step.then(&over.queued).unwrap();
        prop_assert_eq!(&joined, &queued.then(&over.step).unwrap());

        let expected = both(&before, &queued, &step);
        let end: String = expected.iter().map(|item| item.0).collect();
        prop_assert_eq!(text(&before).changed(&joined).unwrap().to_string(), end);

        // Nothing of either side is lost, and only what the other deleted goes.
        prop_assert_eq!(
            over.queued.splices().iter().map(|s| s.text.as_str()).collect::<String>(),
            queued.splices().iter().map(|s| s.text.as_str()).collect::<String>()
        );
        prop_assert_eq!(over.queued.len_before() as usize, host.len());
        prop_assert_eq!(over.step.len_before() as usize, shown.len());
    }

    #[test]
    fn positions_keep_their_side(start in string(0..12), list in edits(6)) {
        let before = first(&start);
        let (_, changes) = edited(&before, &list, 1);
        let origins = origins(&changes);
        for role in [Role::Caret, Role::Start, Role::End] {
            let mut last = Pos(0);
            for at in 0..=before.len() as u32 {
                let to = changes.map(Pos(at), role);
                prop_assert!(last <= to, "{:?} is not monotone at {}", role, at);
                last = to;
                let (left, right) = origins.split_at(to.0 as usize);
                prop_assert!(left.iter().flatten().all(|from| *from < at));
                prop_assert!(right.iter().flatten().all(|from| *from >= at));
            }
        }
    }

    #[test]
    fn a_caret_stays_with_queued_text(start in string(0..12), at in any::<u16>(), list in edits(6)) {
        let before = first(&start);
        let at = Pos(u32::from(at) * (before.len() as u32 + 1) / 65536);
        let (_, step) = edited(&before, &list, 2);
        let typed = [Splice { at, len: 0, text: "Q".into() }];
        let queued = Changes::from_splices(before.len() as u32, &typed).unwrap();
        let over = rebase(&queued, &step).unwrap();
        prop_assert_eq!(over.queued.hunks().next().unwrap().at, step.map(at, Role::Caret));
        // The caret behind the letter stays directly behind it.
        let behind = over.step.map(Pos(at.0 + 1), Role::Caret);
        prop_assert_eq!(behind.0, step.map(at, Role::Caret).0 + 1);
    }

    #[test]
    fn a_selection_covers_no_foreign_edge(
        start in string(1..12), ends in any::<(u16, u16)>(), list in edits(6),
    ) {
        let before = first(&start);
        let share = |share: u16| Pos(u32::from(share) * (before.len() as u32 + 1) / 65536);
        let old = Selection { anchor: share(ends.0), head: share(ends.1) };
        let (_, changes) = edited(&before, &list, 1);
        let after = text(&before).changed(&changes).unwrap();
        let new = old.carried(&changes, &after);
        prop_assert!(after.is_grapheme_boundary(new.anchor));
        prop_assert!(after.is_grapheme_boundary(new.head));
        if new.is_empty() {
            let caret = changes.map(old.head, Role::Caret);
            prop_assert_eq!(new.head, after.ceil_grapheme(caret));
        } else {
            prop_assert_eq!(new.anchor < new.head, old.anchor < old.head);
            // The first and the last cluster each hold something that was
            // selected before.
            let origins = origins(&changes);
            let selected = |from: Pos, to: Pos| origins[from.0 as usize..to.0 as usize]
                .iter()
                .flatten()
                .any(|at| (old.start().0..old.end().0).contains(at));
            prop_assert!(selected(new.start(), after.next_grapheme(new.start())));
            prop_assert!(selected(after.prev_grapheme(new.end()), new.end()));
        }
    }
}

/// The one order of all characters that a list CRDT gives, with whether each is
/// visible.
struct Order(Vec<(Char, bool)>);

impl Order {
    fn visible(&self) -> Vec<Char> {
        self.0.iter().filter(|c| c.1).map(|c| c.0).collect()
    }

    /// Where the visible character `index` is among all.
    fn place(&self, index: usize) -> usize {
        let mut visible = (0..self.0.len()).filter(|at| self.0[*at].1);
        visible.nth(index).unwrap()
    }

    /// The same edits as in [`edited`].
    fn edit(&mut self, edits: &Edits, maker: u8) {
        let mut number = 0;
        for (share, deleted, inserted) in edits {
            let len = self.visible().len();
            let at = usize::from(*share) * (len + 1) / 65536;
            for _ in at..(at + usize::from(*deleted)).min(len) {
                let place = self.place(at);
                self.0[place].1 = false;
            }
            let place = at.checked_sub(1).map_or(0, |left| self.place(left) + 1);
            let new = inserted.chars().map(|c| {
                number += 1;
                ((maker, number, c), true)
            });
            self.0.splice(place..place, new);
        }
    }
}

/// An edit that the editor shows, and the host's text that has it.
#[derive(Debug)]
struct Answer {
    base: Vec<Char>,
    shown: Vec<Char>,
    edit: Changes,
    host: Vec<Char>,
}

impl Answer {
    /// The host's text has the edit, then other people's edits, which can
    /// delete parts of it, and then some deletions undone.
    fn new(start: &str, mine: &Edits, theirs: &Edits, restored: &[u8]) -> Self {
        let base = first(start);
        let (shown, edit) = edited(&base, mine, 1);
        let mut order = Order(base.iter().map(|char| (*char, true)).collect());
        order.edit(mine, 1);
        assert_eq!(order.visible(), shown);
        order.edit(theirs, 2);
        let host = restored.iter().fold(order, |mut order, pick| {
            let hidden = (0..order.0.len()).filter(|at| !order.0[*at].1 && order.0[*at].0.0 == 0);
            if let Some(at) = hidden.collect::<Vec<_>>().get(usize::from(*pick)) {
                order.0[*at].1 = true;
            }
            order
        });
        let host = host.visible();
        Self {
            base,
            shown,
            edit,
            host,
        }
    }

    /// The host's report over the base. `label` gives what it says about a
    /// character of the edit, from its place in the edit's text.
    fn report(&self, label: impl Fn(u32) -> Option<u32>) -> Changes {
        let own: Vec<_> = self.shown.iter().filter(|char| char.0 == 1).collect();
        let mut report = Builder::new(self.base.len() as u32);
        // From the end, so that places in the base stay valid.
        let mut at = self.base.len() as u32;
        for char in self.host.iter().rev() {
            if char.0 == 0 {
                report.delete(Pos(char.1 + 1), at - char.1 - 1).unwrap();
                at = char.1;
            } else {
                let place = own.iter().position(|own| *own == char);
                let label = place.and_then(|place| label(place as u32));
                let value = char.2.to_string();
                report.insert(Pos(at), &value, label).unwrap();
            }
        }
        report.delete(Pos(0), at).unwrap();
        report.finish().unwrap()
    }
}

proptest! {
    #![proptest_config(config(3000, 0x6a_e0_02))]

    #[test]
    fn an_answer_moves_nothing(
        start in string(0..12), mine in edits(5), theirs in edits(5),
        restored in prop::collection::vec(0..6u8, 0..3),
    ) {
        let answer = Answer::new(&start, &mine, &theirs, &restored);
        let report = answer.report(Some);
        let found = correct(&text(&answer.base), &answer.edit, &report).unwrap();
        prop_assert!(found.sound);
        leads(&found.step, &answer.shown, &answer.host)?;
    }

    #[test]
    fn a_refusal_takes_only_the_edit_back(
        start in string(0..12), mine in edits(5), theirs in edits(5),
    ) {
        let base = first(&start);
        let (shown, edit) = edited(&base, &mine, 1);
        let (host, held) = edited(&base, &theirs, 2);
        let found = correct(&text(&base), &edit, &held).unwrap();
        prop_assert!(found.sound);
        leads(&found.step, &shown, &host)?;
    }

    /// Whatever a host claims, the text is the host's.
    #[test]
    fn wrong_labels_do_no_harm_to_the_text(
        start in string(0..12), mine in edits(5), theirs in edits(5), wrong in any::<[u8; 8]>(),
    ) {
        let answer = Answer::new(&start, &mine, &theirs, &[]);
        let report = answer.report(|own| Some(u32::from(wrong[own as usize % 8] % 12)));
        let found = correct(&text(&answer.base), &answer.edit, &report).unwrap();
        prop_assert_eq!(
            text(&answer.shown).changed(&found.step).unwrap().to_string(),
            text(&answer.host).to_string()
        );
        let none = correct(&text(&answer.base), &answer.edit, &answer.report(|_| None)).unwrap();
        prop_assert!(none.sound);
        prop_assert_eq!(
            text(&answer.shown).changed(&none.step).unwrap().to_string(),
            text(&answer.host).to_string()
        );
    }

    #[test]
    fn a_snapshot_replaces_the_middle(
        start in string(0..12), mine in edits(4), theirs in edits(4), labels in any::<bool>(),
    ) {
        let answer = Answer::new(&start, &mine, &theirs, &[]);
        let own: Vec<_> = answer.shown.iter().filter(|char| char.0 == 1).collect();
        let mut runs: Vec<OwnRun> = Vec::new();
        for (at, char) in (0..).zip(&answer.host) {
            let place = own.iter().position(|own| *own == char).filter(|_| labels);
            if let Some(place) = place {
                runs.push(OwnRun { at: Pos(at), own: place as u32, len: 1 });
            }
        }
        let (old, new) = (text(&answer.base), text(&answer.host));
        let report = replaced_middle(&old, &new, &runs).unwrap();
        prop_assert_eq!(old.changed(&report).unwrap(), new.clone());
        prop_assert!(report.hunks().len() <= 1);
        if !labels {
            // Nothing is left that both texts begin or end with.
            if let Some(hunk) = report.hunks().next() {
                let from = hunk.at.0 as usize;
                let gone = &answer.base[from..from + hunk.deleted as usize];
                let come: Vec<_> = hunk.inserted.chars().collect();
                if let (Some(gone), Some(come)) = (gone.first(), come.first()) {
                    prop_assert_ne!(gone.2, *come);
                }
                if let (Some(gone), Some(come)) = (gone.last(), come.last()) {
                    prop_assert_ne!(gone.2, *come);
                }
            }
        }
        // Every part of the edit that the snapshot names is kept on screen.
        let found = correct(&old, &answer.edit, &report).unwrap();
        prop_assert!(found.sound);
        prop_assert_eq!(text(&answer.shown).changed(&found.step).unwrap(), new);
        let origins = origins(&found.step);
        for run in runs {
            let from = origins[run.at.0 as usize];
            prop_assert!(from.is_some_and(|at| answer.shown[at as usize].0 == 1));
        }
    }
}

fn splice(at: u32, len: u32, text: &str) -> Splice {
    Splice {
        at: Pos(at),
        len,
        text: text.into(),
    }
}

fn change(len: u32, splices: &[Splice]) -> Changes {
    Changes::from_splices(len, splices).unwrap()
}

#[test]
fn queued_text_goes_first_in_a_shared_gap() {
    let queued = change(2, &[splice(1, 0, "X")]);
    let step = change(2, &[splice(1, 0, "Y")]);
    let over = rebase(&queued, &step).unwrap();
    assert_eq!(over.queued.splices(), [splice(1, 0, "X")]);
    assert_eq!(over.step.splices(), [splice(2, 0, "Y")]);
}

/// As the ledger places a replacement (S2 §2.2: `bc → Z` in `LXbcYR` gives
/// `LXZYR`).
#[test]
fn a_queued_replacement_keeps_its_place() {
    let queued = change(4, &[splice(1, 2, "Z")]);
    let step = change(4, &[splice(1, 0, "X"), splice(3, 0, "Y")]);
    let over = rebase(&queued, &step).unwrap();
    assert_eq!(over.queued.splices(), [splice(2, 2, "Z")]);
    assert_eq!(over.step.splices(), [splice(1, 0, "X"), splice(2, 0, "Y")]);
}

#[test]
fn text_inside_a_queued_deletion_survives() {
    let queued = change(6, &[splice(1, 4, "Z")]);
    let step = change(6, &[splice(3, 0, "数")]);
    let over = rebase(&queued, &step).unwrap();
    assert_eq!(over.queued.splices(), [splice(1, 2, "Z"), splice(4, 2, "")]);
}

#[test]
fn a_caret_behind_a_replaced_word_stays_behind_it() {
    let step = change(5, &[splice(0, 5, "goodbye")]);
    assert_eq!(step.map(Pos(5), Role::Caret), Pos(7));
    assert_eq!(step.map(Pos(2), Role::Caret), Pos(0));
    assert_eq!(step.map(Pos(5), Role::End), Pos(0));
    // Behind an insertion only: before it.
    let step = change(5, &[splice(5, 0, "!")]);
    assert_eq!(step.map(Pos(5), Role::Caret), Pos(5));
}

#[test]
fn a_position_inside_a_cluster_moves_out_of_it() {
    // Someone puts an accent on the letter that the user has just typed.
    let step = change(2, &[splice(1, 0, "\u{301}")]);
    let after = Text::try_from("ex").unwrap().changed(&step).unwrap();
    let carried = |anchor, head| {
        let old = Selection {
            anchor: Pos(anchor),
            head: Pos(head),
        };
        let new = old.carried(&step, &after);
        (new.anchor.0, new.head.0)
    };
    assert_eq!(carried(1, 1), (2, 2));
    assert_eq!(carried(0, 1), (0, 2));
    assert_eq!(carried(1, 0), (2, 0));
    // The accent is outside, but half a cluster cannot be selected.
    assert_eq!(carried(1, 2), (2, 3));
}

#[test]
fn an_emptied_selection_selects_nothing() {
    // What is left around it becomes one cluster.
    let step = change(3, &[splice(1, 1, "")]);
    let after = Text::try_from("\rb\n").unwrap().changed(&step).unwrap();
    let selected = Selection {
        anchor: Pos(1),
        head: Pos(2),
    };
    assert_eq!(selected.carried(&step, &after), Selection::caret(Pos(2)));
}

#[test]
fn a_host_that_reorders_is_followed() {
    let base = Text::try_from("ab").unwrap();
    let edit = change(2, &[splice(1, 0, "X")]);
    let mut report = Builder::new(2);
    report.insert(Pos(2), "X", Some(0)).unwrap();
    let found = correct(&base, &edit, &report.finish().unwrap()).unwrap();
    assert!(!found.sound);
    assert_eq!(found.step.splices(), [splice(1, 1, ""), splice(3, 0, "X")]);
}

#[test]
fn what_does_not_fit_is_refused() {
    let short = |found| ChangeError::WrongLength { expected: 3, found };
    let one = change(3, &[splice(1, 1, "数数")]);
    let other = change(4, &[]);
    assert_eq!(one.len_after(), 4);
    assert_eq!(one.then(&one), Err(short(4)));
    assert_eq!(rebase(&one, &other), Err(short(4)));
    let text = Text::try_from("abcd").unwrap();
    assert_eq!(text.changed(&one), Err(short(4)));
    assert_eq!(correct(&text, &one, &other), Err(short(4)));
    let mut same = text.clone();
    assert!(same.apply(&one).is_err());
    assert_eq!(same, text);

    let splices = |list: &[Splice]| Changes::from_splices(3, list);
    let far = Err(ChangeError::OutOfRange);
    assert_eq!(splices(&[splice(3, 1, "")]), far);
    assert_eq!(splices(&[splice(4, 0, "x")]), far);
    assert_eq!(splices(&[splice(1, u32::MAX, "")]), far);
    let mixed = [splice(1, 2, ""), splice(2, 0, "x")];
    assert_eq!(splices(&mixed), Err(ChangeError::OutOfOrder));

    let mut builder = Builder::new(3);
    let far = Err(ChangeError::OutOfRange);
    assert_eq!(builder.insert(Pos(4), "x", None), far);
    assert_eq!(builder.delete(Pos(2), 2), far);
    assert!(builder.finish().unwrap().is_identity());

    let run = |at, len| OwnRun {
        at: Pos(at),
        own: 0,
        len,
    };
    let middle = |runs: &[OwnRun]| replaced_middle(&text, &text, runs);
    assert_eq!(middle(&[run(4, 1)]), Err(ChangeError::OutOfRange));
    let mixed = [run(2, 2), run(3, 1)];
    assert_eq!(middle(&mixed), Err(ChangeError::OutOfOrder));
}
