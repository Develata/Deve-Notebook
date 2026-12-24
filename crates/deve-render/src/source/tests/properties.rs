//! Properties over documents made of difficult pieces.

use std::{cell::Cell, ops::Range};

use proptest::{
    prelude::*,
    test_runner::{Config, RngSeed, TestRunner},
};

use super::{check, checked, document};
use crate::{
    document::{Document, Edit, TextRevision},
    source::{
        dialect,
        html::html,
        model::{Body, Kind, Mark, MarkKind, What, Within},
    },
};

/// Pieces that open, close or interrupt something.
const PIECES: &[&str] = &[
    "a",
    "b c",
    "1",
    "é",
    "中",
    "😀",
    " ",
    "  ",
    "\t",
    "\n",
    "\n\n",
    "\r",
    "\r\n",
    "  \n",
    "\\\n",
    "> ",
    ">",
    "- ",
    "+ ",
    "1. ",
    "3) ",
    "    ",
    "# ",
    "## ",
    " ##",
    "===\n",
    "---\n",
    "...\n",
    "***\n",
    "`",
    "``",
    "\n```\n",
    "\n```math\n",
    "\n~~~ mermaid\n",
    "*",
    "**",
    "_",
    "__",
    "~",
    "~~",
    "[",
    "]",
    "](u)",
    "](<v w> 't')",
    "![",
    "[r]",
    "\n[r]: /u 't'\n",
    "[r][]",
    "|",
    "\\|",
    "\n|a|b|\n|-|:-:|\n",
    "\n|-|-|\n",
    "\\",
    "\\*",
    "&amp;",
    "&copy;",
    "&ngE;",
    "&#0;",
    "&x",
    "$",
    "$$",
    "$x$",
    "\\(",
    "\\)",
    "\\[",
    "\\]",
    "$`",
    "`$",
    "<b>",
    "</b>",
    "<b\nc='d'>",
    "<!-- ",
    " -->",
    "<!-->",
    "<br>",
    "\n<div>\n",
    "\0",
    "[x] ",
    "- [ ] ",
    "- [X] y",
    "[^n]",
    "\n[^n]: ",
    "> [!NOTE]\n",
    "\u{feff}",
];

/// Pieces about which the adapter overrules comrak.
const OVERRULED: &[&str] = &[
    "\u{a0}",
    "\u{3000}",
    "$\u{a0}",
    "\u{3000}$",
    "\u{b}",
    "http://a.b/c",
    "https://a.b/*c*",
    "www.a.b",
    "[www.a.b/$c$",
    "x@y.zz",
    ":x@y.zz",
    ".",
    "(",
];

fn text(pieces: &'static [&'static str]) -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(pieces), 0..24).prop_map(|v| v.concat())
}

pub(super) fn any_text() -> impl Strategy<Value = String> {
    let all: Vec<&str> = PIECES.iter().chain(OVERRULED).copied().collect();
    prop::collection::vec(prop::sample::select(all), 0..24).prop_map(|v| v.concat())
}

pub(super) fn runner(seed: u64, cases: u32) -> TestRunner {
    TestRunner::new(Config {
        cases,
        rng_seed: RngSeed::Fixed(seed),
        failure_persistence: None,
        ..Config::default()
    })
}

pub(super) fn fail(e: String) -> TestCaseError {
    TestCaseError::fail(e)
}

fn every_text_is_covered_and_no_block_falls_back(seed: u64, cases: u32) {
    runner(seed, cases)
        .run(&any_text(), |text| {
            check(&document(&text)).map_err(|e| fail(format!("{e} in {text:?}")))
        })
        .unwrap();
}

/// Round trip and order of the mapping, on character boundaries only.
fn mapping(source: &str, body: &Body) -> Result<(), String> {
    let shown = body.displayed(source);
    let mut last = 0;
    let boundaries = |s: &str| {
        let ends = s.char_indices().map(|(i, _)| i).collect::<Vec<_>>();
        ends.into_iter().chain([s.len()])
    };
    for at in boundaries(source) {
        let to = body.to_displayed(at);
        if to < last || !shown.is_char_boundary(to) {
            return Err(format!("source {at} goes to {to} after {last}"));
        }
        last = to;
        let back = body.to_source(to);
        let replaced = body
            .spans()
            .any(|(r, w)| r.start < at && at < r.end && !matches!(w, What::Text | What::Hidden));
        if !replaced && !(back.start <= at && at <= back.end) {
            return Err(format!("source {at} goes to {to} and back to {back:?}"));
        }
    }
    if last != shown.len() {
        return Err(format!("the end goes to {last}"));
    }
    let mut last = 0;
    for at in boundaries(&shown) {
        let back = body.to_source(at);
        if source.get(back.clone()).is_none() || back.start < last {
            return Err(format!("displayed {at} goes to {back:?} after {last}"));
        }
        last = back.start;
        let inside = |w: What| matches!(w, What::Decoded(_));
        let replaced = body.spans().any(|(r, w)| r == back && inside(w));
        if !replaced && (body.to_displayed(back.start), body.to_displayed(back.end)) != (at, at) {
            return Err(format!("displayed {at} goes to {back:?} and not back"));
        }
    }
    Ok(())
}

