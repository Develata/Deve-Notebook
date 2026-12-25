//! Tables: where the cells are, how one moves in them, and what of them is
//! source. The columns are 4 at either side wider than their text, and the rows 2
//! above and below.

use super::pane::{Pane, after, before, by, caret, point};
use crate::{
    frame::{Scroll, Selection},
    geometry::Size,
    query::Step,
    settings::{
        Mode::{self, Live, Preview, Source},
        TableSource,
    },
};

fn pane(text: &str, mode: Mode, width: f32) -> Pane {
    // Beside the text are 10 at either side.
    let mut pane = Pane::new(text, mode, width + 20.0, 1000.0);
    pane.update(Scroll::Keep);
    pane
}

/// To a whole number, since a column is up to 1/32 wider than its text.
fn near(x: f32) -> i32 {
    x.round() as i32
}

/// The lines, with their left edge in the text area and their upper one.
fn lines(pane: &Pane) -> Vec<(String, i32, i32)> {
    let lines = pane.screen().into_iter();
    let lines = lines.map(|(text, rect)| (text, near(rect.x) - 10, near(rect.y)));
    lines.collect()
}

fn line(text: &str, x: i32, y: i32) -> (String, i32, i32) {
    (text.to_owned(), x, y)
}

fn edges(pane: &Pane, block: usize) -> Vec<i32> {
    let grid = pane.view.laid(block).unwrap().grid.as_ref();
    grid.unwrap().edges.iter().map(|x| near(*x)).collect()
}

fn select(pane: &mut Pane, range: std::ops::Range<usize>) {
    pane.selections = vec![Selection {
        anchor: after(range.start),
        head: before(range.end),
    }];
    pane.update(Scroll::Keep);
}

#[test]
fn cells_stand_in_columns() {
    let text = "|a|bb bb|c|\n|---|:-:|--:|\n|aaaa|b|cc|\n";
    let pane = pane(text, Live, 200.0);
    let want = [
        line("a", 4, 2),
        line("bb bb", 32, 2),
        line("c", 68, 2),
        line("aaaa", 4, 26),
        line("b", 41, 26),
        line("cc", 63, 26),
        line("", 0, 48),
    ];
    assert_eq!(lines(&pane), want);
    assert_eq!(edges(&pane, 0), [0, 28, 59, 77]);
    let bands = &pane.view.laid(0).unwrap().grid.as_ref().unwrap().bands;
    assert_eq!(bands[..], [0..24 * 64, 24 * 64..48 * 64]);
    // The header is bold.
    let glyphs = &pane.view.laid(0).unwrap().sheet.glyphs;
    let weights: Vec<_> = glyphs.iter().map(|g| g.weight).collect();
    assert!(weights[..7].iter().all(|w| *w == 700), "{weights:?}");
    assert!(weights[7..].iter().all(|w| *w == 400), "{weights:?}");
    // In a list and a quote it begins behind their space.
    let quoted = self::pane("> - |a|\n>   |-|\n", Live, 200.0);
    assert_eq!(edges(&quoted, 0), [40, 53]);
    // As source it is one, line by line, and in `Live` the last thing to do.
    let source = self::pane(text, Source, 200.0);
    assert!(source.view.laid(0).unwrap().grid.is_none());
    assert_eq!(lines(&source)[1], line("|---|:-:|--:|", 0, 16));
}

/// The first lines of text of a row stand on one baseline, and the row is as high
/// as its highest cell.
#[test]
fn cells_have_rows_of_text() {
    let text = "|a|b|\n|-|-|\n|c c c c|$\\rule{1em}{3em}$ d<br>e|\n|f|\n\nx";
    let pane = pane(text, Live, 56.0);
    let all = lines(&pane);
    // 40 for the text: 17.5 for "$ d", and 22.5 for "c c c c".
    assert_eq!(edges(&pane, 0), [0, 30, 56]);
    let find = |text: &str| all.iter().find(|l| l.0 == text).unwrap().clone();
    let laid = pane.view.laid(0).unwrap();
    let baseline = |text: &str| laid.lines[all.iter().position(|l| l.0 == text).unwrap()].baseline;
    assert_eq!(baseline("c c c "), baseline("\u{fffc} d"));
    assert_eq!(baseline("a"), baseline("b"));
    assert_eq!(find("c").2, find("c c c ").2 + 20);
    assert!(find("e").2 > find("\u{fffc} d").2 + 30);
    // The next row and the block behind the table are below all of it.
    assert_eq!(find("f").2, find("e").2 + 24);
    assert_eq!(find("x").2, find("f").2 + 22 + 20);
}

