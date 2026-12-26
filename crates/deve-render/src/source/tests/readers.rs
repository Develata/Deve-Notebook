//! The dialect's own reader against comrak, in both directions: by comrak's
//! rules it reads every text as comrak does, and the product, which uses it only
//! where comrak is overruled, reads as if it was used everywhere.

use std::{cell::Cell, collections::HashMap, mem::discriminant};

use comrak::{Arena, nodes::NodeValue};
use proptest::{prelude::*, strategy::ValueTree};

use super::{
    dialect::words,
    properties::{any_text, fail, runner},
};
use crate::source::{
    Parser,
    dialect::{self, Who},
    lines::Lines,
    model::{Body, Break, MarkKind, What, Within},
    reader::Rules,
};

const COMRAKS: Who = Who::Reader(Rules::Comrak);
const DIALECTS: Who = Who::Reader(Rules::Dialect);

/// A block in full, with its strings, and with neighbouring texts as one: two
/// readers may cut them differently.
fn say(source: &str, body: &Body) -> String {
    let mut out = format!("{:?} {}\n", body.kind, body.len);
    for container in &body.path {
        out += &match container.kind {
            Within::Footnote { label, number } => {
                format!("  footnote {:?} {number:?}", body.get(label))
            }
            other => format!("  {other:?}"),
        };
        out += if container.opens { " opens\n" } else { "\n" };
    }
    let mut text = false;
    for (range, what) in body.spans() {
        let what = match what {
            What::Text if text => {
                out.truncate(out.len() - 2);
                out += &format!("{}\"\n", source[range].escape_debug());
                continue;
            }
            What::Text => format!(
                "{}: \"{}\"",
                range.start,
                source[range.clone()].escape_debug()
            ),
            What::Decoded(s) => format!("{range:?} decoded {:?}", body.get(s)),
            What::Math { display, tex } => {
                format!("{range:?} math {display} {:?}", body.get(tex))
            }
            What::Footnote { label, number } => {
                format!("{range:?} note {:?} {number}", body.get(label))
            }
            other => format!("{range:?} {other:?}"),
        };
        text = what.ends_with('"') && what.contains(": \"");
        out += &format!("  {what}\n");
    }
    for mark in &body.marks {
        let kind = match mark.kind {
            MarkKind::Link { url, title } => {
                format!("link {:?} {:?}", body.get(url), body.get(title))
            }
            MarkKind::Image { url, title } => {
                format!("image {:?} {:?}", body.get(url), body.get(title))
            }
            other => format!("{other:?}"),
        };
        out += &format!("  {}..{} {kind}\n", mark.start, mark.end);
    }
    out
}

/// The blocks of `text` as `who` reads them, and how many failed their check.
fn read(text: &str, who: Who) -> (String, u32) {
    let mut lines = Lines::default();
    lines.read(text);
    let mut out = String::new();
    let read = Parser::by(who).read(text, &lines, &mut |range, body| {
        out += &say(&text[range], body);
    });
    (out, read.faults)
}

fn same(text: &str, a: Who, b: Who) -> Result<(), String> {
    // Here comrak is no oracle; `tests/dialect.rs` has another one.
    if a == Who::Comrak && dialect::PASSED.iter().any(|end| text.contains(end)) {
        return Ok(());
    }
    let ((x, faults), (y, more)) = (read(text, a), read(text, b));
    if faults + more > 0 {
        return Err(format!("{faults} and {more} faults in {text:?}"));
    }
    if x == y {
        Ok(())
    } else {
        Err(format!("{text:?}\n{a:?}:\n{x}\n{b:?}:\n{y}"))
    }
}

fn on_any_text(seed: u64, cases: u32, a: Who, b: Who) {
    runner(seed, cases)
        .run(&any_text(), |text| same(&text, a, b).map_err(fail))
        .unwrap();
}

