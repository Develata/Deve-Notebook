//! Units of text against rows that are known, and against a plain second way to
//! find them.

use proptest::{prelude::*, test_runner::RngSeed};

use super::{
    rows::{Filled, fill, in_sight, needs},
    shape::{Kind, LONGEST, plain_text, shape},
    *,
};
use crate::{fonts::Wanted, tests::font};

/// Signs at a size of 10: a blank is 2.5 wide, a Latin letter 5, a Hebrew one 6,
/// a Chinese one 10, punctuation 3.
const SIZE: f32 = 10.0;

fn fonts() -> Fonts {
    Fonts::new(font::fonts()).unwrap()
}

fn text_type(fonts: &mut Fonts) -> WantedId {
    fonts.wanted(&Wanted {
        family: "Text".into(),
        weight: 400,
        slanted: false,
    })
}

fn run(start: usize, wanted: WantedId) -> Run {
    Run {
        start: start as u32,
        wanted,
        size: SIZE,
        raise: 0.0,
        style: Style::default(),
    }
}

/// The objects of a text: every U+FFFC, each `width` wide.
fn objects(text: &str, width: f32) -> Vec<Extent> {
    let at = |(at, _)| Extent {
        at: at as u32,
        width,
    };
    text.match_indices(OBJECT).map(at).collect()
}

fn room(width: f32) -> Space {
    Space {
        at: 0,
        left: 0.0,
        width,
        align: Align::None,
        tab: 10.0,
        hang: 0,
        beside: 0.0,
        behind: 0.0,
    }
}

fn lay_out(fonts: &mut Fonts, unit: &Unit<'_>, width: f32, out: &mut Sheet) {
    super::shape(fonts, unit).place(&room(width), out);
}

fn sheet(fonts: &mut Fonts, text: &str, width: f32) -> Sheet {
    let runs = [run(0, text_type(fonts))];
    let objects = objects(text, 20.0);
    let unit = Unit {
        text,
        runs: &runs,
        objects: &objects,
    };
    let mut out = Sheet::default();
    lay_out(fonts, &unit, width, &mut out);
    check(text, &out);
    out
}

/// The invariants of a sheet with one unit.
fn check(text: &str, sheet: &Sheet) {
    let mut at = 0;
    let mut cells = 0;
    for (i, row) in sheet.rows.iter().enumerate() {
        assert_eq!(row.text.start, at, "{text:?}: the rows follow each other");
        at = row.text.end;
        assert_eq!(row.cells.start, cells);
        cells = row.cells.end;
        let cells = &sheet.cells[row.cells.start as usize..row.cells.end as usize];
        assert_eq!(cells.is_empty(), row.text.is_empty());
        assert!(cells.first().is_none_or(|c| c.start == row.text.start));
        assert!(cells.is_sorted_by(|a, b| a.start < b.start), "{text:?}");
        assert!(cells.last().is_none_or(|c| c.start < row.text.end));
        assert!(cells.iter().all(|c| c.left <= c.right));
        assert_eq!(row.soft, i + 1 < sheet.rows.len());
    }
    assert_eq!(at as usize, text.len());
}

/// The text of each row, in the order of the text.
fn rows(text: &str, width: f32) -> Vec<String> {
    let sheet = sheet(&mut fonts(), text, width);
    let row = |r: &Row| text[r.text.start as usize..r.text.end as usize].to_owned();
    sheet.rows.iter().map(row).collect()
}

/// The text of each row as one sees it from left to right.
fn seen(text: &str, width: f32) -> Vec<String> {
    let sheet = sheet(&mut fonts(), text, width);
    let row = |row: &Row| {
        let cells = &sheet.cells[row.cells.start as usize..row.cells.end as usize];
        let ends = cells.iter().skip(1).map(|c| c.start).chain([row.text.end]);
        let mut cells: Vec<_> = cells.iter().zip(ends).collect();
        cells.sort_by(|a, b| a.0.left.total_cmp(&b.0.left));
        let cells = cells.into_iter();
        cells
            .map(|(c, end)| &text[c.start as usize..end as usize])
            .collect()
    };
    sheet.rows.iter().map(row).collect()
}

