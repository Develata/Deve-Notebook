//! Blocks to rows and frames. The sizes of the fonts are those of `font.rs`,
//! and the metrics those of `settings`.

use std::ops::Range;

use super::{document, laid, numbered, settings};
use crate::{
    block::{Area, Drawn, Frame, Given, Guess, Laid, Units, lay_out, units},
    math::Engine,
    numbers::Numbers,
    reveal::Reveal,
    settings::Mode::{Live, Preview, Source},
    shown::is_silent,
    source::tests::{any_text, runner},
    table::Grid,
    text::{Cell, OBJECT},
};

/// The rows of a block, with where they begin and how high they are.
fn rows(block: &Laid) -> Vec<(String, f32, f32)> {
    let rows = block.sheet.rows.iter().zip(&block.lines);
    let rows = rows.map(|(row, line)| {
        let text = &block.shown.text[row.text.start as usize..row.text.end as usize];
        let text = text.replace(OBJECT, "$");
        (text, row.left, line.height as f32 / 64.0)
    });
    rows.collect()
}

fn row(text: &str, left: f32, height: f32) -> (String, f32, f32) {
    (text.to_owned(), left, height)
}

#[test]
fn a_block_has_the_type_of_its_kind() {
    let live = settings(Live);
    let blocks = laid("# ab\n\nab `c`\n\n    ab\n\n<b>\n", &live, 100.0);
    assert_eq!(rows(&blocks[0]), [row("ab", 0.0, 60.0)]);
    assert_eq!(blocks[0].sheet.glyphs[0].size, 30.0);
    assert_eq!(rows(&blocks[1]), [row("", 0.0, 20.0)]);
    // Two letters, a blank and a letter of code.
    assert_eq!(rows(&blocks[2]), [row("ab c", 0.0, 20.0)]);
    assert_eq!(blocks[2].sheet.rows[0].right, 18.5);
    // Code stands in a panel, with space around it.
    assert_eq!(rows(&blocks[4]), [row("ab", 4.0, 16.0)]);
    let panel = Frame {
        drawn: Drawn::Code,
        x: 0.0,
        width: 100.0,
        top: 0,
        height: units(24.0),
    };
    assert_eq!(
        (blocks[4].height, &blocks[4].frames[..]),
        (panel.height, &[panel][..])
    );
    assert_eq!(blocks[4].lines[0].top, units(4.0));
    // HTML has the type of code and no panel.
    assert_eq!(rows(&blocks[6]), [row("<b>", 0.0, 16.0)]);
    assert!(blocks[6].frames.is_empty());
    let source = settings(Source);
    let blocks = laid("# ab\n    c", &source, 100.0);
    assert_eq!(rows(&blocks[0]), [row("# ab", 0.0, 16.0)]);
    assert_eq!(rows(&blocks[1]), [row("    c", 0.0, 16.0)]);
    assert!(blocks[1].frames.is_empty());
}

#[test]
fn code_in_a_line_goes_with_the_size_of_the_line() {
    let mut live = settings(Live);
    live.metrics.code.size = 9.0;
    let blocks = laid("a `b`\n# a `b`", &live, 100.0);
    let sizes = |b: &Laid| b.sheet.glyphs.iter().map(|g| g.size).collect::<Vec<_>>();
    assert_eq!(sizes(&blocks[0]), [10.0, 10.0, 9.0]);
    assert_eq!(sizes(&blocks[1]), [30.0, 30.0, 27.0]);
    // A small number above the line does not move the line.
    let blocks = laid("a[^1]\n\n[^1]: b", &live, 100.0);
    let one = blocks[0].sheet.glyphs[1];
    assert_eq!(
        (one.size, one.y, blocks[0].height),
        (7.0, 4.13, units(20.0))
    );
}