/// Both properties on all texts of up to four letters over some alphabets, and
/// `more`.
fn on_every_short_text(more: u32) {
    for (alphabet, longer) in [
        (&['$', 'a', ' ', '\u{a0}', '`', '\\'][..], 1),
        (&['*', '_', '~', 'a', ' ', '.'], 1),
        (&['[', ']', '(', ')', '!', 'a', '\\', '^'], 0),
        (&['<', '>', '!', '-', '?', 'a', '/', '"'], 0),
        (&['&', 'g', 't', ';', '#', '3', 'x'], 0),
    ] {
        for word in words(alphabet, 4 + longer + more) {
            // One definition for each kind of label.
            let text = format!("{word}\n\n[a]: /u\n[a!]: /v\n\n[^a]: n\n");
            same(&text, Who::Comrak, COMRAKS).unwrap();
            same(&text, DIALECTS, Who::Product).unwrap();
        }
    }
    for middle in words(&['w', '.', 'a', ':', '/', '_', '@', ')'], 3 + more) {
        for text in [
            format!("www.{middle}"),
            format!("http://a{middle}"),
            format!("(a@b.c{middle}"),
            format!("a{middle}xmpp:a@b.c/d"),
        ] {
            same(&text, Who::Comrak, COMRAKS).unwrap();
            same(&text, DIALECTS, Who::Product).unwrap();
        }
    }
}

#[test]
fn both_hold_on_every_short_text() {
    on_every_short_text(0);
}

#[test]
fn references_are_expanded_as_far_as_in_comrak() {
    // 100,000 bytes are allowed at least, and here 9 * 11,001.
    let url = "u".repeat(11_000);
    let text = format!("{}$\u{a0}x$\n\n[a]: {url} 't'\n", "[a] ".repeat(12));
    same(&text, Who::Comrak, COMRAKS).unwrap();
    let mut lines = Lines::default();
    lines.read(&text);
    let mut links = 0;
    Parser::default().read(&text, &lines, &mut |_, body| {
        let is_link = |kind: &MarkKind| matches!(kind, MarkKind::Link { .. });
        links += body.marks.iter().filter(|m| is_link(&m.kind)).count();
    });
    assert_eq!(links, 9);
}

/// comrak numbers the footnotes too, but only by its own reading.
#[test]
fn footnotes_have_the_numbers_of_comrak() {
    let compared = Cell::new(0);
    const LABELS: &[&str] = &[
        "[^a]",
        "[^b]",
        "[^c]",
        "[^A]",
        "\n\n",
        "\n\n[^a]: ",
        "\n\n[^b]: ",
        "\n\n[^c]: ",
    ];
    let texts = prop::collection::vec(prop::sample::select(LABELS), 0..12);
    runner(0x6a_0017, 20_000)
        .run(&texts, |pieces| {
            // A second definition of a label is shown as source, with all in it.
            let twice = |p: &&'static str| {
                p.ends_with(": ") && pieces.iter().filter(|q| *q == p).count() > 1
            };
            if pieces.iter().any(twice) {
                return Ok(());
            }
            let text = pieces.concat();
            let arena = Arena::new();
            let root = comrak::parse_document(&arena, &text, &dialect::options());
            let mut want = Vec::new();
            for node in root.descendants() {
                if let NodeValue::FootnoteReference(note) = &node.data().value {
                    want.push(note.ix);
                }
            }
            let mut lines = Lines::default();
            lines.read(&text);
            let mut have = Vec::new();
            let mut defined = Vec::new();
            Parser::default().read(&text, &lines, &mut |_, body| {
                for (_, what) in body.spans() {
                    if let What::Footnote { number, .. } = what {
                        have.push(number);
                    }
                }
                for container in &body.path {
                    if let Within::Footnote { number, .. } = container.kind
                        && container.opens
                    {
                        defined.push(number);
                    }
                }
            });
            prop_assert_eq!(&have, &want, "{:?}", text);
            // A definition has the number of its references.
            for number in defined.into_iter().flatten() {
                prop_assert!(want.contains(&number), "{:?}", text);
            }
            compared.set(compared.get() + have.len());
            Ok(())
        })
        .unwrap();
    assert!(compared.get() > 10_000, "{compared:?}");
}

#[test]
fn by_comraks_rules_it_reads_as_comrak() {
    on_any_text(0x6a_0011, 30_000, Who::Comrak, COMRAKS);
}

#[test]
fn the_product_reads_as_the_reader() {
    on_any_text(0x6a_0012, 30_000, DIALECTS, Who::Product);
}

