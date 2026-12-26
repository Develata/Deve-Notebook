//! The previews of a view: what the main selection is inside of, when they are
//! drawn, and where they stand.

use std::{ops::Range, sync::Arc};

use super::{View, part_of};
use crate::{
    block::{Area, Given, Laid, Room, lay_out, length, units},
    changes::{Affinity, Pos},
    document::Document,
    frame::Millis,
    geometry::Rect,
    numbers::Numbers,
    pages::Map,
    preview::{Picture, Place, PreviewState, Shot, Subject},
    resources::Resources,
    reveal::Reveal,
    settings::Mode,
    source::model::Body,
    stops::Stop,
};

impl View {
    pub(super) fn both(&self) -> impl Iterator<Item = &Picture> {
        self.companion.iter().chain(&self.float)
    }

    /// Finds what the main selection is inside of, and draws the previews of it.
    /// The block of the companion then has a room for it. `is_anew` says that the
    /// settings or the width are others.
    pub(super) fn previews(
        &mut self,
        doc: &Document,
        res: &mut Resources,
        now: Millis,
        is_anew: bool,
    ) {
        let settings = self.area().settings;
        let line = units(settings.metrics.text.line);
        let padding = settings.metrics.padding.get();
        let subjects = match (settings.mode, &self.touches.main) {
            (Mode::Live, Some(main)) if !self.slots.is_empty() => self.subjects(doc, main),
            _ => [None, None],
        };
        let [below, beside] = subjects;
        let [was_below, was_beside] = [self.companion.take(), self.float.take()];
        let spills = |p: &Option<Picture>| {
            p.as_ref()
                .and_then(Picture::shot)
                .is_some_and(|s| !s.laid.overhangs.is_empty())
        };
        let was_spilling = spills(&was_below);
        let looks = [&was_below, &was_beside].map(|one| one.as_ref().map(Picture::look));
        let width = self.area.1;
        let panel = (width - 2.0 * padding).max(0.0);
        let now = (self.press.is_none() || is_anew).then_some(now);
        self.companion = self.picture(doc, res, was_below, below, now, width);
        self.float = self.picture(doc, res, was_beside, beside, now, panel);
        let new = [&self.companion, &self.float].map(|one| one.as_ref().map(Picture::look));
        self.is_news |= looks != new;

        let room = self.companion.as_ref().and_then(|one| {
            let state = one.state()?;
            let room = Room {
                after: one.place.subject.range.end,
                height: one.shot().map_or(line, |shot| shot.laid.height),
                // In a table that is shown an image can wait.
                is_waiting: state == PreviewState::Waiting || one.last().basis.is_waiting(),
            };
            Some((one.place.block, room))
        });
        // A replacement of equal logical height may reach a different
        // window. In that case remeasure the owner of the preview.
        let ink_changed = looks[0] != new[0] && (was_spilling || spills(&self.companion));
        let old = std::mem::replace(&mut self.room, room);
        let prior = old.map(|(block, _)| block);
        let next = room.map(|(block, _)| block).filter(|i| Some(*i) != prior);
        for block in prior.into_iter().chain(next) {
            let room = self.room_of(block);
            if self.bases[block].room != room || ink_changed {
                self.doubt(block);
                self.bases[block].room = room;
                self.laid.remove(&self.slots[block].id);
                self.is_news = true;
            }
        }
    }

    /// The subject of the companion and that of the float.
    fn subjects(&self, doc: &Document, main: &Range<usize>) -> [Option<Place>; 2] {
        let block = self.block_at(main.start);
        let own = &doc.blocks()[block];
        let (source, body, at) = (doc.source(own), &own.body, own.at as usize);
        let reveal = part_of(&self.reveals, block);
        let place = |subject| Place {
            subject,
            block,
            id: own.id,
            at,
            depth: body.path.len(),
        };
        [
            Subject::companion(source, body, reveal, at, main).map(place),
            Subject::float(body, at, main).map(place),
        ]
    }