#[test]
fn containers_indent_and_draw_at_the_left() {
    let live = settings(Live);
    let blocks = laid("> - a b\n>   c\n>\n>   d\n", &live, 200.0);
    assert_eq!(
        rows(&blocks[0]),
        [row("a b", 40.0, 20.0), row("c", 40.0, 20.0)]
    );
    let frame = |drawn, x, height: f32| Frame {
        drawn,
        x,
        width: 20.0,
        top: 0,
        height: units(height),
    };
    // The quote beside all of it, the bullet beside the first row.
    let quote = frame(Drawn::Quote(None), 0.0, 40.0);
    let bullet = frame(Drawn::Bullet, 20.0, 20.0);
    assert_eq!(blocks[0].frames, [quote, bullet]);
    // The quote goes on beside the blank line, and the item has one bullet.
    assert_eq!(blocks[1].frames, [frame(Drawn::Quote(None), 0.0, 20.0)]);
    assert_eq!(blocks[2].frames.len(), 1);
    // A number ends a blank before the text.
    let blocks = laid("12. a\n", &live, 200.0);
    let number: Vec<_> = blocks[0].number.glyphs.iter().map(|g| g.x).collect();
    assert_eq!(number, [4.5, 9.5, 14.5]);
    assert!(blocks[0].frames.is_empty());
    let blocks = laid("a[^x]\n\n[^x]: b", &live, 200.0);
    assert_eq!(blocks[2].number.glyphs.len(), 2);
    // The box of a task stands in the text, in place of the bullet.
    let blocks = laid("- [ ] a", &live, 200.0);
    assert_eq!(rows(&blocks[0]), [row("$a", 20.0, 20.0)]);
    assert_eq!(blocks[0].sheet.cells[1].left, 32.5);
    assert!(blocks[0].frames.is_empty());
    // `Source` has none of this.
    let blocks = laid("> - a", &settings(Source), 200.0);
    assert_eq!(rows(&blocks[0]), [row("> - a", 0.0, 16.0)]);
    assert!(blocks[0].frames.is_empty());
}

#[test]
fn deep_containers_leave_room_for_the_text() {
    let live = settings(Live);
    let text = format!("{}a", "> ".repeat(20));
    let left = |width| laid(&text, &live, width)[0].sheet.rows[0].left;
    // Ten em are left, where there are as many.
    assert_eq!(left(500.0), 400.0);
    assert_eq!(left(300.0), 200.0);
    assert_eq!((left(100.0), left(50.0), left(0.0)), (0.0, 0.0, 0.0));
}

#[test]
fn a_formula_makes_its_row_higher_and_never_wider() {
    let live = settings(Live);
    let block = &laid(r"a $x$ b", &live, 200.0)[0];
    assert_eq!(block.height, units(20.0));
    let block = &laid(r"a $\rule{2em}{3em}$ b", &live, 200.0)[0];
    // 30 above the baseline and the space, and the line's own part below.
    let line = block.lines[0];
    assert_eq!(line.baseline, units(32.0));
    assert_eq!(line.height - line.baseline, units(7.0));
    assert_eq!((line.ascent, line.descent), (units(8.0), units(2.0)));
    let set = &block.sets[0];
    assert_eq!((set.x, set.size), (7.5, 10.0));
    assert_eq!(block.sheet.cells[2].right, 27.5);
    // One that is wider than its row begins a row and is made smaller.
    let block = &laid(r"a $\rule{40em}{4em}$ b", &live, 200.0)[0];
    let texts: Vec<_> = rows(block).into_iter().map(|r| r.0).collect();
    assert_eq!(texts, ["a ", "$ ", "b"]);
    assert_eq!((block.sets[0].x, block.sets[0].size), (0.0, 5.0));
    assert_eq!(block.lines[1].baseline, units(20.0 + 22.0));
    // One below the baseline.
    let block = &laid(r"$\rule[-3em]{1em}{1em}$", &live, 200.0)[0];
    let line = block.lines[0];
    assert_eq!((line.baseline, line.height), (units(13.0), units(45.0)));
}

#[test]
fn a_display_formula_stands_in_the_middle() {
    let live = settings(Live);
    let of = |tex: &str, width| {
        let block = laid(&format!("a\n$${tex}$$"), &live, width).remove(0);
        let row = block.sheet.rows[1].clone();
        let set = &block.sets[0];
        let number = block.places.get(1).map(|[x, _]| set.x + x * set.size);
        ((row.left, row.right), set.size, number)
    };
    let rule = r"\rule{4em}{1em}";
    assert_eq!(of(rule, 200.0), ((80.0, 120.0), 10.0, None));
    assert_eq!(of(rule, 20.0), ((0.0, 20.0), 5.0, None));
    // The number stands at the edge. It is 2 em wide.
    let tag = r"\rule{4em}{1em}\tag*{\rule{2em}{1em}}";
    assert_eq!(of(tag, 200.0), ((80.0, 120.0), 10.0, Some(180.0)));
    // It pushes the formula to the left, and then both get smaller: 4 em, half an
    // em between them, and 2 em.
    assert_eq!(of(tag, 70.0), ((5.0, 45.0), 10.0, Some(50.0)));
    assert_eq!(of(tag, 32.5), ((0.0, 20.0), 5.0, Some(22.5)));
    // In a heading it has the size of the heading.
    let block = &laid("# $$x$$", &live, 200.0)[0];
    assert_eq!(block.sets[0].size, 30.0);
}