/// Pieces that mean something inside a line.
const INLINE: &[&str] = &[
    "a",
    "B",
    "1",
    " ",
    "  ",
    "\t",
    "\n",
    "\n",
    "  \n",
    "\\",
    "\\\n",
    "\u{a0}",
    "\u{3000}",
    "\u{b}",
    "é",
    "中",
    "。",
    "€",
    "\0",
    "$",
    "$",
    "$",
    "$$",
    "`",
    "`",
    "``",
    "$`",
    "`$",
    "*",
    "*",
    "**",
    "***",
    "_",
    "__",
    "~",
    "~~",
    "~~~",
    "[",
    "[",
    "![",
    "]",
    "]",
    "](",
    "](u)",
    ")",
    "(",
    "[]",
    "[a]",
    "[$ a]",
    "[^a]",
    "[^$]",
    "^",
    "<",
    ">",
    "<u v>",
    "\"",
    "'",
    " \"t\")",
    " 't\\'')",
    " (t))",
    "&amp;",
    "&",
    ";",
    "&lt",
    "&#36;",
    "<b>",
    "</b >",
    "<b c=d e='f' g>",
    "<b c=\"",
    "/>",
    "<!--",
    "-->",
    "--",
    "<!-->",
    "<!X ",
    "<![CDATA[",
    "]]>",
    "<?",
    "?>",
    "<br />",
    "\\(",
    "\\)",
    "\\[",
    "\\]",
    "|",
    "\\|",
    "http://",
    "ftp://",
    "HTTPS://",
    "://",
    "www.",
    "a.b",
    "a_b.c",
    ".",
    "..",
    "/",
    "?",
    ",",
    ":",
    "@",
    "x@y.zz",
    "mailto:",
    "xmpp:",
    "-",
    "+",
    "<http:",
    "<a@b.c>",
    "<ab:&amp;$>",
    "!",
    "#",
    "=",
    "[x] ",
];

/// What stands before the first line of a paragraph, and before the others.
/// The last form of a later line leaves something out: the line is lazy.
const PLACES: &[(&str, &[&str])] = &[
    ("", &["", " "]),
    ("> ", &["> ", ">", ">\t", ""]),
    ("- ", &["  ", "\t", ""]),
    ("-   ", &["    ", "  ", " "]),
    ("- [x] ", &["  ", "   ", ""]),
    ("12) > ", &["    > ", "    >", "\t> ", "    ", "> "]),
    (
        "> - [ ] a\n>\n>   > ",
        &[">   > ", ">   >", ">\t> ", ">  >", "> ", ""],
    ),
    ("-\t[ ] a\n\n\t> ", &["\t> ", "    > ", "  > ", "\t", ""]),
    ("-   [ ] a\n\n       > ", &["       > ", "    > "]),
    ("- - 1. ", &["       ", "    ", ""]),
    ("[^n]: ", &["    ", "\t", "  "]),
    ("[^n]: > ", &["    > ", "\t>", "    ", ""]),
    ("# ", &[""]),
    ("### ", &[" "]),
    ("|h|\n|-|\n|", &["|"]),
    ("[r]: /u\n", &["", "  "]),
];

fn in_place() -> impl Strategy<Value = String> {
    let pieces = prop::collection::vec(prop::sample::select(INLINE), 0..24);
    let places = prop::sample::select(PLACES);
    let ends = (
        prop::sample::select(&["", " #", " ##\n", "|", "\n===", "\n---\n", "\n|a|\n|-|\n"][..]),
        prop::sample::select(&["\n", "\r\n", "\r"][..]),
        any::<u64>(),
    );
    (pieces, places, ends).prop_map(|(pieces, (first, later), (last, line_end, mut dice))| {
        // A byte order mark has no width.
        let mark = if dice >> 61 == 0 { "\u{feff}" } else { "" };
        let mut text = mark.to_owned() + first;
        for piece in pieces.into_iter().chain([last]) {
            let mut parts = piece.split('\n');
            text += parts.next().unwrap_or_default();
            for part in parts {
                text.push('\n');
                text += later[dice as usize % later.len()];
                dice = dice.rotate_right(7);
                text += part;
            }
        }
        text += "\n\n[a]: /u 't'\n[$ a]: <v>\n\n[^a]: n\n\n[^$]: [^a]\n";
        text.replace('\n', line_end)
    })
}

fn in_any_place(seed: u64, cases: u32, a: Who, b: Who) {
    runner(seed, cases)
        .run(&in_place(), |text| same(&text, a, b).map_err(fail))
        .unwrap();
}