    /// The preview for a subject, of which `old` was the one of the last update.
    /// It is laid out if its source is another one and its time has come, or if
    /// something else of it changed. O(1) else, beside the length of its source.
    /// Without `now` nothing is laid out: it stays what it is, or a picture of that.
    fn picture(
        &mut self,
        doc: &Document,
        res: &mut Resources,
        old: Option<Picture>,
        place: Option<Place>,
        now: Option<Millis>,
        width: f32,
    ) -> Option<Picture> {
        let place = place?;
        let source = &doc.text()[place.range()];
        // It is the same one if the old one, brought along, meets it.
        let old = old.filter(|old| {
            let range = old.place.range();
            let map = |offset, affinity| doc.map(self.revision, Pos { offset, affinity });
            let start = map(range.start, Affinity::Before);
            let end = map(range.end, Affinity::After);
            let meets = start.zip(end).is_some_and(|(start, end)| {
                let new = place.range();
                start.offset <= new.end && new.start <= end.offset
            });
            meets && old.place.subject.of == place.subject.of
        });
        // What the host says of the last try counts, also if the source is newer.
        let old = old.map(|old| match &old.asked {
            Some((block, body))
                if !old.is_of(source) && !self.is_now(&old.last().basis, &res.externals) =>
            {
                let laid = self.lay_alone(res, &place, block, body, width);
                old.answered(laid)
            }
            _ => old,
        });
        let own = &doc.blocks()[place.block];
        let block = doc.source(own);
        let old = match old {
            Some(old) if old.is_of(source) && self.holds(&old, &place, res) => {
                return Some(old.stay(place, doc.revision()));
            }
            old => old,
        };
        let now = match (now, old) {
            (None, old) => return old.map(|old| old.wait(place)),
            (Some(now), Some(old)) if !old.is_of(source) && !old.is_due(now) => {
                return Some(old.wait(place));
            }
            (Some(now), old) => (now, old),
        };
        let (now, old) = now;
        let laid = self.lay_alone(res, &place, block, &own.body, width);
        let last = Shot {
            revision: doc.revision(),
            place: place.clone(),
            laid: Arc::new(laid),
        };
        Some(Picture::new(old, place, (block, &own.body), now, last))
    }

    /// Whether the last try would lead to the same now, if the source is the same.
    fn holds(&self, picture: &Picture, place: &Place, res: &Resources) -> bool {
        let basis = &picture.last().basis;
        let numbers = Numbers {
            list: &self.list,
            table: &self.table,
            block: place.block,
        };
        let is_same = |old: &Place| (old.id, &old.subject) == (place.id, &place.subject);
        is_same(picture.shown_at())
            && (basis.used.is_empty() || numbers.agree(&basis.used))
            && self.is_now(basis, &res.externals)
    }

    /// Lays out a subject by itself.
    fn lay_alone(
        &mut self,
        res: &mut Resources,
        place: &Place,
        source: &str,
        body: &Body,
        width: f32,
    ) -> Laid {
        self.work += 1;
        let given = Given {
            document: &self.document,
            numbers: Numbers {
                list: &self.list,
                table: &self.table,
                block: place.block,
            },
            reveal: &Reveal::Nothing,
            room: None,
            looks: self.looks(),
            only: Some(&place.subject),
        };
        let area = Area {
            width,
            ..self.area()
        };
        let laid = lay_out(res, &area, &given, source, body);
        if let Some(press) = &mut self.press {
            press.note(&laid.basis);
        }
        laid
    }

    /// Where the float stands: it keeps its side while it fits there, and is below
    /// if it fits nowhere.
    pub(super) fn choose_side(&mut self) {
        let fits = |rect: Rect| {
            let (top, bottom) = (units(rect.y), units(rect.y + rect.height));
            top >= 0 && bottom <= self.screen()
        };
        let [below, above] = [false, true].map(|is_above| self.float_at(is_above).map(fits));
        let is_above = above == Some(true) && (self.is_above || below != Some(true));
        self.is_news |= is_above != self.is_above;
        self.is_above = is_above;
    }