#[test]
fn what_is_too_wide_gives_way() {
    let text = "|aa aa aa|b|\n|-|-|\n|a|b|\n";
    // The words of the first column fit into two rows.
    let mut table = pane(text, Live, 56.0);
    assert_eq!(edges(&table, 0), [0, 43, 56]);
    assert_eq!(
        lines(&table)[..2],
        [line("aa aa ", 4, 2), line("aa", 4, 22)]
    );
    table.size = crate::Size::new(20.0 + 32.0, 1000.0).unwrap();
    table.update(Scroll::Keep);
    assert_eq!(edges(&table, 0), [0, 19, 32]);
    // A formula becomes smaller with its column, also one that stands alone.
    for formula in ["$\\rule{9em}{1em}$", "$$\\rule{9em}{1em}$$"] {
        let text = format!("|a|{formula}|\n|-|-|\n");
        let pane = pane(&text, Live, 60.0);
        let laid = pane.view.laid(0).unwrap();
        assert_eq!(edges(&pane, 0), [0, 13, 60]);
        assert!(
            (laid.sets[0].size * 9.0 - 39.0).abs() < 0.1,
            "{:?}",
            laid.sets
        );
        let row = &laid.sheet.rows[1];
        assert_eq!((near(row.left), near(row.right)), (17, 56));
    }
    // In no space there is still a table.
    for width in [0.0, 1.0, 5.0] {
        let table = pane(text, Preview, width);
        assert!((*edges(&table, 0).last().unwrap() as f32 - width).abs() < 1.0);
    }
}

#[test]
fn up_and_down_stay_in_their_column() {
    let text = "ww ww ww\n\n|aa|bb|cc|\n|-|-|-|\n|d|e<br>f|\n|g|h|i|\n\nw";
    let pane = pane(text, Live, 200.0);
    let at = |letter: &str| text.find(letter).unwrap();
    let layout = pane.show();
    let go = |from: usize, x: f32, is_down| {
        let step = if is_down {
            Step::Down { x }
        } else {
            Step::Up { x }
        };
        layout.step(after(from), step).unwrap().offset
    };
    // The columns are 18 wide each.
    let b = 23.0;
    assert_eq!(go(0, b, true), 9);
    assert_eq!(go(9, b, true), at("bb"));
    assert_eq!(go(at("bb"), b, true), at("e"));
    assert_eq!(go(at("e"), b, true), at("f|"));
    assert_eq!(go(at("f|"), b, true), at("h"));
    assert_eq!(go(at("h"), b, false), at("f|"));
    assert_eq!(go(at("f|"), b, false), at("e<"));
    assert_eq!(go(at("e<"), b, false), at("bb"));
    // The third cell of the second row is not there, so it goes to the second.
    let c = 41.0;
    assert_eq!(go(at("cc"), c, true), at("e<") + 1);
    assert_eq!(go(at("i|"), c, false), at("f|") + 1);
    // Out of the table, and in from below.
    assert_eq!(go(at("i|"), c, true), text.len() - 2);
    assert_eq!(go(text.len() - 2, c, false), at("i|"));
    // The text goes on from cell to cell.
    let along = |from: usize, step| layout.step(before(from), step).unwrap();
    assert_eq!(along(at("aa") + 2, Step::Next), after(at("bb")));
    assert_eq!(along(at("aa") + 2, Step::Right), after(at("bb")));
    assert_eq!(along(at("cc") + 2, Step::Next), after(at("d|")));
    let back = layout.step(after(at("d|")), Step::Left).unwrap();
    assert_eq!(back, before(at("cc") + 2));
    assert_eq!(along(at("bb") + 1, Step::LineStart), after(at("bb")));
}

#[test]
fn a_point_finds_its_cell() {
    let text = "|aa|bb|\n|-|:-:|\n| c c c c| |\n";
    let pane = pane(text, Live, 200.0);
    // 25.5 and 10 wide.
    assert_eq!(edges(&pane, 0), [0, 36, 54]);
    let hit = |x: f32, y: f32| pane.show().hit(point(10.0 + x, y)).at;
    assert_eq!(hit(-5.0, 1.0), after(1));
    assert_eq!(hit(35.0, 23.0), before(3));
    assert_eq!(hit(37.0, 23.0), after(4));
    assert_eq!(hit(37.0, 25.0), after(text.find("| |").unwrap() + 1));
    assert_eq!(hit(500.0, 1.0), before(6));
    // The place in an empty cell is in the middle of its column.
    let empty = text.find("| |").unwrap() + 1;
    let at = pane.show().caret(after(empty)).unwrap();
    assert_eq!((near(at.x), near(at.rect.y)), (45, 31));
    // A selection marks the text of the cells.
    let mut rects = Vec::new();
    let all = 0..text.len();
    pane.show().rects(all, &mut rects).unwrap();
    let rects: Vec<_> = rects
        .iter()
        .map(|r| (near(r.x) - 10, near(r.width)))
        .collect();
    assert_eq!(rects, [(4, 10), (40, 10), (4, 28)]);
}