#[test]
fn by_comraks_rules_it_reads_as_comrak_in_every_place() {
    in_any_place(0x6a_0013, 30_000, Who::Comrak, COMRAKS);
}

#[test]
fn the_product_reads_as_the_reader_in_every_place() {
    in_any_place(0x6a_0014, 30_000, DIALECTS, Who::Product);
}

/// Bytes that the reader looks at in all of `text`.
fn steps(text: &str, rules: Rules) -> usize {
    let mut lines = Lines::default();
    lines.read(text);
    let read = Parser::by(Who::Reader(rules)).read(text, &lines, &mut |_, _| {});
    read.steps
}

/// A piece is repeated, and another one after it, so that what the first opens
/// may be nested and closed.
#[test]
fn reading_is_linear_in_repeated_pieces() {
    let some = |n| prop::collection::vec(prop::sample::select(INLINE), n);
    let cases = (some(0..4), some(1..7), some(0..4), some(0..3), some(0..4));
    let checked = |parts: &[String; 5]| {
        let [before, first, middle, second, after] = parts;
        let work = |n: usize| {
            let (first, second) = (first.repeat(n), second.repeat(n));
            let text = format!("a{before}{first}{middle}{second}{after}\n\n[a]: /u\n");
            (steps(&text, Rules::Dialect), text.len())
        };
        let ((small, _), (large, len)) = (work(100), work(400));
        // A pass over all of the rest at every piece would be 16 times as much.
        (large <= 6 * small + 4000 && large <= 200 * len)
            .then_some(())
            .ok_or_else(|| format!("{parts:?}: {small} and {large}"))
    };
    for (first, second) in [("[", "]"), ("![", "]"), ("[a", "][a]"), ("*a", "a*")] {
        let parts = ["", first, "a", second, ""].map(str::to_owned);
        checked(&parts).unwrap();
    }
    runner(0x6a_0015, 10_000)
        .run(&cases, |(a, b, c, d, e)| {
            checked(&[a, b, c, d, e].map(|part| part.concat())).map_err(fail)
        })
        .unwrap();
}

/// The two properties say nothing about what the texts do not hold.
#[test]
fn the_texts_hold_every_construct() {
    let (mut met, mut marks) = (HashMap::new(), HashMap::new());
    let mut again = 0;
    for texts in [any_text().boxed(), in_place().boxed()] {
        let mut runner = runner(0x6a_0016, 1);
        for _ in 0..20_000 {
            let text = texts.new_tree(&mut runner).unwrap().current();
            let mut lines = Lines::default();
            lines.read(&text);
            let read = Parser::default().read(&text, &lines, &mut |_, body| {
                for (_, what) in body.spans() {
                    *met.entry(discriminant(&what)).or_insert(0) += 1;
                }
                for mark in &body.marks {
                    *marks.entry(discriminant(&mark.kind)).or_insert(0) += 1;
                }
            });
            again += read.again;
        }
    }
    let s = Body::default().intern("");
    let (url, title) = (s, s);
    for what in [
        What::Decoded(s),
        What::Break(Break::Hard),
        What::Math {
            display: false,
            tex: s,
        },
        What::Footnote {
            label: s,
            number: 1,
        },
        What::Comment,
    ] {
        assert!(met.get(&discriminant(&what)) > Some(&1000), "{what:?}");
    }
    for kind in [
        MarkKind::Emph,
        MarkKind::Strong,
        MarkKind::Strike,
        MarkKind::Code,
        MarkKind::Html,
        MarkKind::Link { url, title },
        MarkKind::Image { url, title },
    ] {
        assert!(marks.get(&discriminant(&kind)) > Some(&100), "{kind:?}");
    }
    assert!(again > 4000, "{again}");
}

#[test]
#[ignore = "heavy: run in release at acceptance"]
fn heavy_readers_agree() {
    const CASES: u32 = 3_000_000;
    on_every_short_text(1);
    on_any_text(0x6a_1011, CASES, Who::Comrak, COMRAKS);
    on_any_text(0x6a_1012, CASES, DIALECTS, Who::Product);
    in_any_place(0x6a_1013, CASES, Who::Comrak, COMRAKS);
    in_any_place(0x6a_1014, CASES, DIALECTS, Who::Product);
}