    /// The rectangle of the float on the screen, above its source or below it.
    /// `None` if no line of the source is on screen.
    fn float_at(&self, is_above: bool) -> Option<Rect> {
        let float = self.float.as_ref()?;
        float.state()?;
        let Place { subject, block, .. } = &float.place;
        let (area, laid) = (self.area(), self.laid(*block)?);
        let metrics = &area.settings.metrics;

        let shown = laid.shown.cover(subject.range.clone());
        let row = |at, side| laid.row_of(Stop { at, side });
        let rows = [
            row(shown.start, Affinity::After),
            row(shown.end, Affinity::Before),
        ];
        let edge = |row: usize| {
            let line = laid.lines[row];
            let map = self.row_map(*block, line.top);
            (map, map.at(line.top), map.at(line.top + line.height))
        };
        let visible = |(map, top, bottom): &(Map, f32, f32)| {
            *bottom > 0.0
                && *top < self.viewport.height()
                && map.x < self.viewport.width()
                && map.left(area.width) > 0.0
        };
        let index = usize::from(!is_above);
        let ends = rows.map(edge);
        let (index, map, upper, lower) = if self.sheets.is_none() {
            // In continuous text the float borders the whole source,
            // even when its first or last line is outside the viewport.
            let (upper, lower) = (ends[0].1, ends[1].2);
            if lower <= 0.0 || upper >= length(self.screen()) {
                return None;
            }
            (index, ends[index].0, upper, lower)
        } else {
            let index = if visible(&ends[index]) {
                index
            } else {
                1 - index
            };
            let (map, upper, lower) = *ends.get(index).filter(|e| visible(e))?;
            (index, map, upper, lower)
        };

        let padding = metrics.padding.get();
        // A mark is as wide as it is high.
        let mark = metrics.text.line;
        let (width, height) = if let Some(shot) = float.shot() {
            let row = shot.laid.sheet.rows.first()?;
            (row.right - row.left, length(shot.laid.height))
        } else {
            (mark, mark)
        };
        let width = (width + 2.0 * padding).min(area.width);
        let cells = laid.cells(rows[index]).iter();
        let own = cells.filter(|cell| shown.contains(&cell.start));
        let left = own.map(|cell| cell.left).fold(f32::INFINITY, f32::min);
        let left = if left.is_finite() { left } else { 0.0 };
        let zoom = self.sheets.as_ref().map_or(1.0, |s| s.paper.zoom());
        Some(Rect {
            x: map.left(left.min(area.width - width).max(0.0)),
            y: if is_above {
                upper - height * zoom
            } else {
                lower
            },
            width: width * zoom,
            height: height * zoom,
        })
    }

    /// What the blocks are set with now.
    fn area(&self) -> Area<'_> {
        let (settings, definitions) = self.settings.as_ref().expect("the view was updated");
        Area {
            settings,
            definitions,
            width: self.area.1,
        }
    }

    /// The float with its rectangle, if it is on screen.
    pub(crate) fn float(&self) -> Option<(&Picture, Rect)> {
        let rect = self.float_at(self.is_above)?;
        let across =
            self.sheets.is_none() || rect.x < self.viewport.width() && rect.x + rect.width > 0.0;
        let is_on = across && units(rect.y) < self.screen() && units(rect.y + rect.height) > 0;
        self.float.as_ref().filter(|_| is_on).map(|one| (one, rect))
    }

    /// The block with the room for the companion, and the room.
    pub(crate) fn room(&self) -> Option<(usize, Room)> {
        self.room
    }

    /// The place of the room in the block, independent of pan and zoom.
    pub(crate) fn panel(&self) -> Option<(&Picture, Rect)> {
        let (block, room) = self.room?;
        let picture = self.companion.as_ref()?;
        let (left, width) = self.area().column(picture.place.depth);
        let rect = Rect {
            x: left,
            y: length(self.laid(block)?.room),
            width,
            height: length(room.height),
        };
        Some((picture, rect))
    }

    pub(crate) fn companion_map(&self) -> Option<Map> {
        let (block, room) = self.room?;
        let top = self.laid(block)?.room;
        let map = self.row_map(block, top);
        Some(Map {
            start: 0,
            end: room.height,
            y: map.at(top),
            ..map
        })
    }

    /// The panel or the ink that still extends out of it in scroll flow.
    pub(crate) fn painted_companion(&self) -> Option<(&Picture, Rect)> {
        let (block, room) = self.room?;
        let picture = self.companion.as_ref()?;
        let (top, laid) = self.placed(block)?;
        let y = top + laid.room;
        if y >= self.screen() || y + room.height <= 0 {
            let shot = picture.shot()?;
            let near = self.near.contains(&self.slots[block].id);
            if !shot.laid.reaches(-y..self.screen() - y, near) {
                return None;
            }
        }
        let (x, width) = self.area().column(picture.place.depth);
        Some((
            picture,
            Rect {
                x: x + self.left(),
                y: length(y),
                width,
                height: length(room.height),
            },
        ))
    }

    /// Logical visibility for queries and external requests.
    pub(crate) fn companion(&self) -> Option<(&Picture, Rect)> {
        let (picture, area) = self.panel()?;
        let map = self.companion_map()?;
        let rect = map.rect(area.x, 0, area.width, map.end);
        let visible = rect.y < self.viewport.height()
            && rect.y + rect.height > 0.0
            && rect.x < self.viewport.width()
            && rect.x + rect.width > 0.0;
        visible.then_some((picture, rect))
    }
}