/// Behind the last cell that it has, a short row has no place.
#[test]
fn a_cell_that_is_not_there_has_no_place() {
    let text = "|a|b|\n|-|-|\n|c|\n||d|\n";
    let pane = pane(text, Live, 200.0);
    let texts: Vec<_> = lines(&pane).into_iter().map(|l| l.0).collect();
    assert_eq!(texts, ["a", "b", "c", "", "d", ""]);
    let layout = pane.show();
    let c = text.find("c|").unwrap();
    assert_eq!(layout.step(after(c), Step::Next), Ok(before(c + 1)));
    // Between two `|` there is one.
    let empty = text.find("||").unwrap() + 1;
    assert_eq!(layout.step(before(c + 1), Step::Next), Ok(after(empty)));
    assert_eq!(layout.snap(after(c + 2)), Ok(after(empty)));
    assert_eq!(layout.snap(before(c + 2)), Ok(before(c + 1)));
}

// ---- What of it is source ----

const TABLE: &str = "| *a* | bb |\n| --- | :-: |\n| c | *d* |\n| e\n\nx";

fn texts(pane: &Pane) -> Vec<String> {
    lines(pane).into_iter().map(|l| l.0).collect()
}

#[test]
fn a_caret_shows_its_cell_as_source() {
    let mut pane = pane(TABLE, Live, 200.0);
    let still = lines(&pane);
    assert_eq!(texts(&pane), ["a", "bb", "c", "d", "e", "", "x"]);
    let d = TABLE.find("*d*").unwrap();
    // At either end of the cell, and in it.
    for at in [d - 1, d, d + 2, d + 4] {
        select(&mut pane, at..at);
        assert_eq!(texts(&pane), ["a", "bb", "c", " *d* ", "e", "", "x"]);
        assert_eq!(
            pane.show().revealed(),
            std::slice::from_ref(&(d - 1..d + 4))
        );
    }
    // All else stays, but for the column that is wider now.
    let now = lines(&pane);
    assert_eq!(
        [&now[0], &now[2], &now[4]],
        [&still[0], &still[2], &still[4]]
    );
    // A selection inside of one is as good, and several each show their cell.
    select(&mut pane, d..d + 3);
    assert_eq!(texts(&pane)[3], " *d* ");
    pane.selections = [4, d].map(|at| caret(after(at))).to_vec();
    pane.update(Scroll::Keep);
    assert_eq!(texts(&pane), [" *a* ", "bb", "c", " *d* ", "e", "", "x"]);
}

/// A blank that is typed at the end of a cell is seen, and the one before its text
/// stands beside it.
#[test]
fn the_text_of_a_cell_stays() {
    let mut pane = pane(TABLE, Live, 200.0);
    let c = TABLE.find("c |").unwrap();
    let x = |pane: &Pane, at| pane.show().caret(after(at)).unwrap().x;
    let still = x(&pane, c);
    select(&mut pane, c..c);
    assert_eq!(x(&pane, c), still);
    assert_eq!(x(&pane, c + 2), still + 7.5);
    assert_eq!(x(&pane, c - 1), still - 2.5);
    // In the middle of its column too.
    let b = TABLE.find("bb").unwrap();
    let still = x(&pane, b);
    select(&mut pane, b..b);
    assert_eq!(near(x(&pane, b) - still), 0);
}

#[test]
fn the_whole_table_is_source() {
    let mut pane = pane(TABLE, Live, 200.0);
    let source: Vec<_> = TABLE.lines().map(str::to_owned).collect();
    let end = TABLE.find("\n\nx").unwrap();
    let d = TABLE.find("*d*").unwrap();
    let across = [
        // Beyond a `|`, in the line of the delimiters, before the first `|`.
        d - 3..d + 1,
        15..15,
        0..0,
        // Into the next block: only one cell is touched, but it is left.
        end..TABLE.len(),
        0..TABLE.len(),
    ];
    for range in across {
        select(&mut pane, range.clone());
        assert_eq!(texts(&pane), source, "{range:?}");
        assert_eq!(pane.show().revealed()[0].start, 0);
    }
    // One of several is enough.
    pane.selections = [d, 0].map(|at| caret(after(at))).to_vec();
    pane.update(Scroll::Keep);
    assert_eq!(texts(&pane), source);
    // By the setting.
    pane.selections = vec![caret(after(d))];
    pane.update(Scroll::Keep);
    assert_eq!(texts(&pane)[3], " *d* ");
    pane.settings.table = TableSource::Whole;
    pane.update(Scroll::Keep);
    assert_eq!(texts(&pane), source);
}

/// One cell can be off the screen beside another one that is on it.
#[test]
fn only_the_lines_on_screen_are_there() {
    let mut pane = pane("|a<br>b<br>c|d|\n|-|-|\n", Live, 200.0);
    pane.size = Size::new(220.0, 30.0).unwrap();
    pane.update(by(25.0));
    let text: Vec<_> = lines(&pane).into_iter().map(|line| line.0).collect();
    assert_eq!(text, ["b", "c"]);
}
