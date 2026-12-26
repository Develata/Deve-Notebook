use super::*;
use crate::diff::lines::Budget;
use deve_ledger::store::codec::Run;
use deve_model::OpId;
use serde_json::Value;

struct Example {
    seq: Vec<(u32, char, u32)>,
    count: usize,
    older_reads: usize,
}

impl Example {
    fn text(&self, i: usize) -> Text {
        let mut value = String::new();
        let mut ids = vec![];
        for &(offset, c, mask) in &self.seq {
            if mask & (1 << i) != 0 {
                value.push(c);
                ids.push(Run {
                    op: OpId::from_u64(1),
                    offset,
                    len: 1,
                });
            }
        }
        Text::new(value, ids).unwrap()
    }

    fn decide(
        &mut self,
        held: &[Source],
        draft: &str,
        trace: usize,
        cut: bool,
        known: Option<Known>,
        budget: Budget,
    ) -> Decision {
        let (last, main) = (self.text(0), self.text(held.len()));
        let exact_older = (1..held.len()).any(|i| self.text(i).value == draft);
        Save {
            last: &last,
            main: &main,
            held,
            draft,
            cut,
            known,
            exact_older,
        }
        .choose(self, trace, budget)
        .unwrap()
    }
}

#[test]
fn a_concurrent_insertion_breaks_a_returning_run() {
    // Previous held text ...q...AAA..BBB, N ...q..., MAIN ...X...
    // The save inserts A before q and B after q. The merge is A X B,
    // so the 24-byte piece from the previous text did not return.
    let mut seq: Vec<_> = "start".chars().map(|c| (c, 7)).collect();
    seq.extend([('X', 4), ('q', 3)]);
    seq.extend("rest".chars().map(|c| (c, 7)));
    let a = "A".repeat(12);
    let b = "B".repeat(12);
    seq.extend(a.chars().chain(b.chars()).map(|c| (c, 2)));
    let mut ex = Example {
        seq: seq
            .into_iter()
            .enumerate()
            .map(|(i, (c, m))| (i as u32, c, m))
            .collect(),
        count: 2,
        older_reads: 0,
    };
    for present in [true, false] {
        ex.seq[5].2 = if present { 4 } else { 0 };
        let Decision::Edit { marks, .. } = ex.decide(
            &[Source::Publish; 2],
            &format!("start{a}q{b}rest"),
            24,
            false,
            None,
            Budget::default(),
        ) else {
            panic!()
        };
        assert_eq!(
            marks.iter().any(|m| m.kind == Kind::TakenBack),
            !present,
            "{marks:?}"
        );
    }
}

#[test]
fn what_the_merge_loses_has_a_mark_too() {
    // N = ax…xb, MAIN = ab. E keeps 24 x but deletes b. MAIN already
    // removed the 24 x, so none of this piece survives the merge.
    let mut seq = vec![(0, 'a', 7)];
    seq.extend((1..=24).map(|i| (i, 'x', 1)));
    seq.push((25, 'b', 5));
    let mut ex = Example {
        seq,
        count: 2,
        older_reads: 0,
    };
    let e = format!("a{}", "x".repeat(24));
    let Decision::Edit { marks, .. } = ex.decide(
        &[Source::Publish; 2],
        &e,
        24,
        false,
        None,
        Budget::default(),
    ) else {
        panic!()
    };
    assert!(marks.contains(&Mark {
        kind: Kind::TakenBack,
        at: 0,
        start: 1,
        end: 26
    }));
}

impl History for Example {
    fn pieces(&mut self, newer: usize) -> Result<Vec<Piece>, Error> {
        let other = if newer + 1 == self.count {
            self.count + 1
        } else {
            newer + 1
        };
        Ok(self.text(newer).news(&self.text(other)))
    }
    fn older(&mut self, at: usize) -> Result<Text, Error> {
        self.older_reads += 1;
        Ok(self.text(at))
    }
    fn since(&mut self, at: usize) -> Result<Vec<DiffRun>, Error> {
        Ok(self
            .seq
            .iter()
            .filter_map(|&(_, _, mask)| {
                match (mask & (1 << at) != 0, mask & (1 << self.count) != 0) {
                    (true, true) => Some(DiffRun::Same { len: 1 }),
                    (true, false) => Some(DiffRun::Lost {
                        first: None,
                        len: 1,
                    }),
                    (false, true) => Some(DiffRun::New { len: 1 }),
                    _ => None,
                }
            })
            .collect())
    }
}

fn reason(r: Reason) -> &'static str {
    match r {
        Reason::NoSingleBase => "no single base",
        Reason::Conflict => "conflict",
        Reason::AmbiguousSlide => "ambiguous",
        Reason::StandsTwice => "stands twice",
        Reason::OldVersionUnknown => "old version unknown",
        Reason::TooMuchWork => "too much work",
        _ => panic!("{r:?}"),
    }
}