#[test]
fn a_row_ends_after_blanks_and_between_words() {
    // Two letters are 10 wide.
    assert_eq!(rows("ab cd", 12.0), ["ab ", "cd"]);
    // cosmic-text gives a row with one blank here and loses two of them.
    assert_eq!(rows("ab    cd", 12.0), ["ab    ", "cd"]);
    assert_eq!(rows("ab cd", 22.5), ["ab cd"]);
    assert_eq!(rows("ab cd", 22.4), ["ab ", "cd"]);
    assert_eq!(rows("ab cd   ", 22.5), ["ab cd   "]);
    assert_eq!(rows("", 12.0), [""]);
    assert_eq!(rows("   ", 0.0), ["   "]);
    // UAX 14: after a hyphen, between two Chinese characters, but not before
    // punctuation and not at a blank that holds.
    assert_eq!(rows("ab-cd", 14.0), ["ab-", "cd"]);
    assert_eq!(rows("中文字", 20.0), ["中文", "字"]);
    assert_eq!(rows("中文，字", 20.0), ["中", "文，", "字"]);
    assert_eq!(rows("ab cd\u{a0}ef", 24.0), ["ab ", "cd\u{a0}ef"]);
}

/// Also beside a blank of the other kind it is a part of its word: it has a
/// width at the end of a row and no row ends behind it.
#[test]
fn a_protected_blank_belongs_to_its_word() {
    for blank in ['\u{a0}', '\u{2007}', '\u{202f}'] {
        // `aa b` is 17.5 wide.
        let rows = rows(&format!("aa b{blank} c"), 18.0);
        assert_eq!(rows[0], "aa ", "{blank:?}");
    }
    assert_eq!(rows("aa b  c", 18.0), ["aa b  ", "c"]);
}

/// A sign that no font has is a box, so it is seen and can be hit.
#[test]
fn a_sign_without_a_font_has_a_width() {
    let sheet = sheet(&mut fonts(), "a\u{10ffff}b", 100.0);
    let places: Vec<_> = sheet.cells.iter().map(|c| (c.left, c.right)).collect();
    assert_eq!(places, [(0.0, 5.0), (5.0, 11.0), (11.0, 16.0)]);
}

#[test]
fn a_long_word_begins_a_row_and_is_cut() {
    assert_eq!(rows("a bcdefg", 16.0), ["a ", "bcd", "efg"]);
    assert_eq!(rows("abcdefg h", 16.0), ["abc", "def", "g h"]);
    assert_eq!(rows("abc", 0.0), ["a", "b", "c"]);
    // Neither a ligature nor a letter with its mark is cut.
    assert_eq!(rows("fifi", 10.0), ["fi", "fi"]);
    assert_eq!(rows("e\u{301}e\u{301}", 5.0), ["e\u{301}", "e\u{301}"]);
}

#[test]
fn no_row_ends_inside_of_a_word_of_two_directions() {
    // cosmic-text ends a row between b and א.
    assert_eq!(rows("x abאב", 25.0), ["x ", "abאב"]);
    assert_eq!(rows("ab אב", 14.0), ["ab ", "אב"]);
    // UAX 9 puts the blank with the row that it ends.
    assert_eq!(rows("אב ab", 14.0), ["אב ", "ab"]);
    assert_eq!(rows("ab\u{a0}אב cd", 25.0), ["ab\u{a0}אב ", "cd"]);
}

#[test]
fn signs_of_code_stay_together() {
    assert_eq!(rows("a?b", 9.0), ["a?", "b"]);
    assert_eq!(rows("a?=b", 12.0), ["a?=", "b"]);
}

#[test]
fn a_formula_is_a_letter_without_a_direction() {
    // 20 wide.
    let x = OBJECT.to_string();
    let with = |s: &str| s.replace('$', &x);
    let same = |text: &str, width: f32, want: &[&str]| {
        let want: Vec<_> = want.iter().map(|w| with(w)).collect();
        assert_eq!(rows(&with(text), width), want, "{text}");
    };
    same("a $, b", 26.0, &["a ", "$, ", "b"]);
    same("a ($) b", 26.0, &["a ", "($) ", "b"]);
    // After the hyphen a row may end, as in TeX.
    same("a $-th b", 30.0, &["a ", "$-", "th b"]);
    same("a $$ b", 40.0, &["a ", "$$ ", "b"]);
    same("中$文", 30.0, &["中$", "文"]);
    assert_eq!(seen(&with("אב $ גד"), 100.0), [with("דג $ בא")]);
    assert_eq!(seen(&with("ab $ גד"), 100.0), [with("ab $ דג")]);
    // A mark behind it is a grapheme of its own.
    let text = with("$\u{301}a");
    let sheet = sheet(&mut fonts(), &text, 100.0);
    assert_eq!(sheet.cells.len(), 3);
    assert_eq!(sheet.objects, [Placed { object: 0, x: 0.0 }]);
    // One that somebody typed is no object.
    let mut fonts = fonts();
    let runs = [run(0, text_type(&mut fonts))];
    let unit = Unit {
        text: &x,
        runs: &runs,
        objects: &[],
    };
    let mut out = Sheet::default();
    lay_out(&mut fonts, &unit, 100.0, &mut out);
    assert_eq!((out.objects.len(), out.glyphs[0].id), (0, 0));
}