/// The width of the line places the parts of a formula, and is no input of its
/// layout.
#[test]
fn another_width_moves_the_parts_and_reads_nothing() {
    let settings = settings(Live);
    let mut res = super::pane::resources();
    let definitions = res.math.definitions("");
    let mut lay = |tex: &str, width| {
        let text = format!("$${tex}$$");
        let area = Area {
            settings: &settings,
            definitions: &definitions,
            width,
        };
        let document = document(&text);
        let body = &document.blocks()[0].body;
        let (list, table) = numbered(&document, &mut res.math, &definitions);
        let numbers = Numbers {
            list: &list,
            table: &table,
            block: 0,
        };
        let given = Given {
            document: document.id(),
            numbers,
            reveal: &Reveal::Nothing,
            room: None,
            looks: None,
            only: None,
        };
        let block = lay_out(&mut res, &area, &given, &text, body);
        let work = res.math.work();
        ((work.parses, work.layouts), block)
    };
    // 4 em and 2 em, with 1 em between them at least.
    let columns = r"\begin{flalign*}\rule{4em}{1em}&&\rule{2em}{1em}&\end{flalign*}";
    for (width, size, second) in [(200.0, 10.0, 18.0), (100.0, 10.0, 8.0), (35.0, 5.0, 5.0)] {
        let (work, block) = lay(columns, width);
        assert_eq!(work, (1, 1));
        assert_eq!(block.sets[0].size, size, "{width}");
        assert_eq!(block.places, [[0.0, 0.0], [second, 0.0]], "{width}");
        let row = &block.sheet.rows[0];
        assert_eq!((row.left, row.right), (0.0, width));
    }
    // A text between rows has a second row, 1.2 em below the first.
    let text = r"\begin{gather*}a\\ \intertext{\rule{4em}{1em} \rule{4em}{1em}}b\end{gather*}";
    let (wide, narrow) = (lay(text, 200.0), lay(text, 60.0));
    assert_eq!((wide.0, narrow.0), ((2, 2), (2, 2)));
    assert_eq!(narrow.1.height - wide.1.height, units(12.0));
    let lower = |block: &Laid| block.places.iter().map(|[_, y]| *y).collect::<Vec<_>>();
    assert_eq!(lower(&wide.1), [0.0; 4]);
    assert_eq!(lower(&narrow.1), [0.0, 0.0, 1.2, 1.2]);
}

/// A pane can have no width, or hardly one. Everything has a place there.
#[test]
fn a_line_without_width_has_places() {
    for body in [
        r"\begin{equation}a\end{equation}",
        r"\begin{multline}a\\b\\c\end{multline}",
        r"\begin{flalign}a&b&c&d\\ \intertext{e f}g&h\end{flalign}",
        r"\tag{1}x",
    ] {
        for text in [format!("$${body}$$"), format!("a ${body}$ b")] {
            for width in [0.0, 1e-44, f32::MIN_POSITIVE, 1e-3, 1.0] {
                let block = &laid(&text, &settings(Live), width)[0];
                let places = block.places.iter().flatten();
                let cells = block.sheet.cells.iter().flat_map(|c| [&c.left, &c.right]);
                let sets = block.sets.iter().flat_map(|s| [&s.x, &s.size]);
                for number in places.chain(cells).chain(sets) {
                    assert!(number.is_finite(), "{text} in {width}: {number}");
                }
            }
        }
    }
}

#[test]
fn a_formula_without_a_measure_is_its_source() {
    let live = settings(Live);
    for tex in [r"\rule{1em}{99999em}", r"\rule{99999em}{1em}"] {
        let block = &laid(&format!("$${tex}$$"), &live, 1000.0)[0];
        assert_eq!(rows(block)[0].0, format!("$${tex}$$"));
        assert_eq!(block.height, units(20.0));
    }
    assert!(laid(r"$$\rule{1em}{1600em}$$", &live, 200.0)[0].height > units(16_000.0));
}

#[test]
fn a_text_from_right_to_left_stands_in_its_indentation() {
    let live = settings(Live);
    // Two letters of 6, in the 180 beside the bar.
    let block = &laid("> \u{5d0}\u{5d1}", &live, 200.0)[0];
    let row = &block.sheet.rows[0];
    assert_eq!((row.left, row.right, row.rtl), (188.0, 200.0, true));
}

