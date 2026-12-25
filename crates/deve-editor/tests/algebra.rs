//! Changes against a plain model, in which a text is a list of characters that
//! each have an identity.

use deve_editor::{
    Builder, ChangeError, Changes, Confirmed, First, Hunk, Name, NameRun, Names, Pos, Role, RunId,
    Selection, Splice, Text, rebase,
};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::collections::{BTreeMap, BTreeSet};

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

/// Applies edits one after another, to the list and as a host's report.
fn reported(before: &[Char], edits: &Edits, maker: u8) -> (Vec<Char>, Changes) {
    let mut chars = before.to_vec();
    let mut builder = Builder::new(before.len() as u32);
    let mut number = 0;
    for (share, deleted, inserted) in edits {
        let at = usize::from(*share) * (chars.len() + 1) / 65536;
        let end = (at + usize::from(*deleted)).min(chars.len());
        let new: Vec<Char> = inserted
            .chars()
            .zip(number + 1..)
            .map(|(c, number)| (maker, number, c))
            .collect();
        builder
            .delete(Pos(at as u32), (end - at) as u32)
            .and_then(|()| builder.insert(Pos(at as u32), inserted, name((maker, number + 1, ' '))))
            .unwrap();
        number += new.len() as u32;
        chars.splice(at..end, new);
    }
    (chars, builder.finish().unwrap())
}