#[test]
fn a_row_is_seen_in_its_order() {
    assert_eq!(seen("ab אבג cd", 100.0), ["ab גבא cd"]);
    assert_eq!(seen("אבג ab דה", 100.0), ["הד ab גבא"]);
    assert_eq!(seen("אבג 12 דה", 100.0), ["הד 12 גבא"]);
    // Broken first, then ordered.
    assert_eq!(seen("ab אב גד", 27.0), ["ab בא ", "דג"]);
    // The blank at the end follows the unit and not the word.
    let mut fonts = fonts();
    let one = sheet(&mut fonts, "אב cd ef", 26.0);
    let row = &one.rows[0];
    assert_eq!((row.left, row.right, row.rtl), (1.5, 26.0, true));
    let left: Vec<_> = one.cells[..6].iter().map(|c| (c.left, c.right)).collect();
    // א at the right edge, ב, a blank, c and d from left to right. The blank at
    // the end does not stand out of the text.
    assert_eq!(left[0], (20.0, 26.0));
    assert_eq!(left[1], (14.0, 20.0));
    assert_eq!(left[2], (11.5, 14.0));
    assert_eq!(left[3], (1.5, 6.5));
    assert_eq!(left[4], (6.5, 11.5));
    assert_eq!(left[5], (0.0, 1.5));
}

#[test]
fn a_tab_goes_to_the_next_stop() {
    let sheet = sheet(&mut fonts(), "a\tbcd\t\te", 200.0);
    let lefts: Vec<_> = sheet.cells.iter().map(|c| c.left).collect();
    assert_eq!(lefts, [0.0, 5.0, 10.0, 15.0, 20.0, 25.0, 30.0, 40.0]);
    // In a row of its own it counts from there.
    let sheet = super::tests::sheet(&mut fonts(), "abcdef a\tb", 31.0);
    let last = sheet.cells.last().unwrap();
    assert_eq!((sheet.rows.len(), last.left), (2, 10.0));
    // No row ends before a comma or a mark, but a tab is a tab there too.
    let sheet = super::tests::sheet(&mut fonts(), "a\t,b\t\u{301}", 200.0);
    let lefts: Vec<_> = sheet.cells.iter().map(|c| c.left).collect();
    assert_eq!(lefts, [0.0, 5.0, 10.0, 13.0, 18.0, 20.0]);
    assert_eq!(rows("ab\t,c", 22.0), ["ab\t", ",c"]);
    assert_eq!(rows("ab c\t,", 13.0), ["ab ", "c\t,"]);
    // Where the last word begins the tab is 2.5 wide, and 5 in a row of its own.
    let mut fonts = fonts();
    let runs = [run(0, text_type(&mut fonts))];
    let unit = Unit {
        text: "ab c\t,",
        runs: &runs,
        objects: &[],
    };
    let needs = super::shape(&mut fonts, &unit).needs(0, 10.0);
    assert_eq!((needs.least.floor(), needs.most.floor()), (13.0, 23.0));
}

#[test]
fn a_ligature_has_a_cell_for_each_letter() {
    let sheet = sheet(&mut fonts(), "afi", 100.0);
    assert_eq!(sheet.glyphs.len(), 2);
    let cells: Vec<_> = sheet.cells.iter().map(|c| (c.left, c.right)).collect();
    assert_eq!(cells, [(0.0, 5.0), (5.0, 9.0), (9.0, 13.0)]);
    let sheet = super::tests::sheet(&mut fonts(), "e\u{301}a", 100.0);
    assert_eq!(sheet.cells.len(), 2);
}

#[test]
fn a_run_has_its_own_size_and_place() {
    let mut fonts = fonts();
    let wanted = text_type(&mut fonts);
    let small = Run {
        size: 5.0,
        raise: 4.0,
        style: Style::LINK,
        ..run(1, wanted)
    };
    let runs = [run(0, wanted), small, run(2, wanted)];
    let unit = Unit {
        text: "a1b",
        runs: &runs,
        objects: &[],
    };
    let mut out = Sheet::default();
    lay_out(&mut fonts, &unit, 100.0, &mut out);
    let glyphs = out.glyphs.iter().map(|g| (g.x, g.y, g.size, g.style.0));
    let want = [(0.0, 0.0, 10.0, 0), (5.0, 4.0, 5.0, 4), (7.5, 0.0, 10.0, 0)];
    assert_eq!(glyphs.collect::<Vec<_>>(), want);
}

