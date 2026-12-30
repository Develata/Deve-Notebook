use super::*;
use deve_ledger::store::codec::Run;
use deve_model::OpId;
use serde_json::Value;

const NORMAL: u64 = crate::diff::DiffLimits::V1.thresholds().1;

struct Example {
    seq: Vec<(u64, char, u32)>,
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
                    op: OpId::from_u64(1 + (offset >> 20)),
                    offset: (offset & ((1 << 20) - 1)) as u32,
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
        work: u64,
    ) -> Decision {
        let (last, main) = (self.text(0), self.text(held.len()));
        if let Some(known) = Known::matching(&main, &last, draft).or(known) {
            return Decision::Known(known);
        }
        let search = Comparisons::limited(&last.value, draft, work).unwrap();
        let exact_older = (1..held.len()).any(|i| self.text(i).value == draft);
        Save {
            last: &last,
            main: &main,
            held,
            draft,
            cut,
            exact_older,
        }
        .choose(self, trace, search)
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
            .map(|(i, (c, m))| (i as u64, c, m))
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
            NORMAL,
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
    let Decision::Edit { marks, .. } =
        ex.decide(&[Source::Publish; 2], &e, 24, false, None, NORMAL)
    else {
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

fn check_choice(line: &str) {
    type Vector = (usize, Vec<bool>, Vec<(u64, char, u32)>, String, u64, Value);
    let (trace, who, seq, draft, work, want): Vector = serde_json::from_str(line).unwrap();
    let held = who
        .iter()
        .map(|&s| if s { Source::Save } else { Source::Publish })
        .collect::<Vec<_>>();
    let mut ex = Example {
        seq,
        count: held.len(),
        older_reads: 0,
    };
    let got = match ex.decide(&held, &draft, trace, false, None, work) {
        Decision::Known(_) => Value::from("known"),
        Decision::Ask(r, script) => {
            assert!(script.len() > 0);
            Value::from(reason(r))
        }
        Decision::Edit {
            at,
            script,
            delta,
            marks,
        } => {
            assert_eq!(delta, ex.since(at).unwrap());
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
}

#[test]
fn bases_vs_model() {
    let count = crate::folder_oracle::vectors("bases", check_choice);
    assert!(count > 88_992);
}

#[test]
fn the_last_publish_of_both_walks_matches_the_model() {
    // The original traces, independent of which file calls a
    // particular volume needs in the scheduled walks.
    assert_eq!(crate::folder_oracle::vectors("marks", check_choice), 2);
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
fn a_saved_piece_surviving_an_older_base_is_kept() {
    // abcd -> Sabcd (save) -> SabPcd (publish). A stale buffer
    // appends W to abcd. Both later insertions survive the merge.
    let mut ex = Example {
        seq: "SabPcd"
            .chars()
            .zip([11, 15, 15, 9, 15, 15])
            .enumerate()
            .map(|(i, (ch, mask))| (i as u64, ch, mask))
            .collect(),
        count: 3,
        older_reads: 0,
    };
    let held = [Source::Publish, Source::Save, Source::Publish];
    let Decision::Edit { at, marks, .. } = ex.decide(&held, "abcdW", 24, false, None, NORMAL)
    else {
        panic!("expected a merge");
    };
    assert_eq!(at, 2);
    assert_eq!(marks.len(), 2);
    assert!(marks.iter().all(|m| m.kind == Kind::Kept), "{marks:?}");
}

#[test]
fn unknown_retained_and_already_observed() {
    let mut ex = fixture();
    let held = [Source::Publish; 2];
    let run = |ex: &mut Example, e: &str, known| ex.decide(&held, e, 24, false, known, NORMAL);
    assert!(matches!(
        run(&mut ex, "Xab", Some(Known::Candidate)),
        Decision::Known(Known::Main)
    ));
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
        matches!(ex.decide(&[Source::Save,Source::Publish],"abc",24,false,None,NORMAL),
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
        cut.decide(&[Source::Save], "ab", 24, true, None, NORMAL),
        Decision::Ask(Reason::OldVersionUnknown, _)
    ));
}

#[test]
fn twenty_four_bytes_not_characters() {
    for n in [7, 8] {
        let mut ex = fixture();
        ex.seq.splice(0..1, (0..10).map(|i| (i + 10, '文', 5)));
        let e = format!("{}ab", "文".repeat(n));
        let Decision::Edit { marks, .. } =
            ex.decide(&[Source::Publish; 2], &e, 24, false, None, NORMAL)
        else {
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
                ex.seq.push((ex.seq.len() as u64, c, 2));
            }
            for c in "new".chars() {
                ex.seq.push((ex.seq.len() as u64, c, 5));
            }
        } else {
            ex.seq.push((
                ex.seq.len() as u64,
                if i % 80 == 79 { '\n' } else { ' ' },
                7,
            ));
        }
    }
    let draft = ex.text(0).value + "end";
    let decision = ex.decide(&[Source::Publish; 2], &draft, 24, false, None, NORMAL);
    assert!(
        matches!(decision, Decision::Edit {at:0, ref marks,..} if marks.is_empty()),
        "{decision:?}"
    );
    assert_eq!(ex.older_reads, 0);
}

#[test]
fn a_read_of_n_alone_has_no_charge() {
    let mut ex = fixture();
    let decision = ex.decide(&[Source::Publish; 2], "Xab ", 24, false, None, 2);
    assert!(
        matches!(decision, Decision::Edit { at: 0, .. }),
        "{decision:?}"
    );
}

// These IDs use the model's high bits for the insertion and its
// low 20 bits for the offset. A gap in offsets is not a writer change.
fn piece_example(pieces: &[(&str, u32, u32, u32)]) -> Example {
    let mut seq = vec![];
    for &(value, op, first, mask) in pieces {
        seq.extend(
            value
                .chars()
                .enumerate()
                .map(|(i, c)| (u64::from((op << 20) + first + i as u32), c, mask)),
        );
    }
    Example {
        seq,
        count: 2,
        older_reads: 0,
    }
}

fn saved_marks(mut ex: Example, e: &str) -> Vec<Mark> {
    let decision = ex.decide(&[Source::Save, Source::Publish], e, 24, false, None, NORMAL);
    let Decision::Edit { marks, .. } = decision else {
        panic!("{decision:?}")
    };
    marks
}

#[test]
fn adjacent_insertions_split_at_twenty_four_bytes() {
    for app in [
        "abcdefghijklmnoqrstuvwx",
        "abcdefghijklmnopqrstuvwx",
        "甲乙丙丁戊己庚ab",
        "甲乙丙丁戊己庚辛",
    ] {
        assert!(matches!(app.len(), 23 | 24));
        let split = app.len() / 2;
        let split = app.floor_char_boundary(split);
        let ex = piece_example(&[
            ("始", 0, 0, 7),
            ("short words ", 1, 0, 5),
            ("twelve more!", 2, 0, 5),
            (&app[..split], 3, 0, 5),
            (&app[split..], 3, 20, 5),
            ("終", 0, 1, 7),
        ]);
        let got = saved_marks(ex, "始short words twelve more!終");
        let expected = (app.len() == 24).then(|| Mark {
            kind: Kind::SavedOver,
            at: 0,
            start: 25,
            end: 25 + app.chars().count() as u32,
        });
        assert_eq!(got, expected.into_iter().collect::<Vec<_>>(), "{app}");
    }
}

#[test]
fn touching_parts_join_but_two_visits_do_not() {
    let a = "abcdefghijklmnopqrstuvwx";
    let b = "甲乙丙丁戊己庚辛";
    let ex = piece_example(&[("!", 0, 0, 7), (a, 1, 0, 5), (b, 2, 0, 5), ("?", 0, 1, 7)]);
    assert_eq!(
        saved_marks(ex, "!?"),
        vec![Mark {
            kind: Kind::SavedOver,
            at: 0,
            start: 1,
            end: 33
        }]
    );

    // In the middle version, ranges 1..25 and 25..33 belong
    // to different changes. A went at the latest visit, B came
    // at the one before. E brings A back and removes B.
    let mut ex = piece_example(&[
        ("!", 0, 0, 15),
        (a, 1, 0, 6),
        (b, 2, 0, 11),
        ("?", 0, 1, 15),
    ]);
    ex.count = 3;
    let got = ex.decide(
        &[Source::Save; 3],
        &format!("!{a}?"),
        24,
        false,
        None,
        NORMAL,
    );
    let Decision::Edit { marks, .. } = got else {
        panic!("{got:?}")
    };
    assert_eq!(
        marks,
        vec![
            Mark {
                kind: Kind::SavedOver,
                at: 1,
                start: 1,
                end: 25
            },
            Mark {
                kind: Kind::SavedOver,
                at: 1,
                start: 25,
                end: 33
            },
        ]
    );
}

#[test]
fn returning_deletion_is_one_piece_even_across_insertions() {
    let a = "abcdefghijklmnopqrstuvwx";
    let b = "甲乙丙丁戊己庚辛";
    let ex = piece_example(&[("!", 0, 0, 7), (a, 1, 0, 2), (b, 2, 0, 2), ("?", 0, 1, 7)]);
    assert_eq!(
        saved_marks(ex, &format!("!{b}?")),
        vec![Mark {
            kind: Kind::SavedOver,
            at: 1,
            start: 1,
            end: 33
        }]
    );
}

#[test]
fn a_save_breaks_the_run_but_an_intervening_app_edit_does_not() {
    let a = "abcdefghijkl";
    let b = "mnopqrstuvwx";
    for between in [false, true] {
        let in_main = if between { 4 } else { 0 };
        let parts = [
            ("!", 0, 0, 7),
            (a, 1, 0, 5),
            ("X", 2, 0, in_main),
            (b, 1, 12, 5),
            ("y", 1, 24, 5),
            ("?", 0, 1, 7),
        ];
        let got = saved_marks(piece_example(&parts), &format!("!{a}{b}?"));
        assert!(got.is_empty(), "{got:?}");
    }
    let ex = piece_example(&[
        ("!", 0, 0, 7),
        (a, 1, 0, 5),
        (b, 1, 12, 5),
        ("y", 1, 24, 5),
        ("?", 0, 1, 7),
    ]);
    let got = saved_marks(ex, &format!("!{a}X{b}?"));
    assert_eq!(
        got,
        vec![Mark {
            kind: Kind::SavedOver,
            at: 0,
            start: 1,
            end: 26
        }]
    );
}

#[test]
fn a_hidden_gap_at_the_end_of_the_list_also_uses_parts() {
    let app = "甲乙丙丁戊己庚辛";
    let saved = "[writer has this whole line]";
    let mut ex = piece_example(&[
        ("!", 0, 0, 7),
        (app, 1, 0, 3),
        (saved, 2, 0, 3),
        ("?", 0, 1, 7),
    ]);
    ex.count = 1;
    let choice = ex.decide(
        &[Source::Publish],
        &format!("!{saved}?"),
        24,
        true,
        None,
        NORMAL,
    );
    assert!(
        matches!(choice, Decision::Ask(Reason::OldVersionUnknown, _)),
        "{choice:?}"
    );
}

#[test]
fn a_rewritten_paragraph_cannot_show_sixty_scattered_bytes() {
    let original = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWX";
    assert_eq!(original.len(), 60);
    let ex = || piece_example(&[(original, 1, 0, 5), ("!", 0, 0, 7)]);
    for kept in [59, 60] {
        let mut draft = String::new();
        for (i, ch) in original.chars().take(kept).enumerate() {
            if i % 7 == 6 {
                draft.push('/');
            }
            draft.push(ch);
        }
        draft.push('!');
        let marks = saved_marks(ex(), &draft);
        assert_eq!(marks.is_empty(), kept == 60, "{draft:?}, {marks:?}");
    }
}

#[test]
fn insertion_breaks_surviving_bytes_after_the_merge_too() {
    let a = "abcdefghijkl";
    let b = "mnopqrstuvwx";
    let late = "The intervening app edit removed this.";
    let ex = piece_example(&[
        (
            "More than twenty-four characters already added in MAIN.",
            2,
            0,
            4,
        ),
        ("!", 0, 0, 7),
        (a, 1, 0, 5),
        (b, 1, 12, 5),
        (late, 1, 24, 1),
        ("y", 1, 80, 5),
        ("?", 0, 1, 7),
    ]);
    // E has the whole middle passage. MAIN has already lost it.
    let got = saved_marks(ex, &format!("!{a}/{b}{late}?"));
    assert_eq!(
        got,
        vec![Mark {
            kind: Kind::SavedOver,
            at: 0,
            start: 1,
            end: 26 + late.len() as u32
        }]
    );
}

#[test]
fn rewriting_a_section_uses_only_search_steps() {
    let original = "a".repeat(6_000);
    let new = "b".repeat(6_000);
    let app = "a fresh neighbouring passage";
    let mut ex = piece_example(&[(app, 1, 0, 5), (&original, 0, 0, 7)]);
    let draft = format!("{app}{new}");
    assert!(matches!(
        ex.decide(&[Source::Publish; 2], &draft, 24, false, None, NORMAL),
        Decision::Edit { at: 0, .. }
    ));
    assert_eq!(ex.older_reads, 0);
    assert!(matches!(
        ex.decide(&[Source::Publish; 2], &new, 24, false, None, NORMAL),
        Decision::Ask(Reason::TooMuchWork, _)
    ));
    assert_eq!(ex.older_reads, 1);
}

#[test]
fn when_only_saves_arrived_no_older_text_is_needed() {
    let mut ex = fixture();
    assert!(matches!(
        ex.decide(
            &[Source::Save, Source::Publish],
            "abc",
            24,
            false,
            None,
            NORMAL
        ),
        Decision::Edit { at: 0, .. }
    ));
    assert_eq!(ex.older_reads, 0);
}

#[test]
fn prune_by_scalar_distance_only_and_keep_ties() {
    for (earlier, reads) in [("文", 1), ("文文", 0), ("文文文", 0)] {
        let mut ex = piece_example(&[("x", 1, 0, 5), (earlier, 2, 0, 2), ("!", 0, 0, 7)]);
        let got = ex.decide(&[Source::Publish; 2], "!", 24, false, None, NORMAL);
        assert_eq!(
            matches!(got, Decision::Ask(Reason::NoSingleBase, _)),
            reads == 1,
            "{got:?}"
        );
        assert_eq!(ex.older_reads, reads, "{earlier}");
    }
}

#[test]
fn the_nearest_possible_distance_tightens_the_bound() {
    let mut ex = Example {
        seq: "long"
            .chars()
            .map(|c| (c, 9))
            .chain("older".chars().map(|c| (c, 4)))
            .chain([('t', 15)])
            .enumerate()
            .map(|(i, (c, m))| (i as u64, c, m))
            .collect(),
        count: 3,
        older_reads: 0,
    };
    let got = ex.decide(&[Source::Publish; 3], "t!", 24, false, None, NORMAL);
    assert!(matches!(got, Decision::Edit { at: 1, .. }), "{got:?}");
    assert_eq!(ex.older_reads, 1);
}

#[test]
fn the_latest_comparison_cannot_spend_the_earlier_allowance() {
    let first = "a".repeat(6_000);
    let old = "b".repeat(6_000);
    let mut ex = piece_example(&[
        (&first, 1, 0, 5),
        (&old, 2, 0, 2),
        ("\ncommon line\nend\n", 0, 0, 7),
    ]);
    let draft = format!("{old}\ncommon line\nfinish\n");
    let got = ex.decide(&[Source::Publish; 2], &draft, 24, false, None, NORMAL);
    assert_eq!(ex.older_reads, 1);
    assert!(matches!(got, Decision::Edit { at: 1, .. }), "{got:?}");
}

#[test]
fn a_return_counts_each_overlapping_occurrence() {
    let ex = piece_example(&[("aa", 1, 0, 2), ("aa!", 0, 0, 7)]);
    let got = saved_marks(ex, "aaa!");
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].at, 1);
}

// The texts are long and the edits tiny. Only the first character
// varies, so a full history can be read within a small search budget.
#[test]
fn reading_an_entire_list_does_not_buy_a_single_step() {
    struct Typing {
        tail: String,
        reads: usize,
    }
    impl Typing {
        fn at(&self, n: usize) -> Text {
            let c = char::from_u32(0x4e00 + n as u32).unwrap();
            Text::new(
                format!("{c}{}", self.tail),
                [
                    Run {
                        op: OpId::from_u64(n as u64 + 1),
                        offset: 0,
                        len: 1,
                    },
                    Run {
                        op: OpId::from_u64(1000),
                        offset: 0,
                        len: self.tail.len() as u32,
                    },
                ],
            )
            .unwrap()
        }
    }
    impl History for Typing {
        fn pieces(&mut self, at: usize) -> Result<Vec<Piece>, Error> {
            let first = |i: usize, came| Piece {
                came,
                start: 0,
                value: char::from_u32(0x4e00 + i as u32).unwrap().to_string(),
                runs: vec![Run {
                    op: OpId::from_u64(i as u64 + 1),
                    offset: 0,
                    len: 1,
                }],
            };
            Ok(vec![first(at, true), first(at + 1, false)])
        }
        fn older(&mut self, at: usize) -> Result<Text, Error> {
            self.reads += 1;
            Ok(self.at(at))
        }
        fn since(&mut self, _: usize) -> Result<Vec<DiffRun>, Error> {
            unreachable!("all versions are equally near")
        }
    }
    let mut typed = Typing {
        tail: "x".repeat(99_999),
        reads: 0,
    };
    let last = typed.at(0);
    let draft = format!("!{}", typed.tail);
    let choice = Save {
        last: &last,
        main: &last,
        draft: &draft,
        held: &[Source::Publish; 256],
        cut: false,
        exact_older: false,
    }
    .decide(&mut typed, Comparisons::new(&last.value, &draft).unwrap())
    .unwrap();
    assert!(
        matches!(choice, Decision::Ask(Reason::NoSingleBase, _)),
        "{choice:?}"
    );
    assert_eq!(typed.reads, 255);
}