/// The same edits as someone types them, without names.
fn edited(before: &[Char], edits: &Edits, maker: u8) -> (Vec<Char>, Changes) {
    let (chars, changes) = reported(before, edits, maker);
    (chars, change(before.len() as u32, &changes.splices()))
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
fn both(before: &[Char], queued: &Changes, step: &Changes, first: First) -> Vec<(char, bool)> {
    let mut items = Vec::new();
    let mut gone = vec![false; before.len()];
    for (changes, mine) in [(queued, true), (step, false)] {
        for hunk in changes.hunks() {
            let (at, end) = (hunk.at.0, hunk.at.0 + hunk.deleted);
            gone[at as usize..end as usize].fill(true);
            // In one gap: what replaces the stretch before it, then queued
            // text, then a plain insertion, then what replaces the stretch
            // behind it, then the next character. Queued text that the step
            // comes before has no place in a stretch that the step deletes.
            let ends = |hunk: Hunk| hunk.at.0 + hunk.deleted;
            let lost = step
                .hunks()
                .find(|hunk| hunk.at.0 <= at && at < ends(*hunk));
            let key = match (mine, at < end) {
                (false, true) => (end, 0),
                (true, false) if first == First::Queued => (at, 1),
                (false, false) => (at, 2),
                (true, _) if first == First::Queued => (at, 3),
                (true, _) => lost.map_or((at, 3), |hunk| (ends(hunk), 1)),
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
        start in string(0..12), mine in edits(6), theirs in edits(6), draft in any::<bool>(),
    ) {
        let before = first(&start);
        let (shown, queued) = edited(&before, &mine, 1);
        let (host, step) = edited(&before, &theirs, 2);
        let who = if draft { First::Step } else { First::Queued };
        let over = rebase(&queued, &step, who).unwrap();
        let joined = step.then(&over.queued).unwrap();
        prop_assert_eq!(&joined, &queued.then(&over.step).unwrap());

        let expected = both(&before, &queued, &step, who);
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
        let over = rebase(&queued, &step, First::Queued).unwrap();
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

/// A character in the one order that a list CRDT gives, with who hides it.
#[derive(Clone, Copy, Debug)]
struct Item {
    char: Char,
    /// The edit deletes it.
    by_me: bool,
    /// Someone else does.
    by_others: bool,
}

/// All characters that ever were, in that order.
#[derive(Clone, Debug)]
struct Order {
    items: Vec<Item>,
    /// Whether the edit is in the host's text.
    committed: bool,
}

impl Order {
    fn visible(&self, item: &Item) -> bool {
        let mine = match (item.char.0, item.by_me) {
            (1, deleted) => self.committed && !deleted,
            (_, deleted) => !(self.committed && deleted),
        };
        mine && !item.by_others
    }

    fn chars(&self) -> Vec<Char> {
        let shown = self.items.iter().filter(|item| self.visible(item));
        shown.map(|item| item.char).collect()
    }

    /// Where the visible character `index` is among all.
    fn place(&self, index: usize) -> usize {
        let mut visible = (0..self.items.len()).filter(|at| self.visible(&self.items[*at]));
        visible.nth(index).unwrap()
    }

    /// The same edits as in [`edited`]. The numbers begin behind `number`.
    fn edit(&mut self, edits: &Edits, maker: u8, mut number: u32) {
        for (share, deleted, inserted) in edits {
            let len = self.chars().len();
            let at = usize::from(*share) * (len + 1) / 65536;
            for _ in at..(at + usize::from(*deleted)).min(len) {
                let place = self.place(at);
                let item = &mut self.items[place];
                if maker == 1 {
                    item.by_me = true;
                } else {
                    item.by_others = true;
                }
            }
            let place = at.checked_sub(1).map_or(0, |left| self.place(left) + 1);
            let new = inserted.chars().map(|c| {
                number += 1;
                Item {
                    char: (maker, number, c),
                    by_me: false,
                    by_others: false,
                }
            });
            self.items.splice(place..place, new);
        }
    }

    /// Takes back what others deleted.
    fn restore(&mut self, picks: &[u8]) {
        for pick in picks {
            let mut hidden = self.items.iter_mut().filter(|item| item.by_others);
            if let Some(item) = hidden.nth(usize::from(*pick)) {
                item.by_others = false;
            }
        }
    }

    /// What a host reports from this state to a later one.
    fn report(&self, later: &Order, name: impl Fn(Char) -> Name) -> Changes {
        let before: BTreeSet<_> = self.chars().into_iter().collect();
        let after: BTreeSet<_> = later.chars().into_iter().collect();
        let mut report = Builder::new(before.len() as u32);
        let mut at = 0;
        for item in &later.items {
            let char = item.char;
            match (before.contains(&char), after.contains(&char)) {
                (true, true) => at += 1,
                (true, false) => report.delete(Pos(at), 1).unwrap(),
                (false, true) => {
                    let value = char.2.to_string();
                    report.insert(Pos(at), &value, name(char)).unwrap();
                    at += 1;
                }
                (false, false) => {}
            }
        }
        report.finish().unwrap()
    }
}

/// The host's name for a character.
fn name(char: Char) -> Name {
    Name {
        run: RunId([char.0; 32]),
        offset: char.1,
    }
}

fn runs(chars: &[Char], name: impl Fn(Char) -> Name) -> Vec<NameRun> {
    let runs = chars.iter().map(|char| NameRun::new(name(*char), 1));
    runs.collect::<Result<_, _>>().unwrap()
}

/// What other people do while the edit is on its way, and after it.
#[derive(Clone, Debug)]
struct Others {
    before: Edits,
    restored: Vec<u8>,
    after: Edits,
    restored_later: Vec<u8>,
}

fn others() -> impl Strategy<Value = Others> {
    let picks = || prop::collection::vec(0..6u8, 0..4);
    (edits(4), picks(), edits(4), picks()).prop_map(|all| Others {
        before: all.0,
        restored: all.1,
        after: all.2,
        restored_later: all.3,
    })
}

/// An edit that the editor shows, and the host's texts from the one it was
/// made on to one that has it.
#[derive(Debug)]
struct Answer {
    base: Vec<Char>,
    shown: Vec<Char>,
    edit: Changes,
    states: Vec<Order>,
}

impl Answer {
    fn new(start: &str, mine: &Edits, others: &Others) -> Self {
        let base = first(start);
        let (shown, edit) = edited(&base, mine, 1);
        let items = base.iter().map(|char| Item {
            char: *char,
            by_me: false,
            by_others: false,
        });
        let mut order = Order {
            items: items.collect(),
            committed: true,
        };
        order.edit(mine, 1, 0);
        assert_eq!(order.chars(), shown);
        order.committed = false;
        assert_eq!(order.chars(), base);
        let mut states = vec![order.clone()];
        let mut done = |order: &Order| states.push(order.clone());
        order.edit(&others.before, 2, 0);
        done(&order);
        order.restore(&others.restored);
        done(&order);
        order.committed = true;
        done(&order);
        order.edit(&others.after, 3, 0);
        done(&order);
        order.restore(&others.restored_later);
        done(&order);
        Self {
            base,
            shown,
            edit,
            states,
        }
    }

    fn host(&self) -> Vec<Char> {
        self.states.last().unwrap().chars()
    }

    /// All reports up to the last state, as one change. Every state knows of
    /// all characters that the last one does.
    fn report(&self, name: impl Fn(Char) -> Name + Copy) -> Changes {
        let last = self.states.last().unwrap();
        let mut all = Changes::identity(self.base.len() as u32);
        let mut from = &self.states[0];
        for to in &self.states[1..] {
            let all_items = Order {
                items: last
                    .items
                    .iter()
                    .map(|item| {
                        let known = to.items.iter().find(|known| known.char == item.char);
                        known.copied().unwrap_or(Item {
                            by_others: true,
                            ..*item
                        })
                    })
                    .collect(),
                committed: to.committed,
            };
            all = all.then(&from.report(&all_items, name)).unwrap();
            from = to;
        }
        all
    }

    /// The names of the text that the edit inserts.
    fn inserted(&self, name: impl Fn(Char) -> Name) -> Vec<NameRun> {
        let mine = self.shown.iter().filter(|char| char.0 == 1);
        runs(&mine.copied().collect::<Vec<_>>(), name)
    }

    /// The editor takes the report in, and has the host's text and names.
    fn take(&self, report: &Changes) -> Result<Changes, TestCaseError> {
        let mut confirmed = confirmed(&self.base, name).unwrap();
        let step = confirmed.take(&self.edit, &self.inserted(name), report);
        let host = self.host();
        prop_assert_eq!(confirmed.text(), &text(&host));
        prop_assert!(flat(confirmed.names()).eq(host.iter().map(|char| name(*char))));
        Ok(step.unwrap())
    }
}

/// A host's text, if no two of its characters have one name.
fn confirmed(chars: &[Char], name: impl Fn(Char) -> Name) -> Result<Confirmed, ChangeError> {
    Confirmed::new(text(chars), Names::new(runs(chars, name))?)
}

fn flat(names: &Names) -> impl Iterator<Item = Name> + '_ {
    let name = |run: NameRun, n| Name {
        offset: run.first().offset + n,
        ..run.first()
    };
    let runs = names.runs();
    runs.flat_map(move |run| (0..run.len()).map(move |n| name(run, n)))
}

/// Mistakes in a host's names: the first character gets the name of the second,
/// or a new one, in all texts or only in later ones.
type Mistakes = Vec<(u8, Option<u8>, bool)>;

/// Whether a text can follow another one: no name is twice in either, and what
/// has one name in both has one letter and one order.
fn fits(old: &[(Name, char)], new: &[(Name, char)]) -> bool {
    let once = |all: &[(Name, char)]| {
        let names: BTreeSet<_> = all.iter().map(|char| char.0).collect();
        names.len() == all.len()
    };
    let in_both = |one: &[(Name, char)], other: &[(Name, char)]| -> Vec<(Name, char)> {
        let there = |char: &&(Name, char)| other.iter().any(|other| other.0 == char.0);
        one.iter().filter(there).copied().collect()
    };
    once(old) && once(new) && in_both(old, new) == in_both(new, old)
}

proptest! {
    #![proptest_config(config(3000, 0x6a_e0_02))]

    /// Also what was deleted and came back while it was held.
    #[test]
    fn an_answer_moves_nothing(
        start in string(0..12), mine in edits(5), others in others(),
    ) {
        let answer = Answer::new(&start, &mine, &others);
        let step = answer.take(&answer.report(name))?;
        leads(&step, &answer.shown, &answer.host())?;
    }

    #[test]
    fn a_snapshot_is_a_report(
        start in string(0..12), mine in edits(4), others in others(),
    ) {
        let answer = Answer::new(&start, &mine, &others);
        let host = answer.host();
        let snapshot = confirmed(&host, name).unwrap();
        let snapshot = Changes::replace_all(answer.base.len() as u32, &snapshot).unwrap();
        leads(&answer.take(&snapshot)?, &answer.shown, &host)?;
    }

    #[test]
    fn a_refusal_takes_only_the_edit_back(
        start in string(0..12), mine in edits(5), theirs in edits(5),
    ) {
        let base = first(&start);
        let (shown, edit) = edited(&base, &mine, 1);
        let (host, held) = reported(&base, &theirs, 2);
        let back = edit.inverse(&text(&base)).unwrap();
        prop_assert_eq!(text(&shown).changed(&back).unwrap(), text(&base));
        // Nothing of the edit is in the way, so the step is the host's report.
        let mut confirmed = confirmed(&base, name).unwrap();
        let nothing = Changes::identity(base.len() as u32);
        prop_assert_eq!(&confirmed.correct(&held).unwrap(), &held);
        prop_assert_eq!(&confirmed.take(&nothing, &[], &held).unwrap(), &held);
        prop_assert_eq!(confirmed.text(), &text(&host));
    }

    /// What a host says is taken as it is, or refused and forgotten. It is
    /// refused exactly if its names contradict each other.
    #[test]
    fn names_that_contradict_are_refused(
        start in string(0..12), mine in edits(5), others in others(),
        mistakes in prop::collection::vec(any::<(u8, Option<u8>, bool)>(), 0..3),
    ) {
        let mistakes: Mistakes = mistakes;
        let answer = Answer::new(&start, &mine, &others);
        let all: Vec<Char> = answer.states.last().unwrap().items.iter().map(|i| i.char).collect();
        let (mut before, mut later) = (BTreeMap::new(), BTreeMap::new());
        for (new, (who, whose, only_later)) in (0..).zip(mistakes) {
            let pick = |draw: u8| all.get(usize::from(draw).checked_rem(all.len())?).copied();
            let Some(who) = pick(who) else { continue };
            let wrong = whose.and_then(pick).map_or(name((9, new, ' ')), name);
            later.insert(who, wrong);
            if !only_later {
                before.insert(who, wrong);
            }
        }
        let before = |char| before.get(&char).copied().unwrap_or(name(char));
        let later = |char| later.get(&char).copied().unwrap_or(name(char));
        let host = answer.host();
        let named = |chars: &[Char], name: &dyn Fn(Char) -> Name| -> Vec<(Name, char)> {
            chars.iter().map(|char| (name(*char), char.2)).collect()
        };

        let (old, new) = (confirmed(&answer.base, before), confirmed(&host, later));
        prop_assert_eq!(old.is_ok(), fits(&named(&answer.base, &before), &[]));
        prop_assert_eq!(new.is_ok(), fits(&named(&host, &later), &[]));
        let Ok(old) = old else { return Ok(()) };

        // The edit's own text gets its names with the answer.
        let shown = |char: Char| if char.0 == 1 { later(char) } else { before(char) };
        let seen = named(&answer.shown, &shown);
        if let Ok(new) = new {
            let report = Changes::replace_all(answer.base.len() as u32, &new).unwrap();
            let mut taken = old.clone();
            let step = taken.take(&answer.edit, &answer.inserted(later), &report);
            let host = named(&host, &later);
            prop_assert_eq!(step.is_ok(), fits(&seen, &host), "{:?}", step);
            if let Ok(step) = step {
                prop_assert_eq!(taken.text(), new.text());
                prop_assert!(flat(taken.names()).eq(flat(new.names())));
                for (char, origin) in host.iter().zip(origins(&step)) {
                    let kept = origin.map(|at| seen[at as usize]);
                    prop_assert_eq!(kept, seen.contains(char).then_some(*char));
                }
            } else {
                prop_assert_eq!(taken.text(), old.text());
                prop_assert!(flat(taken.names()).eq(flat(old.names())));
            }
        }

        // A report of what changed does not touch everything, so it can miss a
        // mistake. But what it keeps has one name, and the text is the host's.
        let mut taken = old.clone();
        let step = taken.take(&answer.edit, &answer.inserted(later), &answer.report(later));
        if let Ok(step) = step {
            prop_assert_eq!(taken.text(), &text(&host));
            for ((char, name), origin) in host.iter().zip(flat(taken.names())).zip(origins(&step)) {
                let kept = origin.map(|at| seen[at as usize]);
                prop_assert!(kept.is_none_or(|kept| kept == (name, char.2)));
            }
        } else {
            prop_assert_eq!(taken.text(), old.text());
        }
    }
}

proptest! {
    #![proptest_config(config(200, 0x6a_e0_05))]

    /// Enough runs for many chunks, and edits that join and split them.
    #[test]
    fn names_follow_a_long_text(
        start in 0..600u32, list in prop::collection::vec(
            prop::collection::vec((any::<u16>(), 0..200u32, 0..150u32, any::<bool>()), 1..4),
            1..8,
        ),
    ) {
        let one = |maker: u8, number: u32| (maker, number * 2, 'a');
        let mut chars: Vec<Char> = (0..start).map(|number| one(0, number)).collect();
        let mut long = confirmed(&chars, name).unwrap();
        let mut maker = 0;
        for edits in list {
            let mut report = Builder::new(chars.len() as u32);
            for (share, deleted, inserted, loose) in edits {
                maker += 1;
                let at = usize::from(share) * (chars.len() + 1) / 65536;
                let end = (at + deleted as usize).min(chars.len());
                report.delete(Pos(at as u32), (end - at) as u32).unwrap();
                let new = (0..inserted).map(|number| match loose {
                    true => one(maker, number),
                    false => (maker, number + 1, 'a'),
                });
                let new: Vec<Char> = new.collect();
                for char in new.iter().rev() {
                    report.insert(Pos(at as u32), "a", name(*char)).unwrap();
                }
                chars.splice(at..end, new);
            }
            let nothing = Changes::identity(long.text().len());
            long.take(&nothing, &[], &report.finish().unwrap()).unwrap();
            prop_assert_eq!(long.names().len() as usize, chars.len());
            prop_assert!(flat(long.names()).eq(chars.iter().map(|char| name(*char))));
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
    let over = rebase(&queued, &step, First::Queued).unwrap();
    assert_eq!(over.queued.splices(), [splice(1, 0, "X")]);
    assert_eq!(over.step.splices(), [splice(2, 0, "Y")]);
}

/// What was typed behind text that comes in only now.
#[test]
fn a_draft_goes_behind_its_own_text() {
    let rest = change(0, &[splice(0, 0, "lo")]);
    let late = change(0, &[splice(0, 0, "hel")]);
    let over = rebase(&rest, &late, First::Step).unwrap();
    assert_eq!(over.queued.splices(), [splice(3, 0, "lo")]);
}

/// As the ledger places a replacement (S2 §2.2: `bc → Z` in `LXbcYR` gives
/// `LXZYR`).
#[test]
fn a_queued_replacement_keeps_its_place() {
    let queued = change(4, &[splice(1, 2, "Z")]);
    let step = change(4, &[splice(1, 0, "X"), splice(3, 0, "Y")]);
    let over = rebase(&queued, &step, First::Queued).unwrap();
    assert_eq!(over.queued.splices(), [splice(2, 2, "Z")]);
    assert_eq!(over.step.splices(), [splice(1, 0, "X"), splice(2, 0, "Y")]);
}

#[test]
fn text_inside_a_queued_deletion_survives() {
    let queued = change(6, &[splice(1, 4, "Z")]);
    let step = change(6, &[splice(3, 0, "数")]);
    let over = rebase(&queued, &step, First::Queued).unwrap();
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

/// Someone's characters, by maker and number.
fn known(chars: &[Char]) -> Confirmed {
    confirmed(chars, name).unwrap()
}

/// One insertion that the host reports.
fn comes(len: u32, at: u32, text: &str, name: Name) -> Changes {
    let mut report = Builder::new(len);
    report.insert(Pos(at), text, name).unwrap();
    report.finish().unwrap()
}

const A: Char = (0, 0, 'a');
const X: Char = (1, 0, 'x');

/// The text of the edit comes before the `a`, and was typed behind it.
#[test]
fn a_character_that_moved_is_refused() {
    let edit = change(1, &[splice(1, 0, "x")]);
    let mut host = known(&[A]);
    let moved = host.take(&edit, &runs(&[X], name), &comes(1, 0, "x", name(X)));
    assert_eq!(moved, Err(ChangeError::NameMoved));
    assert_eq!(host.text().to_string(), "a");
}

#[test]
fn a_name_has_one_letter() {
    let edit = change(1, &[splice(1, 0, "x")]);
    let other = known(&[A]).take(&edit, &runs(&[X], name), &comes(1, 1, "y", name(X)));
    assert_eq!(other, Err(ChangeError::NameMoved));
}

/// Two characters `a` with one name, and one of them is someone else's.
#[test]
fn a_name_is_there_once() {
    let twice = confirmed(&[A, A], name);
    assert_eq!(twice.unwrap_err(), ChangeError::NameTwice);
    // The host has kept the name it had, and gives it once more beside it.
    let nothing = Changes::identity(1);
    let mut report = Builder::new(1);
    report.delete(Pos(0), 1).unwrap();
    report.insert(Pos(0), "a", name(A)).unwrap();
    report.insert(Pos(0), "a", name(A)).unwrap();
    let report = report.finish().unwrap();
    assert_eq!(
        known(&[A]).take(&nothing, &[], &report),
        Err(ChangeError::NameTwice)
    );
    // Where the report does not touch the first one, it is not found. Nothing
    // is compared with it. The next snapshot finds it.
    let mut host = known(&[A, X]);
    let nothing = Changes::identity(2);
    host.take(&nothing, &[], &comes(2, 2, "a", name(A)))
        .unwrap();
    let snapshot = Changes::replace_all(3, &known(&[A, X])).unwrap();
    let nothing = Changes::identity(3);
    assert_eq!(
        host.take(&nothing, &[], &snapshot),
        Err(ChangeError::NameTwice)
    );
    assert_eq!(host.text().to_string(), "axa");
}

/// The limit of what can be found: a host that gives a character another name
/// says that it went and an equal one came.
#[test]
fn another_name_is_another_character() {
    let other: Char = (2, 0, 'a');
    let snapshot = Changes::replace_all(1, &known(&[other])).unwrap();
    assert!(!snapshot.is_identity());
    assert_eq!(known(&[A]).correct(&snapshot), Ok(snapshot.clone()));
    let same = Changes::replace_all(1, &known(&[A])).unwrap();
    assert!(known(&[A]).correct(&same).unwrap().is_identity());
}

#[test]
fn every_character_has_a_name() {
    let edit = change(1, &[splice(1, 0, "x")]);
    let nothing = Changes::identity(1);
    let mut host = known(&[A]);
    assert_eq!(host.take(&nothing, &[], &edit), Err(ChangeError::NoName));
    // An answer names all of its text, and no more.
    let report = comes(1, 1, "x", name(X));
    let found = |found| Err(ChangeError::WrongLength { expected: 1, found });
    assert_eq!(host.take(&edit, &[], &report), found(0));
    let two = runs(&[X, (1, 1, 'y')], name);
    assert_eq!(host.take(&edit, &two, &report), found(2));
    assert_eq!(host.text().to_string(), "a");
}

#[test]
fn a_run_of_names_ends_with_the_numbers() {
    let last = |back| name((1, u32::MAX - back, ' '));
    assert_eq!(NameRun::new(last(1), 2), Err(ChangeError::BadName));
    let mut report = Builder::new(0);
    assert_eq!(
        report.insert(Pos(0), "xy", last(1)),
        Err(ChangeError::BadName)
    );
    report.insert(Pos(0), "x", last(1)).unwrap();
}

/// Both replace the same word. The queued text has no place of its own any
/// more, and goes first like any queued insertion.
#[test]
fn two_replacements_of_one_word() {
    let (queued, step) = (
        change(1, &[splice(0, 1, "Q")]),
        change(1, &[splice(0, 1, "R")]),
    );
    let over = rebase(&queued, &step, First::Queued).unwrap();
    assert_eq!(over.queued.splices(), [splice(0, 0, "Q")]);
}

/// So text that someone puts between them stands before or behind the whole.
#[test]
fn replacements_that_touch_are_one() {
    let touching = change(2, &[splice(0, 1, "x"), splice(1, 1, "y")]);
    assert_eq!(touching.splices(), [splice(0, 2, "xy")]);
}

#[test]
fn what_does_not_fit_is_refused() {
    let short = |found| ChangeError::WrongLength { expected: 3, found };
    let one = change(3, &[splice(1, 1, "数数")]);
    let other = change(4, &[]);
    assert_eq!(one.len_after(), 4);
    assert_eq!(one.then(&one), Err(short(4)));
    assert_eq!(rebase(&one, &other, First::Queued), Err(short(4)));
    let text = Text::try_from("abcd").unwrap();
    assert_eq!(text.changed(&one), Err(short(4)));
    assert_eq!(one.inverse(&text), Err(short(4)));
    let chars = first("abcd");
    let mut host = known(&chars);
    let names = runs(&chars[..2], name);
    assert_eq!(host.take(&one, &names, &other), Err(short(4)));
    assert_eq!(host.take(&other, &[], &one), Err(short(4)));
    assert_eq!(host.correct(&one), Err(short(4)));
    assert_eq!(host.text(), &text);
    let names = Names::new(runs(&chars[..3], name)).unwrap();
    assert!(Confirmed::new(text.clone(), names).is_err());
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
    assert_eq!(builder.insert(Pos(4), "x", name(X)), far);
    assert_eq!(builder.delete(Pos(2), 2), far);
    assert!(builder.finish().unwrap().is_identity());
}
