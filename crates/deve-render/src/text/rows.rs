//! Clusters to rows, and a row into visual order.

use std::ops::Range;

use super::{
    Cell, Glyph, Needs, Placed, Row, Sheet, Space,
    shape::{Kind, Shaped},
};
use crate::source::model::Align;

/// The clusters of a row.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Filled {
    pub clusters: Range<usize>,
    /// Where the blanks at its end begin.
    pub blanks: usize,
    /// Up to these blanks.
    pub width: f32,
}

/// Breaks the text into rows of at most `width`, each as full as it can be, and
/// gives the tabs their widths. The first row begins `beside` further left. O(clusters).
///
/// - A row ends where a word *opens*, or after blanks. Blanks at the end of a row
///   take no width, so they never begin a row that is not the first.
/// - What is wider than a row begins one and is cut between two clusters.
/// - Every row but that of an empty text has a cluster, so the rows have an end.
pub(super) fn fill(shaped: &mut Shaped, width: f32, beside: f32, tab: f32) -> Vec<Filled> {
    let mut rows = Vec::new();
    let mut room = width + beside;
    let mut row = Filled {
        clusters: 0..0,
        blanks: 0,
        width: 0.0,
    };
    // With the blanks behind the last word.
    let mut x = 0.0;
    let words = &shaped.words;
    let clusters = &mut shaped.clusters;
    let mut at = 0;
    while at < words.len() {
        let start = row.clusters.end;
        if words[at].blank {
            for cluster in &mut clusters[start..words[at].end as usize] {
                if cluster.kind == Kind::Tab {
                    cluster.width = stop_after(x, tab) - x;
                }
                x += cluster.width;
            }
            row.clusters.end = words[at].end as usize;
            at += 1;
            continue;
        }
        // The words up to the next place where a row may end.
        let first = at;
        while at == first || words.get(at).is_some_and(|w| !w.blank && !w.opens) {
            at += 1;
        }
        let end = words[at - 1].end as usize;
        // Added one by one, so that a row is as wide however its words are cut.
        let after = |x| clusters[start..end].iter().fold(x, |x, c| x + c.width);
        if !row.clusters.is_empty() && words[first].opens && after(x) > room {
            rows.push(next(&mut row));
            (x, room) = (0.0, width);
        }
        if after(x) > room {
            for (i, cluster) in clusters[start..end].iter().enumerate() {
                if !row.clusters.is_empty() && x + cluster.width > room {
                    rows.push(next(&mut row));
                    (x, room) = (0.0, width);
                }
                x += cluster.width;
                row.clusters.end = start + i + 1;
                row.blanks = row.clusters.end;
                row.width = x;
            }
        } else {
            x = after(x);
            row.clusters.end = end;
            row.blanks = end;
            row.width = x;
        }
    }
    rows.push(row);
    rows
}

/// The widths that a unit needs. Both are rounded up, since a sum of the same
/// widths in another order can be a little more.
pub(super) fn needs(shaped: &Shaped, hang: u32, tab: f32) -> Needs {
    let up = |width: f32| ((width * 64.0).ceil() + 1.0) / 64.0;
    let mut needs = Needs::default();
    let hung = up_to(shaped, hang, tab);
    let (mut x, mut word, mut from) = (0.0, 0.0, 0);
    for one in &shaped.words {
        let clusters = &shaped.clusters[from..one.end as usize];
        from = one.end as usize;
        if one.blank || one.opens {
            word = 0.0;
        }
        for cluster in clusters {
            let next = match cluster.kind {
                Kind::Tab => stop_after(x, tab),
                _ => x + cluster.width,
            };
            // What hangs is no part of a word.
            word += if cluster.start < hang { 0.0 } else { next - x };
            x = next;
        }
        if !one.blank {
            needs.least = needs.least.max(up(word));
            needs.most = up((x - hung).max(0.0));
        }
    }
    needs
}

/// The clusters from the start of the text on that have room in `width`, if `end`
/// follows them. The tabs have their widths. O(clusters).
pub(super) fn before(shaped: &Shaped, end: f32, width: f32) -> Filled {
    let mut row = Filled {
        clusters: 0..0,
        blanks: 0,
        width: 0.0,
    };
    for cluster in &shaped.clusters {
        let next = row.width + cluster.width;
        if next + end > width {
            break;
        }
        row.width = next;
        row.clusters.end += 1;
    }
    // Something follows, so no blank of it is at the end.
    row.blanks = row.clusters.end;
    row
}

/// How wide the clusters are that start in the first `bytes`, if they are in one
/// row. O(clusters).
pub(super) fn up_to(shaped: &Shaped, bytes: u32, tab: f32) -> f32 {
    let own = shaped.clusters.iter().take_while(|c| c.start < bytes);
    own.fold(0.0, |x, cluster| match cluster.kind {
        Kind::Tab => stop_after(x, tab),
        _ => x + cluster.width,
    })
}

