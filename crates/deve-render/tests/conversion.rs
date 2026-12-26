//! Public command surface and exact edit oracle for ADR 0022 §6.

use std::ops::Range;

use deve_render::{Document, Edit, SkipReason, Skipped, SyntaxError, TextRevision};
use proptest::{prelude::*, test_runner::RngSeed};

fn doc(text: &str) -> Document {
    Document::new(text.to_owned(), TextRevision(1)).unwrap()
}

// Compare the actual replacements as well as the output. In particular a
// delete and reinsert of the formula's contents would give the right text.
fn convert(
    source: &str,
    scope: Option<Range<usize>>,
    expected: &[Edit<'_>],
    result: &str,
) -> Vec<Skipped> {
    convert_with(None, source, scope, expected, result)
}

// Of a host that says its macros, or that does not.
fn convert_with(
    macros: Option<&str>,
    source: &str,
    scope: Option<Range<usize>>,
    expected: &[Edit<'_>],
    result: &str,
) -> Vec<Skipped> {
    let run = |doc: &Document, scope| match macros {
        Some(macros) => doc.convert_delimiters_with(scope, macros),
        None => doc.convert_delimiters(scope),
    };
    let mut doc = doc(source);
    let plan = run(&doc, scope.clone()).unwrap();
    assert_eq!(doc.text(), source);
    let edits = plan.edits(&doc).unwrap();
    assert_eq!(edits, expected, "{source:?}");
    if !edits.is_empty() {
        doc.edit(TextRevision(1), TextRevision(2), &edits).unwrap();
    }
    assert_eq!(doc.text(), result, "{source:?}");
    let removed = source.len() - result.len();
    let mapped = scope.map(|s| s.start..s.end - removed);
    let again = run(&doc, mapped).unwrap();
    assert!(again.edits(&doc).unwrap().is_empty(), "{result:?}");
    plan.skipped().to_owned()
}

fn cut(range: Range<usize>, text: &str) -> Edit<'_> {
    Edit { range, text }
}

#[test]
fn delimiter_bytes_only_in_the_original_context() {
    for (left, old, right, new, dollars) in [
        ("", r"\(x\)", "", "$x$", "$"),
        ("", r"\[x\]", "", "$$x$$", "$$"),
        ("\r\n", "\\[\r\nx\r\n\\]", "\r\n", "$$\r\nx\r\n$$", "$$"),
        ("before ", r"\[x\]", " after", "$$x$$", "$$"),
        (
            "\u{feff}---\r\ns: a\n...\r🙂\0",
            r"\(é+β\)",
            "!\t",
            "$é+β$",
            "$",
        ),
        ("[ref]: dest\n\n> a ", r"\(x\)", " b", "$x$", "$"),
        ("- a ", r"\(\alpha\)", " b", r"$\alpha$", "$"),
    ] {
        let a = left.len();
        let b = a + old.len();
        let skipped = convert(
            &format!("{left}{old}{right}"),
            None,
            &[cut(a..a + 2, dollars), cut(b - 2..b, dollars)],
            &format!("{left}{new}{right}"),
        );
        assert!(skipped.is_empty());
    }
}

#[test]
fn join_deletes_only_the_two_seams_even_with_mixed_breaks() {
    for before in ["\n", "\r", "\r\n"] {
        for after in ["\n", "\r", "\r\n"] {
            let left = "\\[a";
            let a = left.len();
            let first = format!("{left} \t{before}  ");
            let eq = first.len();
            let second = format!("{first}=\t{after} ");
            let b = second.len();
            let source = format!("{second}b\\]");
            assert!(
                convert(
                    &source,
                    None,
                    &[
                        cut(0..2, "$$"),
                        cut(a..eq, ""),
                        cut(eq + 1..b, ""),
                        cut(b + 1..b + 3, "$$")
                    ],
                    "$$a=b$$"
                )
                .is_empty()
            );
        }
    }
    // Already dollar-delimited display math, split by a setext underline.
    assert!(
        convert(
            "$$\n1\n=\n2\n$$",
            None,
            &[cut(4..5, ""), cut(6..7, "")],
            "$$\n1=2\n$$"
        )
        .is_empty()
    );
    assert!(
        convert(
            "\\(a\n=\nb\r=\rc\\)",
            None,
            &[
                cut(0..2, "$"),
                cut(3..4, ""),
                cut(5..6, ""),
                cut(7..8, ""),
                cut(9..10, ""),
                cut(11..13, "$")
            ],
            "$a=b=c$"
        )
        .is_empty()
    );
}

#[test]
fn unsafe_text_join_is_skipped_even_if_the_delimiters_can_change() {
    let source = "\\[\\text{a\n    =\nb}\\]";
    let n = source.len();
    let skipped = convert(
        source,
        None,
        &[cut(0..2, "$$"), cut(n - 2..n, "$$")],
        "$$\\text{a\n    =\nb}$$",
    );
    assert_eq!(
        skipped,
        [Skipped {
            range: 0..n,
            reason: SkipReason::UnsafeJoin
        }]
    );
    for old in [
        "\\[\\text{a\n=\nb}\\]",
        "\\[\\mbox{a\n=\nb}\\]",
        "\\[a % c\n=\nb\\]",
        "\\[a\\\\\n=\nb\\]",
        "\\[a\\ \n=\nb\\]",
        "\\[\\begin{matrix}a\n=\nb\\end{matrix}\\]",
    ] {
        for macros in [None, Some("")] {
            assert_eq!(
                convert_with(macros, old, None, &[], old),
                [Skipped {
                    range: 0..old.len(),
                    reason: SkipReason::UnsafeJoin
                }],
                "{old:?}"
            );
        }
    }
}

#[test]
fn known_commands_do_not_prevent_a_join_unless_the_macros_have_them() {
    let body = "\\frac{1}{\\det A}\n\\begin{pmatrix} d & -b \\\\ -c & a \\end{pmatrix}";
    let old = &format!("\\[\nA^{{-1}}\n=\n{body}\n\\]");
    let new = &format!("$$\nA^{{-1}}={body}\n$$");
    let n = old.len();
    let edits = [
        cut(0..2, "$$"),
        cut(9..10, ""),
        cut(11..12, ""),
        cut(n - 2..n, "$$"),
    ];
    for macros in ["", r"\newcommand{\R}{\mathbb{R}}"] {
        assert!(convert_with(Some(macros), old, None, &edits, new).is_empty());
    }
    let unsafe_join = [Skipped {
        range: 0..n,
        reason: SkipReason::UnsafeJoin,
    }];
    for macros in [None, Some(r"\def\det#1 {#1}")] {
        let plan = match macros {
            Some(macros) => doc(old).convert_delimiters_with(None, macros),
            None => doc(old).convert_delimiters(None),
        };
        assert_eq!(plan.unwrap().skipped(), unsafe_join);
    }
}

#[test]
fn failed_reparse_discards_both_delimiters_and_joins() {
    for (old, right) in [
        (r"\(x\)", "2"),
        (r"\( x \)", ""),
        ("\\(x\u{a0}\\)", ""),
        ("\\(\u{3000}x\\)", ""),
        ("\\(a\n=\nb\\)", "2"),
    ] {
        let all = format!("{old}{right}");
        assert_eq!(
            convert(&all, None, &[], &all),
            [Skipped {
                range: 0..old.len(),
                reason: SkipReason::Delimiter
            }]
        );
    }
    let all = "\\(ok\\)\n\n\\(x\\)2";
    assert_eq!(
        convert(
            all,
            None,
            &[cut(0..2, "$"), cut(4..6, "$")],
            "$ok$\n\n\\(x\\)2"
        ),
        [Skipped {
            range: 8..13,
            reason: SkipReason::Delimiter
        }]
    );
}

#[test]
fn a_failure_takes_no_other_formula_of_its_block_with_it() {
    let skip = |&(start, end): &(usize, usize)| Skipped {
        range: start..end,
        reason: SkipReason::Delimiter,
    };
    for (old, new, failed) in [
        (r"\(x\)2\(y\)", r"\(x\)2$y$", &[(0, 5)][..]),
        (
            r"\(x\)2\(y\)3\(z\)",
            r"\(x\)2\(y\)3$z$",
            &[(0, 5), (6, 11)][..],
        ),
        (r"\(a\) \( x \) \(b\)", r"$a$ \( x \) $b$", &[(6, 13)]),
        (r"\(x\)2 \[y\]", r"\(x\)2 $$y$$", &[(0, 5)][..]),
    ] {
        let mut doc = doc(old);
        let plan = doc.convert_delimiters(None).unwrap();
        let failed: Vec<_> = failed.iter().map(skip).collect();
        assert_eq!(plan.skipped(), failed, "{old}");
        let edits = plan.edits(&doc).unwrap();
        doc.edit(TextRevision(1), TextRevision(2), &edits).unwrap();
        assert_eq!(doc.text(), new);
        let again = doc.convert_delimiters(None).unwrap();
        assert!(again.edits(&doc).unwrap().is_empty(), "{old}");
    }
}

#[test]
fn many_failures_in_a_block_end_after_a_fixed_number_of_rounds() {
    // In the second text the dollars of one failure hide the next. Those that
    // are left after the last round take the good formula with them.
    for (failure, is_converted) in [("\\( x \\) ", true), ("\\(x\\)2", false)] {
        let old = failure.repeat(200) + "\\(y\\)";
        let at = old.len() - 5;
        let mut doc = doc(&old);
        let plan = doc.convert_delimiters(None).unwrap();
        assert_eq!(plan.skipped().len(), 200 + usize::from(!is_converted));
        let edits = plan.edits(&doc).unwrap();
        doc.edit(TextRevision(1), TextRevision(2), &edits).unwrap();
        assert_eq!(&doc.text()[at..] == "$y$", is_converted);
        let again = doc.convert_delimiters(None).unwrap();
        assert!(again.edits(&doc).unwrap().is_empty());
    }
}

/// The number of rounds goes by the worst block and not by the document.
#[test]
fn failures_in_many_blocks_go_together() {
    let doc = doc(&"\\(x\\)2\\(y\\)\n\n".repeat(100));
    let plan = doc.convert_delimiters(None).unwrap();
    assert_eq!(plan.skipped().len(), 100);
    assert_eq!(plan.edits(&doc).unwrap().len(), 200);
}

/// Every text of up to five of these pieces.
#[test]
fn formulas_beside_each_other_are_never_refused() {
    let pieces = [r"\(x\)", r"\[b\]", "2", "$", "`", "\n\n"];
    let mut texts = vec![String::new()];
    let mut from = 0;
    for _ in 0..5 {
        let to = texts.len();
        for i in from..to {
            let longer = pieces.map(|piece| format!("{}{piece}", texts[i]));
            texts.extend(longer);
        }
        from = to;
    }
    assert_eq!(texts.len(), 9331);
    let refused = |text: &&String| doc(text).convert_delimiters(None).is_err();
    let refused: Vec<_> = texts.iter().filter(refused).collect();
    assert_eq!(refused, [""; 0]);
}

#[test]
fn unstable_batch_is_rejected_before_any_command_is_applied() {
    for sample in ["$$a\n=\nc \\[b\\]", "\\( a\n=\n\\(b\\) c\\)"] {
        for prefix in ["", "\\(ok\\)\n\n"] {
            let source = format!("{prefix}{sample}");
            let doc = doc(&source);
            assert_eq!(
                doc.convert_delimiters(None).unwrap_err(),
                SyntaxError::NonIdempotent,
                "{source:?}"
            );
            assert_eq!(doc.text(), source);
            assert_eq!(doc.revision(), TextRevision(1));
        }
        let source = format!("🙂\\(ok\\)\n\n{sample}");
        assert!(
            convert(
                &source,
                Some(4..10),
                &[cut(4..6, "$"), cut(8..10, "$")],
                &format!("🙂$ok$\n\n{sample}")
            )
            .is_empty()
        );
    }
}

#[test]
fn selection_is_explicit_checked_and_mapped_through_every_cut() {
    let source = "🙂\\(a\n=\nb\\)\n\n\\[x\\]";
    assert!(
        convert(
            source,
            Some(4..13),
            &[
                cut(4..6, "$"),
                cut(7..8, ""),
                cut(9..10, ""),
                cut(11..13, "$")
            ],
            "🙂$a=b$\n\n\\[x\\]"
        )
        .is_empty()
    );
    assert_eq!(
        convert(source, Some(5..12), &[], source),
        [Skipped {
            range: 4..13,
            reason: SkipReason::Partial
        }]
    );
    assert_eq!(
        convert(source, Some(15..18), &[], source),
        [Skipped {
            range: 15..20,
            reason: SkipReason::Partial
        }]
    );
    assert!(convert(source, Some(16..16), &[], source).is_empty());
    let doc = doc(source);
    let start = 6;
    for range in [1..4, 0..2, start..4, 4..usize::MAX] {
        assert_eq!(
            doc.convert_delimiters(Some(range)).unwrap_err(),
            SyntaxError::Range
        );
    }
}

#[test]
fn syntax_lookalikes_and_other_math_alone_need_no_edits() {
    for source in [
        r"$x$ $$y$$",
        r"\\(escaped\\)",
        r"\(missing",
        "plain\r=\nheading",
        "# \\[x\n=\ny\\]",
        "\\[x\n=\n    y\\]",
        "~~~math\n\\[a\n=\nb\\]\n~~~",
        "~~~\n\\(a\\)\n~~~",
        "    \\(x\\)\n",
        "\x60\\(x\\)\x60",
        "<!-- \\(x\\) -->",
        "---\ns: \\(x\\)\n---\n",
        "$\x60\\(x\\)\x60$",
        "a\u{2028}=\u{2029}b\u{85}c",
    ] {
        assert!(convert(source, None, &[], source).is_empty(), "{source:?}");
    }
}

#[test]
fn a_shared_seam_is_deleted_once_and_a_dollar_formula_is_already_done() {
    assert!(
        convert(
            "\\[a\n=\n=\nb\\]",
            None,
            &[
                cut(0..2, "$$"),
                cut(3..4, ""),
                cut(5..6, ""),
                cut(7..8, ""),
                cut(9..11, "$$"),
            ],
            "$$a==b$$"
        )
        .is_empty()
    );
    let old = "$$a\n    =\nb$$";
    assert!(convert(old, None, &[], old).is_empty());
}

#[test]
fn a_failed_join_or_replacement_cannot_move_a_neighbors_edits() {
    let bad = "\\(a\n=\nb\\)2";
    let lead = "title\n=\nbody\n\n";
    let unsafe_join = "\\[\\text{x\n=\ny}\\]";
    let good = "\\[a\r=\nb\\]";
    for prefix in [
        format!("{lead}{bad}\n\n{unsafe_join}\n\n"),
        format!("{lead}{unsafe_join}\n\n{bad}\n\n"),
    ] {
        let start = prefix.len();
        let source = format!("{prefix}{good}\n\n$z$");
        let expected = format!("{prefix}$$a=b$$\n\n$z$");
        let edits = [
            cut(start..start + 2, "$$"),
            cut(start + 3..start + 4, ""),
            cut(start + 5..start + 6, ""),
            cut(start + 7..start + 9, "$$"),
        ];
        let a = prefix.find(bad).unwrap();
        let b = prefix.find(unsafe_join).unwrap();
        let mut skips = [
            Skipped {
                range: a..a + bad.len() - 1,
                reason: SkipReason::Delimiter,
            },
            Skipped {
                range: b..b + unsafe_join.len(),
                reason: SkipReason::UnsafeJoin,
            },
        ];
        skips.sort_by_key(|s| s.range.start);
        assert_eq!(convert(&source, None, &edits, &expected), skips);
        let only = start..start + good.len();
        assert!(convert(&source, Some(only), &edits, &expected).is_empty());
    }
}

#[test]
fn matching_extents_and_kind_are_insufficient_when_the_content_changes() {
    // These ticks would turn into a code-math delimiter, dropping two bytes
    // from the TeX. The neighboring expression can still be converted.
    let source = "\\(\x60x\x60\\)\n\n\\(y\\)";
    let result = "\\(\x60x\x60\\)\n\n$y$";
    let edits = [cut(9..11, "$"), cut(12..14, "$")];
    assert_eq!(
        convert(source, None, &edits, result),
        [Skipped {
            range: 0..7,
            reason: SkipReason::Delimiter,
        }]
    );
}

const PIECES: &[&str] = &[
    "",
    " ",
    "\n",
    "\r",
    "\r\n",
    "\n\n",
    "\n=\n",
    "\r \t= \n",
    "一",
    "\0",
    "\u{feff}",
    "\\(",
    "\\)",
    "\\[",
    "\\]",
    "$",
    "$$",
    "\x60",
    "\\",
    "2",
    "\\(a\\)",
    "\\[b\\]",
    "\\[x\n=\ny\\]",
    "\\(x\\)2",
    "$z$",
    "\\text{x}",
    "\n~~~\n",
    "> ",
    "# ",
    "- [ ] ",
    "[a](/b)",
    "<!--",
    "-->",
    "  ",
];

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 512,
        rng_seed: RngSeed::Fixed(0x6a_0701),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn mixed_fragments_never_escape_the_selection_or_need_a_followup(
        parts in prop::collection::vec(prop::sample::select(PIECES), 0..24),
        left in any::<prop::sample::Index>(),
        right in any::<prop::sample::Index>(),
    ) {
        let source = parts.concat();
        let a = left.index(parts.len() + 1);
        let b = right.index(parts.len() + 1);
        let start = parts[..a.min(b)].concat().len();
        let end = parts[..a.max(b)].concat().len();
        for scope in [start..end, 0..source.len()] {
            let mut doc = doc(&source);
            let outcome = doc.convert_delimiters(Some(scope.clone()));
            assert_eq!(doc.text(), source);
            if matches!(outcome, Err(SyntaxError::NonIdempotent)) {
                continue;
            }
            let plan = outcome.unwrap();
            for skip in plan.skipped() {
                assert!(source.get(skip.range.clone()).is_some());
                assert!(scope.start < skip.range.end && skip.range.start < scope.end);
            }
            let edits = plan.edits(&doc).unwrap();
            if edits.is_empty() {
                continue;
            }
            let mut at = scope.start;
            for edit in &edits {
                assert!(at <= edit.range.start && edit.range.end <= scope.end);
                let old = &source[edit.range.clone()];
                match edit.text {
                    "" => {
                        assert!(old.contains(['\r', '\n']));
                        assert!(old.trim_matches([' ', '\t', '\r', '\n']).is_empty());
                    }
                    "$" => assert!(matches!(old, r"\(" | r"\)")),
                    "$$" => assert!(matches!(old, r"\[" | r"\]")),
                    _ => panic!("unexpected syntax edit {edit:?}"),
                }
                at = edit.range.end;
            }
            doc.edit(TextRevision(1), TextRevision(2), &edits).unwrap();
            let removed = source.len() - doc.text().len();
            let mapped = scope.start..scope.end - removed;
            let again = doc.convert_delimiters(Some(mapped)).unwrap();
            assert!(again.edits(&doc).unwrap().is_empty());
        }
    }
}