/// cosmic-text panics if a character separates two paragraphs of different
/// directions. It is given none, whatever the text.
#[test]
fn nothing_in_a_text_is_a_paragraph_for_cosmic_text() {
    let mut fonts = fonts();
    for c in '\0'..='\u{ffff}' {
        let line = fonts.words(&plain_text(&format!("a{c}ב")));
        assert!(!line.rtl, "{c:?}");
    }
    // The control: with these seven it would have.
    for c in [
        '\n', '\r', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2029}',
    ] {
        let text = format!("a{c}ב");
        assert_eq!(rows(&text, 100.0).len(), 1);
        let mut fonts = super::tests::fonts();
        let read = std::panic::AssertUnwindSafe(move || fonts.words(&text).rtl);
        assert!(std::panic::catch_unwind(read).is_err(), "{c:?}");
    }
}

/// The order from left to right, by the nesting of the levels and not by
/// reversing.
fn nested(levels: &[u8], from: usize, level: u8, out: &mut Vec<usize>) {
    let mut parts: Vec<Vec<usize>> = Vec::new();
    let mut at = 0;
    while at < levels.len() {
        let deeper = levels[at..].iter().take_while(|l| **l > level).count();
        let mut part = Vec::new();
        if deeper == 0 {
            part.push(from + at);
            at += 1;
        } else {
            nested(&levels[at..at + deeper], from + at, level + 1, &mut part);
            at += deeper;
        }
        parts.push(part);
    }
    if level % 2 == 1 {
        parts.reverse();
    }
    out.extend(parts.into_iter().flatten());
}

/// The rows by trying every end, longest first.
fn plainly(
    widths: &[f64],
    ends: &[usize],
    blanks: &[bool],
    width: f64,
    beside: f64,
) -> Vec<Filled> {
    if widths.is_empty() {
        let (clusters, blanks) = (0..0, 0);
        return vec![Filled {
            clusters,
            blanks,
            width: 0.0,
        }];
    }
    let mut rows = Vec::new();
    let mut from = 0;
    loop {
        let row = |end: usize| {
            let blank = blanks[from..end].iter().rev().take_while(|b| **b).count();
            let blanks = end - blank;
            Filled {
                clusters: from..end,
                blanks,
                width: widths[from..blanks].iter().sum(),
            }
        };
        let room = if from == 0 { width + beside } else { width };
        let fits = |row: &Filled| row.width <= room;
        let whole = ends.iter().rev().filter(|e| **e > from).map(|e| row(*e));
        let cut = (from + 1..=widths.len()).rev().map(row);
        let row = whole
            .into_iter()
            .find(fits)
            .or_else(|| cut.into_iter().find(fits));
        // One cluster that is too wide, and the blanks behind it.
        let row = row.unwrap_or_else(|| {
            let blank = blanks[from + 1..].iter().take_while(|b| **b).count();
            Filled {
                clusters: from..from + 1 + blank,
                blanks: from + 1,
                width: widths[from],
            }
        });
        from = row.clusters.end;
        rows.push(row);
        if from == widths.len() {
            return rows;
        }
    }
}