fn stop_after(x: f32, tab: f32) -> f32 {
    ((x / tab).floor() + 1.0) * tab
}

/// Ends `row` and begins the next one.
fn next(row: &mut Filled) -> Filled {
    let end = row.clusters.end;
    let new = Filled {
        clusters: end..end,
        blanks: end,
        width: 0.0,
    };
    std::mem::replace(row, new)
}

/// The numbers of the clusters of a row from left to right (UAX 9, L2). O(n)
/// for each level.
pub(super) fn in_sight(levels: &[u8], order: &mut Vec<usize>) {
    order.clear();
    order.extend(0..levels.len());
    let Some(least) = levels.iter().filter(|l| **l % 2 == 1).min() else {
        return;
    };
    let most = levels.iter().max().expect("not empty");
    for level in (*least..=*most).rev() {
        // What is reversed already stays together, so the levels of the places
        // are those of the text.
        let mut at = 0;
        while at < levels.len() {
            let len = levels[at..].iter().take_while(|l| **l >= level).count();
            order[at..at + len].reverse();
            at += len + 1;
        }
    }
}

/// Adds the rows to `out`. The first one begins `beside` further left.
pub(super) fn place(shaped: &Shaped, rows: &[Filled], beside: f32, room: &Space, out: &mut Sheet) {
    let paragraph = u8::from(shaped.rtl);
    let mut order = Vec::new();
    let mut levels = Vec::new();
    let mut lefts = Vec::new();
    let mut graphemes = shaped.graphemes.iter().copied().peekable();
    for (number, row) in rows.iter().enumerate() {
        let clusters = &shaped.clusters[row.clusters.clone()];
        let text = |at: usize| shaped.clusters.get(at).map_or(shaped.len, |c| c.start);
        levels.clear();
        levels.extend(row.clusters.clone().map(|i| match i < row.blanks {
            true => shaped.clusters[i].level,
            false => paragraph,
        }));
        in_sight(&levels, &mut order);
        let beside = if number == 0 { beside } else { 0.0 };
        let (outer, width) = (room.left, room.width);
        let rest = width + beside - row.width;
        let left = match (room.align, shaped.rtl) {
            (Align::None, false) | (Align::Left, _) => outer - beside,
            (Align::Center, _) => outer - beside + rest / 2.0,
            (Align::None, true) | (Align::Right, _) => outer - beside + rest,
        };
        let right = left + row.width;
        // Blanks at the end stand at the outer edge at most.
        let blanks = row.blanks - row.clusters.start;
        let outer = (
            left.min(outer - room.behind),
            right.max(outer + width + room.behind),
        );
        let beyond: f32 = clusters[blanks..].iter().map(|c| c.width).sum();
        let mut x = match shaped.rtl {
            true => left - beyond,
            false => left,
        };
        lefts.clear();
        lefts.resize(clusters.len(), 0.0);
        for &i in &order {
            lefts[i] = x;
            x += clusters[i].width;
        }
        let from = [out.cells.len(), out.glyphs.len(), out.objects.len()];
        for (i, cluster) in clusters.iter().enumerate() {
            let rtl = levels[i] % 2 == 1;
            let (left, width) = (lefts[i], cluster.width);
            let end = text(row.clusters.start + i + 1);
            // A cluster of several graphemes, such as a ligature, is divided
            // evenly.
            let first = out.cells.len();
            while let Some(start) = graphemes.next_if(|g| *g < end) {
                out.cells.push(Cell {
                    start: room.at + start,
                    left,
                    right: left,
                    level: levels[i],
                });
            }
            let count = out.cells.len() - first;
            let part = |n: usize| match rtl {
                false => left + width * n as f32 / count as f32,
                true => left + width * (count - n) as f32 / count as f32,
            };
            for (n, cell) in out.cells[first..].iter_mut().enumerate() {
                let (a, b) = (part(n), part(n + 1));
                (cell.left, cell.right) = (a.min(b), a.max(b));
                if i >= blanks {
                    cell.left = cell.left.clamp(outer.0, outer.1);
                    cell.right = cell.right.clamp(outer.0, outer.1);
                }
            }
            let glyphs = &shaped.glyphs[cluster.glyphs.start as usize..cluster.glyphs.end as usize];
            out.glyphs.extend(glyphs.iter().map(|glyph| Glyph {
                x: left + glyph.x,
                ..*glyph
            }));
            if let Kind::Object(object) = cluster.kind {
                out.objects.push(Placed { object, x: left });
            }
        }
        let range = |from: usize, to: usize| from as u32..to as u32;
        out.rows.push(Row {
            text: room.at + text(row.clusters.start)..room.at + text(row.clusters.end),
            cells: range(from[0], out.cells.len()),
            glyphs: range(from[1], out.glyphs.len()),
            objects: range(from[2], out.objects.len()),
            left,
            right,
            rtl: shaped.rtl,
            soft: number + 1 < rows.len(),
        });
    }
}