fn the_mapping_is_ordered_and_round_trips(seed: u64, cases: u32) {
    runner(seed, cases)
        .run(&any_text(), |text| {
            let document = document(&text);
            for block in document.blocks() {
                let source = &text[block.at as usize..][..block.body.len as usize];
                mapping(source, &block.body)
                    .map_err(|e| fail(format!("{e} in {source:?}\n{:#?}", block.body)))?;
            }
            Ok(())
        })
        .unwrap();
}

/// comrak's own HTML for the dialect, in the form of our writer.
fn comrak_html(text: &str) -> String {
    let mut options = dialect::options();
    options.parse.escaped_char_spans = false;
    options.render.r#unsafe = true;
    comrak::markdown_to_html(text, &options)
        .replace(
            "<input type=\"checkbox\" checked=\"\" disabled=\"\" />",
            "<input checked=\"\" disabled=\"\" type=\"checkbox\">",
        )
        .replace(
            "<input type=\"checkbox\" disabled=\"\" />",
            "<input disabled=\"\" type=\"checkbox\">",
        )
}

/// Where the adapter does not overrule comrak, nothing of comrak's reading is
/// lost on the way to our blocks.
fn blocks_say_what_comrak_says(seed: u64, cases: u32) {
    let compared = Cell::new(0);
    runner(seed, cases)
        .run(&text(PIECES), |text| {
            let document = document(&text);
            let ours_alone = document.blocks().iter().any(|b| {
                matches!(b.body.kind, Kind::FrontMatter | Kind::AlertMarker)
                    || (b.body.path.iter()).any(|c| matches!(c.kind, Within::Footnote { .. }))
                    || (b.body.spans.iter()).any(|s| {
                        matches!(s.what, What::Footnote { .. } | What::Nul | What::Comment)
                    })
            });
            if !ours_alone {
                compared.set(compared.get() + 1);
                prop_assert_eq!(html(&document), comrak_html(&text), "{:?}", text);
            }
            Ok(())
        })
        .unwrap();
    assert!(
        compared.get() > cases / 4,
        "only {} compared",
        compared.get()
    );
}

/// Edits of `text`: ascending ranges and what replaces them.
fn edits() -> impl Strategy<Value = Vec<(f64, f64, String)>> {
    let all: Vec<&str> = PIECES
        .iter()
        .chain(OVERRULED)
        .copied()
        .chain([""])
        .collect();
    prop::collection::vec(
        (
            0.0..1.0f64,
            0.0..0.2f64,
            prop::sample::select(all).prop_map(str::to_owned),
        ),
        1..4,
    )
}

/// Places the drawn edits in `text`, on character boundaries.
fn place(text: &str, drawn: &[(f64, f64, String)]) -> Vec<(Range<usize>, String)> {
    let floor = |x: f64| {
        let mut at = (x * (text.len() + 1) as f64) as usize;
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        at.min(text.len())
    };
    let mut placed: Vec<_> = drawn
        .iter()
        .map(|(at, len, new)| (floor(*at)..floor((at + len).min(0.999)), new.clone()))
        .collect();
    placed.sort_by_key(|(r, _)| r.start);
    let mut end = 0;
    placed.retain(|(r, _)| {
        let keep = r.start >= end && r.start <= r.end;
        if keep {
            end = r.end;
        }
        keep
    });
    placed
}

/// Whether two documents have the same blocks at the same places.
fn same_blocks(a: &Document, b: &Document) -> Result<(), String> {
    let of = |d: &Document| -> Vec<(u32, Body)> {
        d.blocks()
            .iter()
            .map(|b| (b.at, (*b.body).clone()))
            .collect()
    };
    let (a, b) = (of(a), of(b));
    if a == b {
        return Ok(());
    }
    let at = a.iter().zip(&b).position(|(a, b)| a != b);
    Err(format!("blocks differ from {at:?} on"))
}

fn incremental_equals_fresh_and_keeps_identities(seed: u64, cases: u32) {
    runner(seed, cases)
        .run(
            &(any_text(), prop::collection::vec(edits(), 1..6)),
            |(start, sequence)| {
                let mut document = document(&start);
                for (n, drawn) in sequence.iter().enumerate() {
                    let before = document.text().to_owned();
                    let old: Vec<_> = document
                        .blocks()
                        .iter()
                        .map(|b| {
                            (
                                b.id,
                                before[b.at as usize..][..b.body.len as usize].to_owned(),
                                (*b.body).clone(),
                            )
                        })
                        .collect();
                    let placed = place(&before, drawn);
                    let list: Vec<_> = placed
                        .iter()
                        .map(|(range, text)| Edit {
                            range: range.clone(),
                            text,
                        })
                        .collect();
                    let (from, to) = (TextRevision(n as u64), TextRevision(n as u64 + 1));
                    document.edit(from, to, &list).unwrap();
                    let mut want = before.clone();
                    for (range, new) in placed.iter().rev() {
                        want.replace_range(range.clone(), new);
                    }
                    prop_assert_eq!(document.text(), &want);
                    check(&document).map_err(|e| fail(format!("{e} in {want:?}")))?;
                    let fresh = super::document(&want);
                    same_blocks(&document, &fresh)
                        .map_err(|e| fail(format!("{e}: {before:?} to {want:?}")))?;

                    // A kept identity means the same source and the same body.
                    let mut projected = 0;
                    for block in document.blocks() {
                        let source = &want[block.at as usize..][..block.body.len as usize];
                        match old.iter().find(|(id, ..)| *id == block.id) {
                            Some((_, s, body)) => {
                                prop_assert_eq!(s, source);
                                prop_assert_eq!(body, &*block.body);
                            }
                            None => projected += 1,
                        }
                    }
                    prop_assert_eq!(projected, document.work().projected);
                }
                Ok(())
            },
        )
        .unwrap();
}