/// Everything that must hold for any block.
/// The cells cover the rows, and stand in their columns. `stack` checks the lines
/// of a cell, and says where the last one ends.
fn check_grid(block: &Laid, grid: &Grid, stack: impl Fn(Range<usize>) -> Units) {
    let columns = grid.edges.len() - 1;
    assert_eq!(columns, block.shown.table.columns);
    assert_eq!(grid.cells.len(), columns * grid.bands.len());
    assert!(grid.edges.is_sorted());
    let (mut row, mut top) = (0, 0);
    for (band, cells) in grid.bands.iter().zip(grid.cells.chunks(columns)) {
        assert_eq!(band.start, top);
        top = band.end;
        let above = units(2.0);
        let mut bottom = 0;
        let mut baselines = Vec::new();
        for (column, rows) in cells.iter().enumerate() {
            assert_eq!(rows.start, row);
            row = rows.end;
            let rows = rows.start as usize..rows.end as usize;
            if rows.is_empty() {
                assert!(column > 0);
                continue;
            }
            assert!(block.lines[rows.start].top >= band.start + above);
            baselines.push(block.lines[rows.start].baseline);
            bottom = bottom.max(stack(rows.clone()));
            // No row leaves its column, if it can be cut.
            let (left, right) = (grid.edges[column] - 0.1, grid.edges[column + 1] + 0.1);
            for row in rows {
                let is_in = |c: &Cell| c.left >= left && c.right <= right;
                let cells = block.cells(row);
                assert!(
                    cells.len() < 2 || cells.iter().all(is_in),
                    "{cells:?} {grid:?}"
                );
            }
        }
        baselines.dedup();
        assert_eq!(baselines.len(), 1, "they stand on one line");
        assert_eq!(band.end, bottom + above);
    }
    assert_eq!((row as usize, top), (block.lines.len(), block.height));
}

fn check(block: &Laid) {
    assert_eq!(block.lines.len(), block.sheet.rows.len());
    let padding: Units = match block.frames.iter().any(|f| f.drawn == Drawn::Code) {
        true => units(4.0),
        false => 0,
    };
    // From the first line of `rows` to the last one there is no gap.
    let stack = |rows: Range<usize>| {
        let mut top = block.lines[rows.start].top;
        for line in &block.lines[rows] {
            assert_eq!(line.top, top);
            assert!(line.height >= units(16.0));
            assert!(line.top < line.baseline && line.baseline < top + line.height);
            top += line.height;
        }
        top
    };
    match &block.grid {
        Some(grid) => check_grid(block, grid, stack),
        None if block.lines.is_empty() => {}
        None => {
            assert_eq!(block.lines[0].top, padding);
            let bottom = stack(0..block.lines.len());
            assert_eq!(block.height, bottom + padding);
        }
    }
    // The rows cover the units, and the cells the rows.
    let units = block.shown.units.iter();
    let mut rows = block.sheet.rows.iter().peekable();
    for unit in units {
        let mut at = unit.shown.start;
        loop {
            let row = rows.next().expect("a row for the rest of the unit");
            assert_eq!(row.text.start, at);
            at = row.text.end;
            if !row.soft {
                break;
            }
        }
        assert_eq!(at, unit.shown.end);
    }
    assert!(rows.next().is_none());
    assert!(block.sheet.cells.is_sorted_by(|a, b| a.start < b.start));
    let numbers = block.sheet.cells.iter().map(|c| c.left + c.right);
    assert!(
        numbers
            .chain(block.sheet.glyphs.iter().map(|g| g.x))
            .all(f32::is_finite)
    );
    // Every object that is no text has its place.
    let objects = block.shown.objects.iter().enumerate();
    let objects = objects.filter(|(_, o)| !super::shown::is_text(&o.thing));
    let sets = block.sets.iter().map(|s| s.object as usize);
    assert!(objects.map(|(i, _)| i).eq(sets));
    for set in &block.sets {
        let row = &block.sheet.rows[set.row as usize];
        let shown = &block.shown.objects[set.object as usize].shown;
        assert!(row.text.start <= shown.start && shown.end <= row.text.end);
        assert!(set.size >= 0.0);
    }
}

#[test]
fn any_text_is_set_and_guessed() {
    let run = runner(0x6a_0031, 1_500).run(&any_text(), |text| {
        for (mode, width) in [(Live, 60.0), (Preview, 300.0), (Source, 0.0)] {
            let settings = settings(mode);
            let mut math = Engine::new(1 << 20);
            let definitions = math.definitions("");
            let area = Area {
                settings: &settings,
                definitions: &definitions,
                width,
            };
            let laid = laid(&text, &settings, width);
            for (block, laid) in document(&text).blocks().iter().zip(&laid) {
                check(laid);
                let source = &text[block.at as usize..][..block.body.len as usize];
                let is_silent = is_silent(&block.body, mode, &Reveal::Nothing);
                assert_eq!(laid.lines.is_empty(), is_silent);
                match area.guess(source, &block.body, &Reveal::Nothing) {
                    Guess::Exact(height) => assert_eq!(height, laid.height),
                    Guess::About(height) => assert!(height > 0 && !is_silent),
                }
            }
        }
        Ok(())
    });
    run.unwrap();
}