fn config() -> ProptestConfig {
    ProptestConfig {
        cases: 600,
        rng_seed: RngSeed::Fixed(0x6a03),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn rows_are_as_full_as_they_can_be(
        text in "[ab  \u{5d0}\u{5d1}中，\\-!.\u{fffc}\u{a0}\u{301}fi]{0,24}",
        width in 0u8..60,
        beside in 0u8..30,
    ) {
        let mut fonts = fonts();
        let (width, beside) = (f32::from(width), f32::from(beside));
        sheet(&mut fonts, &text, width);
        let runs = [run(0, text_type(&mut fonts))];
        let objects = objects(&text, 20.0);
        let unit = Unit { text: &text, runs: &runs, objects: &objects, };
        let mut shaped = shape(&mut fonts, &unit);
        let filled = fill(&mut shaped, width, beside, 10.0);
        let widths: Vec<_> = shaped.clusters.iter().map(|c| f64::from(c.width)).collect();
        let mut blanks = vec![false; widths.len()];
        let mut ends = Vec::new();
        let mut from = 0;
        for word in &shaped.words {
            if word.opens && !word.blank {
                ends.push(from);
            }
            blanks[from..word.end as usize].fill(word.blank);
            from = word.end as usize;
        }
        ends.push(widths.len());
        prop_assert_eq!(&filled, &plainly(&widths, &ends, &blanks, width.into(), beside.into()));

        // What it needs is enough, and hardly less is not.
        let needs = needs(&shaped, 0, 10.0);
        let rows = |width: f64| plainly(&widths, &ends, &blanks, width, 0.0);
        let (least, most) = (f64::from(needs.least), f64::from(needs.most));
        // Blanks alone take no width. A tab depends on what is before it.
        let one = rows(f64::INFINITY)[0].width;
        prop_assert!((one..=one + 1.0 / 32.0).contains(&most), "{:?}", needs);
        prop_assert!(least <= most);
        prop_assert_eq!(rows(most).len(), 1);
        let is_cut = |width| {
            let rows = rows(width);
            let mut rows = rows.iter();
            rows.any(|row| !ends.contains(&row.clusters.end) || row.width > width)
        };
        prop_assert!(!is_cut(least));
        prop_assert!(least < 1.0 || is_cut(least - 1.0 / 16.0));
        prop_assert_eq!(
            shaped.clusters.iter().filter(|c| matches!(c.kind, Kind::Object(_))).count(),
            objects.len()
        );
    }

    /// A row alone ends between two clusters, as late as its mark allows. What is
    /// kept has the glyphs and the levels that it has in all of the text.
    #[test]
    fn one_row_is_cut_as_late_as_the_mark_allows(
        text in "[ab \t\u{5d0}\u{5d1}中，!.\u{301}fi]{0,24}",
        width in 0u16..300,
    ) {
        let mut fonts = fonts();
        let width = f32::from(width) / 4.0;
        let runs = [run(0, text_type(&mut fonts))];
        let mut shaped = |text| shape(&mut fonts, &Unit { text, runs: &runs, objects: &[] });
        let mut all = shaped(&text);
        // Gives the tabs their widths.
        fill(&mut all, f32::INFINITY, 0.0, 10.0);
        // 3 wide.
        let mark = Shaped(shaped("-"));
        let sign = mark.0.glyphs[0].id;
        let mut out = Sheet::default();
        let [natural, drawn] =
            Shaped(all.clone()).place_in_one(width, 10.0, || mark, &mut out);
        let widths: Vec<_> = all.clusters.iter().map(|c| c.width).collect();
        let sum = |n: usize| widths[..n].iter().sum::<f32>();
        prop_assert_eq!(natural, sum(widths.len()));
        let (kept, end) = match natural <= width {
            true => (widths.len(), 0.0),
            false if width < 3.0 => {
                prop_assert_eq!((out, drawn), (Sheet::default(), 0.0));
                return Ok(());
            }
            false => ((0..widths.len()).rfind(|n| sum(*n) + 3.0 <= width).unwrap(), 3.0),
        };
        let row = &out.rows[0];
        prop_assert!(out.cells.iter().all(|c| 0.0 <= c.left && c.right <= drawn));
        prop_assert_eq!(drawn, if end == 0.0 { natural } else { sum(kept) + end });
        prop_assert!(drawn <= width);
        prop_assert_eq!(row.text.end, all.clusters.get(kept).map_or(all.len, |c| c.start));
        prop_assert!(text.is_char_boundary(row.text.end as usize));
        let glyphs: Vec<_> = out.glyphs.iter().map(|g| g.id).collect();
        let mut want: Vec<_> = all.clusters[..kept]
            .iter()
            .flat_map(|c| &all.glyphs[c.glyphs.start as usize..c.glyphs.end as usize])
            .map(|g| g.id)
            .collect();
        if end > 0.0 {
            want.push(sign);
            let at = if all.rtl { 0.0 } else { sum(kept) };
            prop_assert_eq!(out.glyphs.last().unwrap().x, at);
            // Each cluster in its place among those that are kept.
            let levels: Vec<_> = all.clusters[..kept].iter().map(|c| c.level).collect();
            let mut order = Vec::new();
            nested(&levels, 0, 0, &mut order);
            let mut x = if all.rtl { end } else { 0.0 };
            for i in order {
                let cluster = &all.clusters[i];
                let cells = &out.cells[..row.cells.end as usize];
                let ends = all.clusters.get(i + 1).map_or(all.len, |c| c.start);
                let own = cells.iter().filter(|c| (cluster.start..ends).contains(&c.start));
                let left = own.map(|c| c.left).fold(f32::INFINITY, f32::min);
                prop_assert!((left - x).abs() < 0.01, "{} {}", left, x);
                x += cluster.width;
            }
        }
        prop_assert_eq!(glyphs, want);
    }

    #[test]
    fn the_order_follows_the_levels(levels in prop::collection::vec(0u8..5, 0..12)) {
        let (mut order, mut want) = (Vec::new(), Vec::new());
        in_sight(&levels, &mut order);
        nested(&levels, 0, 0, &mut want);
        prop_assert_eq!(order, want);
    }

    #[test]
    fn visual_steps_visit_clusters_in_paint_order(
        clusters in prop::collection::vec((0u8..=126, 1usize..5), 0..16)
    ) {
        // Even if the coordinates tell us nothing at all. A second reader
        // orders clusters first, then walks each ligature in its direction.
        let mut cells = Vec::new();
        let mut parts = Vec::new();
        let mut levels = Vec::new();
        for (level, count) in clusters {
            let first = cells.len();
            for _ in 0..count {
                cells.push(Cell { start: cells.len() as u32, left: 0.0, right: 0.0, level });
            }
            let mut part: Vec<_> = (first..cells.len()).collect();
            if level % 2 == 1 {
                part.reverse();
            }
            parts.push(part);
            levels.push(level);
        }
        let mut order = Vec::new();
        nested(&levels, 0, 0, &mut order);
        let want: Vec<_> = order.iter().flat_map(|i| parts[*i].iter().copied()).collect();
        prop_assert_eq!(Cell::visual_order(&cells), want);
    }

    /// Whatever the text, nothing panics, and the invariants hold.
    #[test]
    fn any_text_has_rows(text in "\\PC{0,20}|(?s).{0,20}", width in 0f32..100.0) {
        let text = text.replace(['\n', '\0'], " ");
        sheet(&mut fonts(), &text, width);
    }
}

/// Four times the words, formulas and styles are four times the work. For
/// cosmic-text alone it would be sixteen times.
#[test]
fn the_work_grows_with_the_text() {
    let work = |n: usize| {
        let mut fonts = fonts();
        let wanted = text_type(&mut fonts);
        let bold = fonts.wanted(&Wanted {
            family: "Text".into(),
            weight: 700,
            slanted: false,
        });
        let text = format!("ab cd {OBJECT} ").repeat(n);
        let part = text.len() / n;
        let runs: Vec<_> = (0..n)
            .flat_map(|i| [run(i * part, wanted), run(i * part + 3, bold)])
            .collect();
        let objects = objects(&text, 20.0);
        let unit = Unit {
            text: &text,
            runs: &runs,
            objects: &objects,
        };
        let mut out = Sheet::default();
        lay_out(&mut fonts, &unit, 100.0, &mut out);
        let work = fonts.work();
        (work.shaped, work.bytes)
    };
    // ab, cd and three blanks.
    assert_eq!(work(100), (500, 700));
    assert_eq!(work(400), (2000, 2800));
}

/// Also if no face has a mark of any letter, and cosmic-text looks for them all:
/// in one word, in many graphemes or in one alone.
#[test]
fn the_search_for_missing_marks_grows_with_the_text() {
    let mut list = font::fonts();
    // They have the first character of a grapheme and lack the others.
    for (name, c) in [("Arabic", '\u{600}'), ("Hangul", '\u{1100}')] {
        list.push(font::Made::new(name, [(c, 500)]).font());
    }
    let steps = |first: &str, piece: &str, n: usize| {
        let mut fonts = Fonts::new(list.clone()).unwrap();
        let runs = [run(0, text_type(&mut fonts))];
        let text = first.to_owned() + &piece.repeat(n);
        let unit = Unit {
            text: &text,
            runs: &runs,
            objects: &[],
        };
        let mut out = Sheet::default();
        lay_out(&mut fonts, &unit, 100.0, &mut out);
        // What is shaped at once is no longer than two times the limit.
        let most = 2 * LONGEST as u64 * text.len() as u64;
        assert!(fonts.work().steps <= most, "{first:?} {piece:?} {n}");
        (fonts.work().steps, out)
    };
    let (once, sheet) = steps("", "a\u{1ab0}", LONGEST);
    assert_eq!(steps("", "a\u{1ab0}", 4 * LONGEST).0, 4 * once);
    // Letters with a box for each mark.
    assert_eq!(sheet.cells.len(), LONGEST);
    assert_eq!(sheet.glyphs.iter().filter(|g| g.id == 0).count(), LONGEST);
    for (first, piece) in [
        ("\u{600}", "\u{605}"),
        ("\u{1100}", "\u{a960}"),
        ("a", "\u{1ab0}"),
        ("", "a"),
    ] {
        let grapheme = |n: usize| steps(first, piece, n).1;
        let few = grapheme(10);
        assert!(few.glyphs.len() > 1, "{first:?} {piece:?}");
        // One box for all of it, but for letters alone.
        let many = grapheme(4 * LONGEST);
        assert!(many.glyphs.len() == 1 || piece == "a");
        assert_eq!(many.cells.len() == 1, piece != "a");
    }
}

/// A word that is longer than what is shaped at once: each letter is where it
/// would be, and a ligature on the border is two letters.
#[test]
fn a_very_long_word_is_shaped_in_parts() {
    let text = "a".repeat(LONGEST - 1) + "fifi";
    let sheet = sheet(&mut fonts(), &text, f32::INFINITY);
    // `fi` is 8 wide, and `f` and `i` are 5 each.
    let at = 5.0 * (LONGEST - 1) as f32;
    let last = &sheet.cells[LONGEST - 1..];
    let places: Vec<_> = last.iter().map(|c| (c.left - at, c.right - at)).collect();
    let want = [(0.0, 5.0), (5.0, 10.0), (10.0, 14.0), (14.0, 18.0)];
    assert_eq!(places, want);
}

/// Added in another order, `f32` would put the last letter 12 further right.
#[test]
fn a_long_row_of_two_directions_keeps_to_its_width() {
    let mut fonts = fonts();
    let runs = [Run {
        size: 6.0,
        ..run(0, text_type(&mut fonts))
    }];
    let text = "\u{5d0}".repeat(9_000) + &"a".repeat(11_000);
    let mut shaped = |text: &str| {
        let (runs, objects) = (&runs[..], &[][..]);
        let unit = Unit {
            text,
            runs,
            objects,
        };
        super::shape(&mut fonts, &unit)
    };
    let (all, mark) = (shaped(&text), shaped("-"));
    let mut out = Sheet::default();
    let [natural, drawn] = all.clone().place_in_one(64_000.0, 10.0, || mark, &mut out);
    let right = |out: &Sheet| out.cells.iter().map(|c| c.right).fold(0.0, f32::max);
    assert!(natural > 64_000.0 && (63_997.0..=64_000.0).contains(&drawn));
    assert!((drawn - 0.01..=drawn).contains(&right(&out)));
    // The rows of a document keep to theirs too.
    let mut out = Sheet::default();
    all.place(&room(64_000.0), &mut out);
    assert_eq!(out.rows.len(), 2);
    assert!((63_997.0..=64_000.0).contains(&right(&out)));
}

/// Whatever the size, no tab is without a width.
#[test]
fn every_tab_goes_on() {
    let mut fonts = fonts();
    let wanted = text_type(&mut fonts);
    for size in (10..400).map(|n| n as f32 / 10.0) {
        let runs = [Run {
            size,
            ..run(0, wanted)
        }];
        let unit = Unit {
            text: "-\t\t\t\t\t\t\t\t\t\t\t\tb",
            runs: &runs,
            objects: &[],
        };
        let mut out = Sheet::default();
        let room = Space {
            tab: size,
            ..room(f32::INFINITY)
        };
        super::shape(&mut fonts, &unit).place(&room, &mut out);
        // `-` is 0.3 of the distance wide, and so no tab ends at a stop exactly.
        for (n, cell) in out.cells[1..].iter().enumerate() {
            let stop = size * n.max(1) as f32;
            let want = if n == 0 { 0.3 * size } else { stop };
            assert!((cell.left - want).abs() < 0.001 * size, "{size} {n}");
        }
    }
}

/// A box says that something is not shown. A blank shows nothing.
#[test]
fn a_blank_that_no_font_has_is_no_box() {
    // The built-in fonts have the others.
    for blank in ['\u{3000}', '\u{1680}', '\u{2028}'] {
        let sheet = sheet(&mut fonts(), &format!("a{blank}b"), 100.0);
        assert_eq!(sheet.glyphs.len(), 2, "{blank:?}");
        assert_eq!(sheet.glyphs[1].x, 11.0);
    }
    // One with a mark does.
    let sheet = sheet(&mut fonts(), "a\u{3000}\u{1ab0}b", 100.0);
    assert_eq!((sheet.glyphs.len(), sheet.glyphs[1].id), (3, 0));
}

/// What hangs stands beside the text as far as there is room, and the first row
/// is longer by it.
#[test]
fn the_start_of_a_text_hangs() {
    let place = |text: &str, hang, beside, align, width| {
        let mut fonts = fonts();
        let runs = [run(0, text_type(&mut fonts))];
        let (runs, objects) = (&runs[..], &[][..]);
        let shaped = super::shape(
            &mut fonts,
            &Unit {
                text,
                runs,
                objects,
            },
        );
        let needs = shaped.needs(hang, 10.0);
        let room = Space {
            left: 100.0,
            align,
            hang,
            beside,
            ..room(width)
        };
        let mut out = Sheet::default();
        shaped.place(&room, &mut out);
        let rows: Vec<_> = out.rows.iter().map(|r| (r.left, r.right)).collect();
        (needs.most.floor(), rows)
    };
    let (none, center, right) = (Align::None, Align::Center, Align::Right);
    // "-" is 3 wide, and with the blank 5.5.
    assert_eq!(
        place("- ab", 2, 20.0, none, 50.0),
        (10.0, vec![(94.5, 110.0)])
    );
    assert_eq!(place("- ab", 2, 4.0, none, 50.0).1, [(96.0, 111.5)]);
    assert_eq!(place("- ab", 0, 20.0, none, 50.0).1, [(100.0, 115.5)]);
    assert_eq!(
        place("- ab ab", 2, 20.0, none, 12.0).1,
        [(94.5, 110.0), (100.0, 110.0)]
    );
    // The text stands as if there was nothing beside it.
    assert_eq!(place("- ab", 2, 20.0, center, 50.0).1, [(114.5, 130.0)]);
    assert_eq!(place("- ab", 2, 20.0, right, 50.0).1, [(134.5, 150.0)]);
    // A tab ends at a stop, seen from the start of the row.
    assert_eq!(
        place("-\tab", 2, 20.0, none, 50.0),
        (10.0, vec![(90.0, 110.0)])
    );
    // From right to left there is no room at the start.
    let hebrew = "- \u{5d0}\u{5d1}";
    assert_eq!(place(hebrew, 2, 20.0, none, 50.0).1, [(132.5, 150.0)]);
}

#[test]
fn a_row_stands_where_it_is_told() {
    let place = |text: &str, align| {
        let mut fonts = fonts();
        let runs = [run(0, text_type(&mut fonts))];
        let (runs, objects) = (&runs[..], &[][..]);
        let shaped = super::shape(
            &mut fonts,
            &Unit {
                text,
                runs,
                objects,
            },
        );
        let mut out = Sheet::default();
        let room = Space {
            align,
            ..room(30.0)
        };
        shaped.place(&room, &mut out);
        (out.rows[0].left, out.cells.last().map(|c| c.right))
    };
    let all = [Align::None, Align::Left, Align::Center, Align::Right];
    // The blank at the end is not counted, and does not leave the text.
    let latin = all.map(|align| place("ab ", align));
    let ends = [12.5, 12.5, 22.5, 30.0].map(Some);
    assert_eq!(
        latin,
        [
            (0.0, ends[0]),
            (0.0, ends[1]),
            (10.0, ends[2]),
            (20.0, ends[3])
        ]
    );
    let hebrew = all.map(|align| place("\u{5d0}\u{5d1}", align).0);
    assert_eq!(hebrew, [18.0, 0.0, 9.0, 18.0]);
    assert_eq!(all.map(|align| place("", align).0), [0.0, 0.0, 15.0, 30.0]);
    // As far as they have room.
    let behind = |text: &str, behind| {
        let mut fonts = fonts();
        let runs = [run(0, text_type(&mut fonts))];
        let (runs, objects) = (&runs[..], &[][..]);
        let shaped = super::shape(
            &mut fonts,
            &Unit {
                text,
                runs,
                objects,
            },
        );
        let mut out = Sheet::default();
        let room = Space {
            behind,
            ..room(10.0)
        };
        shaped.place(&room, &mut out);
        let last = out.cells.last().unwrap();
        (last.left, last.right)
    };
    assert_eq!(behind("ab ", 4.0), (10.0, 12.5));
    assert_eq!(behind("ab  ", 4.0), (12.5, 14.0));
    assert_eq!(behind("ab ", 0.0), (10.0, 10.0));
    assert_eq!(behind("\u{5d1} ", 4.0), (1.5, 4.0));
    assert_eq!(behind("\u{5d1}  ", 0.0), (0.0, 1.5));
}