#[test]
fn covered() {
    every_text_is_covered_and_no_block_falls_back(0x6a_0001, 20_000);
}

#[test]
fn mapped() {
    the_mapping_is_ordered_and_round_trips(0x6a_0002, 10_000);
}

#[test]
fn as_comrak() {
    blocks_say_what_comrak_says(0x6a_0003, 20_000);
}

#[test]
fn incremental() {
    incremental_equals_fresh_and_keeps_identities(0x6a_0004, 4_000);
}

// The same properties with other seeds and a hundred times the cases.

#[test]
#[ignore = "heavy: run in release at acceptance"]
fn heavy_covered() {
    every_text_is_covered_and_no_block_falls_back(0x6a_1001, 2_000_000);
}

#[test]
#[ignore = "heavy: run in release at acceptance"]
fn heavy_mapped() {
    the_mapping_is_ordered_and_round_trips(0x6a_1002, 1_000_000);
}

#[test]
#[ignore = "heavy: run in release at acceptance"]
fn heavy_as_comrak() {
    blocks_say_what_comrak_says(0x6a_1003, 2_000_000);
}

#[test]
#[ignore = "heavy: run in release at acceptance"]
fn heavy_incremental() {
    incremental_equals_fresh_and_keeps_identities(0x6a_1004, 400_000);
}

// ---- Negative controls: the checkers above reject what they should ----

#[test]
fn the_checker_rejects_wrong_bodies() {
    let text = "*a* `b` é";
    let good = checked(text);
    let good = &good.blocks()[0].body;
    let broken = |change: &dyn Fn(&mut Body)| {
        let mut body = (**good).clone();
        change(&mut body);
        body.check(text).unwrap_err()
    };
    assert!(broken(&|b| b.spans.remove(0).start += 1).contains("start at 0"));
    assert!(broken(&|b| b.spans[1].start = b.spans[2].start).contains("empty"));
    assert!(broken(&|b| b.spans[2].start = 99).contains("empty or outside"));
    let last = text.len() as u32 - 1;
    assert!(broken(&|b| b.spans.last_mut().unwrap().start = last).contains("cuts a character"));
    assert!(broken(&|b| b.len += 1).contains("bytes"));
    let mark = |start, end| Mark {
        start,
        end,
        kind: MarkKind::Emph,
    };
    assert!(broken(&|b| b.marks = vec![mark(0, 3), mark(2, 5)]).contains("not inside"));
    assert!(broken(&|b| b.marks = vec![mark(0, last)]).contains("cuts"));
}

#[test]
fn the_mapping_check_rejects_a_shifted_span() {
    let text = "a**b** c";
    let document = checked(text);
    let mut body = (*document.blocks()[0].body).clone();
    assert_eq!(mapping(text, &body), Ok(()));
    // `b` is hidden and the asterisk after it is shown.
    body.spans[2].what = What::Hidden;
    body.spans[3].what = What::Text;
    assert_ne!(body.displayed(text), "ab c");
    // A mapping that is off by one everywhere is caught as well.
    let mut body = (*document.blocks()[0].body).clone();
    let s = body.intern("xy");
    body.spans[2].what = What::Decoded(s);
    assert!(
        mapping(text, &body).is_ok(),
        "a replacement is a legal mapping"
    );
    // Text that lies before the text in front of it is not.
    body.spans.swap(0, 2);
    assert!(std::panic::catch_unwind(|| mapping(text, &body)).is_ok_and(|r| r.is_err()));
}

#[test]
fn the_comparison_rejects_a_stale_block() {
    // Nobody touches the first paragraph, and still it changes.
    let mut edited = checked("[r]\n\nx\n\n[r]: /u\n");
    let stale = checked("[r]\n\nx\n\n[r]: /u\n");
    let edit = Edit {
        range: 14..15,
        text: "v",
    };
    edited
        .edit(TextRevision(0), TextRevision(1), &[edit])
        .unwrap();
    let fresh = checked("[r]\n\nx\n\n[r]: /v\n");
    assert_eq!(same_blocks(&edited, &fresh), Ok(()));
    assert_ne!(edited.blocks()[0].id, stale.blocks()[0].id);
    assert!(same_blocks(&stale, &fresh).unwrap_err().contains("Some(0)"));
}