#[test]
fn bases_vs_model() {
    type Vector = (usize, Vec<bool>, Vec<(u32, char, u32)>, String, Value);
    let count = crate::folder_oracle::vectors("bases", |line| {
        let (trace, who, seq, draft, want): Vector = serde_json::from_str(line).unwrap();
        let held = who
            .iter()
            .map(|&s| if s { Source::Save } else { Source::Publish })
            .collect::<Vec<_>>();
        let mut ex = Example {
            seq,
            count: held.len(),
            older_reads: 0,
        };
        let got = match ex.decide(&held, &draft, trace, false, None, Budget::default()) {
            Decision::Known(_) => Value::from("known"),
            Decision::Ask(r, script) => {
                assert!(script.len() > 0);
                Value::from(reason(r))
            }
            Decision::Edit { at, script, marks } => {
                let edits = script
                    .inserted(&draft)
                    .map(|(h, _, text)| (h.pos, h.del, text))
                    .collect::<Vec<_>>();
                let named = marks
                    .iter()
                    .filter(|m| m.kind != Kind::Overlap)
                    .map(|m| (m.at, m.start, m.end))
                    .collect::<Vec<_>>();
                serde_json::json!([at, edits, named])
            }
        };
        assert_eq!(got, want, "{}", &line[..line.floor_char_boundary(500)]);
    });
    assert!(count > 88_992);
}

fn fixture() -> Example {
    // File held "ab", then the app added X at its start. MAIN still has X.
    Example {
        seq: vec![(0, 'X', 5), (1, 'a', 7), (2, 'b', 7)],
        count: 2,
        older_reads: 0,
    }
}

#[test]
fn unknown_retained_and_already_observed() {
    let mut ex = fixture();
    let held = [Source::Publish; 2];
    let run =
        |ex: &mut Example, e: &str, known| ex.decide(&held, e, 24, false, known, Budget::default());
    assert!(matches!(
        run(&mut ex, "Xabc", None),
        Decision::Edit { at: 0, .. }
    ));
    assert_eq!(ex.older_reads, 0);
    assert!(
        matches!(run(&mut ex,"ab",None),Decision::Edit{at:0,marks,..} if marks[0].kind==Kind::TakenBack)
    );
    assert_eq!(ex.older_reads, 0);
    assert!(matches!(
        run(&mut ex, "abc", Some(Known::Candidate)),
        Decision::Known(Known::Candidate)
    ));
    assert!(matches!(
        run(&mut ex, "abc", Some(Known::Elsewhere(Frontier::root()))),
        Decision::Known(Known::Elsewhere(_))
    ));
    assert!(
        matches!(run(&mut ex,"abc",None),Decision::Edit{at:1,marks,..} if marks[0].kind==Kind::Kept)
    );
    assert!(
        matches!(ex.decide(&[Source::Save,Source::Publish],"abc",24,false,None,Budget::default()),
        Decision::Edit{at:0,marks,..} if marks[0].kind==Kind::SavedOver)
    );
}

#[test]
fn oldest_dropped_witness() {
    let mut cut = Example {
        seq: vec![(0, 'x', 3), (1, 'a', 7)],
        count: 1,
        older_reads: 0,
    };
    assert!(matches!(
        cut.decide(&[Source::Save], "ab", 24, true, None, Budget::default()),
        Decision::Ask(Reason::OldVersionUnknown, _)
    ));
}

#[test]
fn older_versions_are_still_charged() {
    let mut ex = fixture();
    let mut budget = Budget::default();
    let mut cost = Budget::default();
    lines("Xab", "abc", &mut cost, true).unwrap();
    budget.read(10_000_000 - (cost.work as usize + 1 + 1));
    assert!(matches!(
        ex.decide(&[Source::Publish; 2], "abc", 24, false, None, budget),
        Decision::Ask(Reason::TooMuchWork, _)
    ));
    assert_eq!(ex.older_reads, 1);
}

#[test]
fn twenty_four_bytes_not_characters() {
    for n in [7, 8] {
        let mut ex = fixture();
        ex.seq.splice(0..1, (0..10).map(|i| (i + 10, '文', 5)));
        let e = format!("{}ab", "文".repeat(n));
        let Decision::Edit { marks, .. } = ex.decide(
            &[Source::Publish; 2],
            &e,
            24,
            false,
            None,
            Budget::default(),
        ) else {
            panic!()
        };
        assert_eq!(marks.is_empty(), n == 8);
    }
}

#[test]
fn ordinary_large_save_does_not_spend_a_document_per_changed_word() {
    // In the older version "old" occurred at 120 separate positions.
    let mut ex = Example {
        seq: vec![],
        count: 2,
        older_reads: 0,
    };
    for i in 0..50_000 {
        if i % 415 == 0 && i / 415 < 120 {
            for c in "old".chars() {
                ex.seq.push((ex.seq.len() as u32, c, 2));
            }
            for c in "new".chars() {
                ex.seq.push((ex.seq.len() as u32, c, 5));
            }
        } else {
            ex.seq.push((
                ex.seq.len() as u32,
                if i % 80 == 79 { '\n' } else { ' ' },
                7,
            ));
        }
    }
    let draft = ex.text(0).value + "end";
    let decision = ex.decide(
        &[Source::Publish; 2],
        &draft,
        24,
        false,
        None,
        Budget::default(),
    );
    assert!(
        matches!(decision, Decision::Edit {at:0, ref marks,..} if marks.is_empty()),
        "{decision:?}"
    );
    assert_eq!(ex.older_reads, 0);
}

#[test]
fn a_read_of_n_alone_has_no_charge() {
    let mut ex = fixture();
    let mut budget = Budget::default();
    budget.read(9_999_998);
    let decision = ex.decide(&[Source::Publish; 2], "Xab ", 24, false, None, budget);
    assert!(
        matches!(decision, Decision::Edit { at: 0, .. }),
        "{decision:?}"
    );
}
