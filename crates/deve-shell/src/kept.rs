//! Only controls in an acknowledged picture can authorize a mutation.
use super::*;
use deve_editor::{DraftId, Half, Swap, Words};
use msg::desktop as m;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Draft(DraftId, Half),
    Earlier(usize),
    Input(usize),
    Offline(deve_model::RepoId, Address, usize),
    Disk,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    target: TargetId,
    source: Source,
    words: Words,
    marked: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum Button {
    Expand,
    Copy,
    Put,
    Discard,
    Close,
    Page(bool),
    Retry,
    CopyAll,
    Give,
    Read(deve_model::RepoId, Address),
    Open(Id),
    Dismiss(std::path::PathBuf),
    Reveal(std::path::PathBuf),
    Refresh,
    Details(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hit {
    row: Option<std::rc::Rc<Row>>,
    button: Button,
    confirm: bool,
}
// A source index is relative to the complete list, never the viewport.
// Keep it separate from the immutable hit used to validate a press. Only a
// known removal can renumber identical siblings.
#[derive(Clone, PartialEq)]
pub(super) struct Part {
    hit: Hit,
    line: usize,
    index: Option<usize>,
}
impl Part {
    fn new(hit: &Hit, line: usize) -> Self {
        let index = hit.row.as_ref().and_then(|row| match row.source {
            Source::Input(i) | Source::Earlier(i) => Some(i),
            _ => None,
        });
        Self {
            hit: hit.clone(),
            line,
            index,
        }
    }
    fn removed(&mut self, source: Source) -> bool {
        let Some(row) = &self.hit.row else {
            return false;
        };
        match (row.source, source, &mut self.index) {
            (Source::Input(_), Source::Input(i), Some(j))
            | (Source::Earlier(_), Source::Earlier(i), Some(j)) => {
                if i == *j {
                    return true;
                }
                if i < *j {
                    *j -= 1;
                }
                false
            }
            _ => row.source == source,
        }
    }
    pub(super) fn same_subject(&self, other: &Self) -> bool {
        if self.line != other.line
            || self.index != other.index
            || self.hit.button != other.hit.button
            || self.hit.confirm != other.hit.confirm
        {
            return false;
        }
        match (&self.hit.row, &other.hit.row) {
            (Some(a), Some(b)) => {
                // Input and earlier indices are lookup positions. Removing a
                // sibling shifts them. Compare all the words, never a preview.
                let same = matches!(
                    (a.source, b.source),
                    (Source::Input(_), Source::Input(_)) | (Source::Earlier(_), Source::Earlier(_))
                ) || a.source == b.source;
                same && a.target == b.target && a.marked == b.marked && a.words == b.words
            }
            (None, None) => true,
            _ => false,
        }
    }
}
// Bind the question to every line, including those outside the viewport.
// Hit shares the underlying Row with its other lines.
#[derive(PartialEq)]
struct Layout {
    lines: Vec<(String, Option<Hit>)>,
    first: usize,
    bounds: [f32; 5],
}
#[derive(Default)]
pub(super) struct Drawer {
    pub open: bool,
    offered: Option<TargetId>,
    first: usize,
    more: bool,
    previous: usize,
    next: usize,
    pub focus: Option<usize>,
    resting: bool,
    contents: Vec<Hit>,
    question: Option<Hit>,
    layout: Option<Layout>,
    expanded: Option<std::rc::Rc<Row>>,
    current: Vec<Hit>,
    shown: Vec<Hit>,
    changed: bool,
    copying: Option<(Ticket, Hit)>,
    failed_copy: Option<Hit>,
}
impl Drawer {
    pub(super) fn select(&mut self, index: Option<usize>) {
        self.focus = index;
        self.resting = false;
    }
    // A refresh may change every button at once. Keep the ordinal of the
    // block being read, never the ordinal of a destructive action.
    fn reconcile_focus(&mut self, hits: &[Hit], changed: bool, opening: bool) {
        if opening || self.focus.is_some() && (changed || self.current != hits) {
            let end = (self.focus.unwrap_or(0) + 1).min(self.current.len());
            let ordinal = self.current[..end]
                .chunk_by(|a, b| a.row == b.row)
                .filter(|part| part[0].row.is_some())
                .count()
                .saturating_sub(1);
            let mut texts = hits
                .iter()
                .enumerate()
                .filter(|(i, h)| h.button == Button::Expand && (*i == 0 || hits[*i - 1] != **h));
            let index = if opening {
                texts.find(|(_, h)| self.question.as_ref().is_some_and(|q| q.row == h.row))
            } else {
                texts.take(ordinal + 1).last()
            };
            // Slot zero is the close button. At rest it denotes the
            // adjacent heading instead, until an explicit Tab or click.
            self.focus = Some(index.map_or(0, |(i, _)| i));
            self.resting = true;
        }
    }
    fn copy(&mut self, slot: &mut Option<Effect>, hit: Hit, text: String) {
        if slot.is_some() {
            return;
        }
        let ticket = Ticket(Default::default());
        self.copying = Some((ticket.clone(), hit));
        *slot = Some(Effect::Write(ticket, text));
    }
    pub(super) fn asking(&self) -> bool {
        self.question.is_some()
    }
    pub(super) fn can_page(&self, down: bool) -> bool {
        self.open && if down { self.more } else { self.first > 0 }
    }
    pub(super) fn page(&mut self, down: bool) {
        if self.can_page(down) {
            self.first = if down { self.next } else { self.previous };
            // Even two pages of identical lines require a fresh focus.
            self.select(Some(0));
            self.resting = true;
        }
    }
    pub fn present(&mut self) {
        self.shown.clone_from(&self.current)
    }
    fn lines(
        &mut self,
        rows: Vec<Row>,
        path: &str,
        lang: Lang,
        put: bool,
        discard: bool,
    ) -> Vec<(String, Option<Hit>)> {
        let mut lines = vec![];
        for row in rows {
            let r = std::rc::Rc::new(row);
            let hit = |button, confirm| Hit {
                row: Some(r.clone()),
                button,
                confirm,
            };
            let asked = |button| self.question.as_ref() == Some(&hit(button, false));
            if !path.is_empty() {
                let age = if matches!(r.source, Source::Earlier(_)) {
                    m::earlier(lang)
                } else {
                    m::session(lang)
                };
                lines.push((format!("{age} · {path}"), None));
            }
            if r.marked {
                lines.push((m::mark(lang).into(), None))
            }
            let full = self.expanded.as_ref() == Some(&r);
            let mut limit = if full { usize::MAX } else { 6 };
            let mut more = false;
            'words: for swap in &r.words {
                for (gone, text) in [(true, &swap.gone), (false, &swap.come)] {
                    if text.is_empty() {
                        continue;
                    }
                    for line in text.split('\n') {
                        let shown = printable(line);
                        let mut chars = shown.chars().peekable();
                        loop {
                            if limit == 0 {
                                more = true;
                                break 'words;
                            }
                            let mut text = String::new();
                            for c in chars.by_ref().take(16) {
                                text.push(c);
                                if gone {
                                    text.push('\u{336}')
                                }
                            }
                            lines.push((text, Some(hit(Button::Expand, false))));
                            limit -= 1;
                            if chars.peek().is_none() {
                                break;
                            }
                        }
                    }
                }
            }
            if more {
                lines.push((
                    format!("…  {}", m::read(lang)),
                    Some(hit(Button::Expand, false)),
                ));
            }
            if put {
                let yes = asked(Button::Put);
                lines.push((
                    (if yes { m::anyway(lang) } else { m::put(lang) }).into(),
                    Some(hit(Button::Put, yes)),
                ));
            }
            lines.push((m::copy(lang).into(), Some(hit(Button::Copy, false))));
            if discard {
                let yes = asked(Button::Discard);
                lines.push((
                    (if yes {
                        m::forever(lang)
                    } else {
                        m::discard(lang)
                    })
                    .into(),
                    Some(hit(Button::Discard, yes)),
                ));
            }
        }
        lines
    }
}
fn count_texts(l: Lang, n: u64) -> String {
    if n == 1 {
        m::one_text(l).into()
    } else {
        m::count(l, n)
    }
}

// The panel elides overflowing labels. A cause or a file name must
// remain readable in the 302-point line, including in Chinese.
fn detail(lines: &mut Vec<(String, Option<Hit>)>, text: &str) {
    for mut rest in text.lines() {
        while !rest.is_empty() {
            let mut width = 0;
            let mut stop = rest.len();
            let mut space = None;
            for (at, c) in rest.char_indices() {
                width += if c.is_ascii_lowercase() || c.is_ascii_digit() || c == ' ' {
                    1
                } else {
                    2
                };
                if c == ' ' {
                    space = Some(at)
                }
                if width > 28 {
                    stop = space.filter(|&x| x > 0).unwrap_or(at);
                    break;
                }
            }
            lines.push((rest[..stop].into(), None));
            rest = &rest[stop..];
            if let Some(next) = rest.strip_prefix(' ') {
                rest = next
            }
        }
    }
}
impl Opening {
    fn at_risk(&self) -> Option<Row> {
        let e = self
            .editor
            .as_ref()
            .filter(|_| self.retry && !self.leaving())?;
        let mut backup = e.backup();
        self.input.include(&mut backup);
        let mut words = vec![Swap {
            come: e.view().to_string(),
            gone: String::new(),
        }];
        for entry in backup {
            words.extend(entry.words)
        }
        Some(Row {
            target: self.input.id,
            source: Source::Disk,
            words,
            marked: true,
        })
    }
    fn kept_rows(&self) -> Vec<Row> {
        let mut rows = vec![];
        let target = self.input.id;
        let Some(e) = self.editor.as_ref() else {
            return rows;
        };
        for d in e.drafts() {
            for (half, part) in [(Half::Perhaps, d.perhaps()), (Half::Rest, d.rest())] {
                if let Some(part) = part {
                    rows.push(Row {
                        source: Source::Draft(d.id(), half),
                        target,
                        words: part.words().clone(),
                        marked: half == Half::Perhaps,
                    })
                }
            }
        }
        for (i, text) in self.input.refused.iter().enumerate() {
            rows.push(Row {
                target,
                source: Source::Input(i),
                words: vec![Swap {
                    gone: String::new(),
                    come: text.clone(),
                }],
                marked: false,
            })
        }
        for (i, text) in e.earlier().iter().enumerate() {
            rows.push(Row {
                target,
                source: Source::Earlier(i),
                words: text.words.clone(),
                marked: text.perhaps,
            })
        }
        rows
    }
    fn count_kept(&self) -> usize {
        self.input.refused.len()
            + self.editor.as_ref().map_or(0, |e| {
                e.earlier().len()
                    + e.drafts()
                        .iter()
                        .map(|d| {
                            usize::from(d.perhaps().is_some()) + usize::from(d.rest().is_some())
                        })
                        .sum::<usize>()
            })
    }
    fn can_discard(&self) -> bool {
        !self.retry
            && !self.failed
            && !self.leaving()
            && self.editor.as_ref().is_some_and(
                |e| !matches!(e.access(),deve_editor::Access::Paused(c) if c.as_str()=="ClientIo"),
            )
    }
    // An identical sibling can replace the erased text in the very same
    // slot. Retire its old controls before matching the surviving rows.
    fn retire_row(&mut self, source: Source) {
        for w in &mut self.panel.widgets {
            if let Some(Subject::Recovery(part)) = w.owner.as_deref_mut()
                && part.removed(source)
            {
                w.owner = None;
            }
        }
    }
    pub(super) fn retire_front_input(&mut self) {
        self.retire_row(Source::Input(0));
    }
    fn recover(&mut self, source: &Source, put: bool) -> Result<(), deve_editor::InputError> {
        let now = self.now;
        let e = self.editor.as_mut().unwrap();
        match (*source, put) {
            (Source::Draft(id, half), true) => {
                let changes = e.put_back(now, id, half)?;
                if let Some(h) = changes.hunks().next() {
                    e.select(
                        now,
                        deve_editor::Selection::caret(deve_editor::Pos(h.at.0 + h.inserted_len)),
                    )
                }
            }
            (Source::Offline(..) | Source::Disk, _) => {
                return Err(deve_editor::InputError::NoDraft);
            }
            (Source::Earlier(i), true) => {
                e.put_in(now, i)?;
            }
            (Source::Input(i), true) => {
                e.end_step(now);
                e.insert(now, &self.input.refused[i])?;
                self.input.refused.remove(i);
                e.end_step(now);
            }
            (Source::Draft(id, half), false) => e.discard(now, id, half)?,
            (Source::Earlier(i), false) => e.discard_earlier(now, i)?,
            (Source::Input(i), false) => {
                self.input.refused.remove(i);
            }
        }
        self.retire_row(*source);
        self.save_list();
        let scroll = commands::bring(self.editor.as_mut().unwrap()).unwrap_or(Scroll::Keep);
        self.refresh(scroll, false);
        Ok(())
    }
}
impl Shell {
    pub(super) fn drawer(&mut self, open: bool) {
        if !open {
            self.offline.close()
        }
        let retain = open && self.kept.focus.is_some();
        self.kept = Drawer {
            open,
            focus: retain.then_some(0),
            resting: retain,
            offered: Some(self.active.input.id),
            ..Default::default()
        };
        self.active.panel.drawer = open;
        self.active.refresh(Scroll::Keep, false);
    }
    pub(super) fn offer_kept(&mut self) {
        if self.active.retry && !self.kept.open
            || self.kept.offered != Some(self.active.input.id) && self.active.count_kept() > 0
        {
            self.drawer(true)
        }
    }
    pub(super) fn kept_message(&self) -> Option<(String, Action, &'static str)> {
        let n = self.active.count_kept();
        let l = self.language();
        (n > 0
            && !self.active.confirming()
            && !self.active.retry
            && !self.active.lost_on_close
            && !self.active.leaving())
        .then(|| (count_texts(l, n as u64), Action::Kept, m::kept(l)))
    }
    pub(super) fn kept_widgets(&mut self, list: &mut Vec<Widget>) {
        if !self.kept.open {
            if !self.page.start {
                self.active.panel.layers[PanelId::Recovery as usize].place(None)
            }
            return;
        }
        let l = self.language();
        let rows = self.active.kept_rows();
        let mut lines = self.kept.lines(
            rows,
            &self.side.path(self.doc),
            l,
            self.active.gate().is_ok(),
            self.active.can_discard(),
        );
        if let Some(row) = self.active.at_risk() {
            let row = std::rc::Rc::new(row);
            let hit = |button, confirm| Hit {
                row: Some(row.clone()),
                button,
                confirm,
            };
            let asked = self.kept.question.as_ref() == Some(&hit(Button::Give, false));
            let mut disk = vec![
                (m::disk(l).to_owned(), None),
                (m::retry(l).into(), Some(hit(Button::Retry, false))),
                (m::copy_all(l).into(), Some(hit(Button::CopyAll, false))),
            ];
            if asked || self.kept.expanded.as_ref() == Some(&row) {
                for word in &row.words {
                    for t in [&word.gone, &word.come] {
                        for line in t.split('\n').filter(|s| !s.is_empty()) {
                            let shown = printable(line);
                            let mut chars = shown.chars().peekable();
                            while chars.peek().is_some() {
                                disk.push((
                                    chars.by_ref().take(16).collect::<String>(),
                                    Some(hit(Button::Expand, false)),
                                ))
                            }
                        }
                    }
                }
            }
            disk.push((
                (if asked { m::give_final(l) } else { m::give(l) }).into(),
                Some(hit(Button::Give, asked)),
            ));
            disk.append(&mut lines);
            lines = disk;
        }
        self.offline_lines(&mut lines);
        if let Some(failed) = &self.kept.failed_copy
            && let Some(i) = lines.iter().position(|(_, h)| h.as_ref() == Some(failed))
        {
            let after = i
                + 1
                + usize::from(
                    lines
                        .get(i + 1)
                        .is_some_and(|(_, h)| matches!(h,Some(h) if h.button==Button::Discard)),
                );
            lines.insert(after, (m::copy_failed(l).into(), None));
        }
        if lines.is_empty() {
            lines.push((m::empty(l).into(), None))
        }
        let d = &mut self.kept;
        let p = &mut self.active.panel;
        let (x, top, width) = if self.page.start {
            (
                (p.width() - 600.) / 2.,
                list.last().map_or(120., |w| w.rect.y + w.rect.height + 12.),
                600.,
            )
        } else {
            let x = p.width() - 320.;
            p.layers[PanelId::Recovery as usize].place(Some(deve_render::Rect {
                x,
                y: 38.,
                width: 320.,
                height: p.height() - 68.,
            }));
            (x + 9., 44., 302.)
        };
        let opening = d.question.is_some() && d.layout.is_none();
        if d.question.is_some() {
            let layout = Layout {
                // Continuation lines share a potentially very large Row.
                // Compare it once per block, not once per 16 characters.
                lines: lines
                    .iter()
                    .enumerate()
                    .map(|(i, (name, hit))| {
                        let continuation = i > 0
                            && hit.as_ref().is_some_and(|h| {
                                h.button == Button::Expand && lines[i - 1].1.as_ref() == Some(h)
                            });
                        (name.clone(), if continuation { None } else { hit.clone() })
                    })
                    .collect(),
                first: d.first,
                bounds: [x, top, width, p.height(), p.dimensions().2],
            };
            if let Some(previous) = &d.layout {
                if previous != &layout {
                    // Rebuild without a confirmation before publishing any hits.
                    d.question = None;
                    return self.kept_widgets(list);
                }
            } else {
                d.layout = Some(layout);
            }
        } else {
            d.layout = None;
        }
        // Compare hidden blocks as well, sharing continuation lines.
        let contents: Vec<_> = lines
            .chunk_by(|a, b| a.1 == b.1)
            .filter_map(|part| part[0].1.clone())
            .collect();
        let head = list.len();
        let mut hits = vec![];
        let mut add =
            |name: String, hit: Option<Hit>, rect: [f32; 4], heading: bool, part: usize| {
                let action = if let Some(hit) = hit {
                    hits.push(hit);
                    Action::Line(hits.len() - 1)
                } else if heading {
                    Action::Drawer
                } else {
                    Action::Label
                };
                let mut w = Widget::new(
                    action,
                    if matches!(action, Action::Label | Action::Drawer) {
                        Role::Label
                    } else {
                        Role::Button
                    },
                    name,
                    rect,
                );
                if let Action::Line(i) = action {
                    w.identify(Subject::Recovery(Part::new(&hits[i], part)));
                    let text = hits[i].button == Button::Expand;
                    if text {
                        w.role = Role::Label;
                    }
                    w.field_bg = text;
                    w.selected = !text && !heading;
                    w.bold = heading || hits[i].confirm;
                } else {
                    w.bold = heading;
                    w.secondary = !heading;
                }
                w.overlay = Some(PanelId::Recovery);
                list.push(w)
            };
        add(
            if d.changed { m::changed(l) } else { m::kept(l) }.into(),
            None,
            [x + 26., top, width - 98., 26.],
            true,
            0,
        );
        add(
            "×".into(),
            Some(Hit {
                button: Button::Close,
                row: None,
                confirm: false,
            }),
            [x, top, 26., 26.],
            true,
            0,
        );
        let start = top + 32.;
        let bottom = p.height() - if self.page.start { 4. } else { 32. };
        let mut y = start;
        d.previous = 0;
        d.next = d.first;
        // Scroll whole lines, keeping the actions in one indivisible row.
        let mut lines = lines.into_iter().peekable();
        let mut index = 0;
        let mut part = 0;
        d.more = false;
        while let Some((name, hit)) = lines.next() {
            let actions = |h: &Option<Hit>| {
                h.as_ref().is_some_and(|h| {
                    matches!(h.button, Button::Put | Button::Copy | Button::Discard)
                })
            };
            let group = actions(&hit);
            let mut items = vec![(name, hit)];
            if group {
                while lines.peek().is_some_and(|(_, h)| actions(h)) {
                    items.push(lines.next().unwrap());
                }
            }
            index += 1;
            let text = items[0]
                .1
                .as_ref()
                .is_some_and(|h| h.button == Button::Expand);
            part = if text { part + 1 } else { 0 };
            let h = if text {
                22.
            } else if items[0].1.is_some() {
                26.
            } else {
                21.
            };
            let gap = if group {
                12.
            } else if text && lines.peek().is_some_and(|(_, h)| actions(h)) {
                5.
            } else if text {
                0.
            } else {
                3.
            };
            if index <= d.first {
                // Replay page breaks through the skipped prefix. A short
                // last page still returns to the start of the previous one.
                if y + h > bottom {
                    d.previous = index - 1;
                    y = start;
                }
                y += h + gap;
                if index == d.first {
                    y = start;
                }
                continue;
            }
            if y + h > bottom {
                d.next = index - 1;
                d.more = d.next > d.first;
                break;
            }
            let confirming = items.iter().any(|(_, h)| {
                h.as_ref()
                    .is_some_and(|h| h.confirm && h.button == Button::Discard)
            });
            let mut left = x;
            for (name, hit) in items {
                let mut len = width;
                if let Some(t) = &hit
                    && !text
                {
                    len = match t.button {
                        Button::Put if t.confirm => 126.,
                        Button::Put => 78.,
                        Button::Copy => 56.,
                        Button::Discard if t.confirm => 124.,
                        Button::Discard => 70.,
                        _ => (name
                            .chars()
                            .map(|c| if c.is_ascii() { 8. } else { 14. })
                            .sum::<f32>()
                            + 18.)
                            .min(width),
                    };
                    if t.button == Button::Give || t.button == Button::Copy && confirming {
                        left = x + width - len;
                    }
                    if t.button == Button::Discard {
                        // The destructive confirmation must never cover the first press.
                        left = if t.confirm { x + 86. } else { x + width - len };
                    }
                }
                add(name, hit, [left, y, len, h], false, part);
                left += len + 6.;
            }
            y += h + gap;
        }
        // Native adapters that only expose Press can page with these too.
        for (down, glyph, offset) in [(false, "↑", 72.), (true, "↓", 36.)] {
            if d.can_page(down) {
                add(
                    glyph.into(),
                    Some(Hit {
                        row: None,
                        button: Button::Page(down),
                        confirm: false,
                    }),
                    [x + width - offset, top, 34., 26.],
                    true,
                    0,
                );
            }
        }
        if index <= d.first && d.first > 0 {
            d.first = 0;
            list.truncate(head);
            return self.kept_widgets(list);
        }
        d.reconcile_focus(&hits, d.contents != contents, opening);
        d.contents = contents;
        if let Some(i) = d.focus
            && self.picker.is_none()
            && self.actions.edit.is_none()
        {
            let heading = i == 0 && d.resting;
            for (j, w) in list.iter_mut().enumerate() {
                w.focus = if heading {
                    j == head
                } else {
                    w.action == Action::Line(i)
                };
            }
        }
        if d.current != hits {
            p.damage(PanelId::Recovery);
            d.current = hits;
        }
    }
    fn offline_lines(&mut self, lines: &mut Vec<(String, Option<Hit>)>) {
        let Some(data) = &self.offline.inventory else {
            return;
        };
        let l = self.language();
        let list = &data.list;
        let button = |b| {
            Some(Hit {
                button: b,
                row: None,
                confirm: false,
            })
        };
        let mut extra = vec![];
        if list.more {
            extra.push((m::more(l).into(), button(Button::Refresh)))
        }
        if list.changing {
            extra.push((m::changing(l).into(), button(Button::Refresh)))
        }
        let mut repos = std::collections::BTreeSet::new();
        repos.extend(list.documents.iter().filter(|d| !d.open).map(|d| d.repo));
        repos.extend(list.rejected.iter().map(|r| r.repo));
        repos.extend(list.commands.iter().map(|r| r.repo));
        let hex = |id: [u8; 32]| {
            id[..4]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        for repo in repos
            .into_iter()
            .filter(|repo| self.offline.repo.is_none_or(|r| *repo == r))
        {
            if self.page.start {
                extra.push((
                    self.page
                        .repository_name(repo.0)
                        .unwrap_or_else(|| hex(repo.0)),
                    None,
                ))
            }
            for d in list.documents.iter().filter(|d| d.repo == repo && !d.open) {
                let id = d.address.doc;
                let live =
                    !self.page.start && self.side.live(id) && d.address.branch == self.branch;
                let name = if live {
                    self.side.path(id)
                } else {
                    format!("{} · {}", m::unnamed(l), hex(id.0))
                };
                let mut count = 0;
                let mut size = 0;
                let mut time = 0;
                for t in d.texts.iter().filter(|t| !t.open) {
                    count += 1;
                    size += t.come + t.gone;
                    time = time.max(
                        t.modified
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs(),
                    )
                }
                extra.push((name, None));
                extra.push((format!("{} · {size} B", count_texts(l, count)), None));
                if time > 0 {
                    let minutes = data.read_at.saturating_sub(time) / 60;
                    let when = if minutes == 0 {
                        m::now(l).into()
                    } else if minutes < 60 {
                        m::minutes(l, minutes)
                    } else if minutes < 1440 {
                        m::hours(l, minutes / 60)
                    } else {
                        m::days(l, minutes / 1440)
                    };
                    extra.push((when, None));
                }
                if live && self.page.paused.is_none() && self.doc != id {
                    extra.push((m::open(l).into(), button(Button::Open(id))))
                }
                if !live && !self.page.start {
                    extra.push((m::gone(l).into(), None))
                }
                extra.push((m::read(l).into(), button(Button::Read(repo, d.address))));
                if let Some(texts) = self.offline.reading(repo, d.address) {
                    let rows = texts
                        .iter()
                        .enumerate()
                        .map(|(j, t)| Row {
                            target: self.active.input.id,
                            words: t.words.clone(),
                            source: Source::Offline(repo, d.address, j),
                            marked: true,
                        })
                        .collect();
                    extra.extend(self.kept.lines(rows, "", l, false, false))
                }
            }
            let full = |id: [u8; 32]| id.iter().map(|b| format!("{b:02x}")).collect::<String>();
            extra.push((
                m::details(l).into(),
                button(Button::Details(
                    std::iter::once(full(repo.0))
                        .chain(
                            list.documents
                                .iter()
                                .filter(|d| d.repo == repo && !d.open)
                                .map(|d| full(d.address.doc.0)),
                        )
                        .collect::<Vec<_>>()
                        .join("\n"),
                )),
            ));
            for r in list.rejected.iter().filter(|r| r.repo == repo) {
                let name = r.node.map_or_else(
                    || "—".into(),
                    |n| {
                        if self.side.live(n) {
                            self.side.title(n)
                        } else {
                            hex(n.0)
                        }
                    },
                );
                let reason = deve_i18n::error(r.code.name(), l).unwrap_or(r.code.name());
                extra.push((name, None));
                detail(
                    &mut extra,
                    if r.method.name() == "doc.edit" {
                        m::edit_failed(l)
                    } else {
                        m::operation_failed(l)
                    },
                );
                detail(&mut extra, reason);
                extra.push((
                    m::dismiss(l).into(),
                    button(Button::Dismiss(r.record.path().into())),
                ))
            }
            for c in list
                .commands
                .iter()
                .filter(|c| c.repo == repo && !c.state.is_end())
            {
                let (verb, name) = actions::description(&c.command, l, &self.side);
                detail(&mut extra, m::waiting(l));
                detail(&mut extra, verb);
                detail(&mut extra, &name);
            }
        }
        for (p, _) in &list.unreadable {
            extra.push((
                printable(&p.file_name().unwrap_or_default().to_string_lossy()),
                None,
            ));
            extra.push((m::reveal(l).into(), button(Button::Reveal(p.clone()))))
        }
        lines.extend(extra)
    }
    pub(super) fn page_title(&self, i: usize) -> Option<&'static str> {
        match self.kept.current.get(i)?.button {
            Button::Page(true) => Some(m::next_page(self.language())),
            Button::Page(false) => Some(m::previous_page(self.language())),
            _ => None,
        }
    }
    pub(super) fn subject(&self, i: usize) -> Option<String> {
        let hit = self.kept.current.get(i)?;
        if hit.button == Button::Close {
            return Some(msg::command::close(self.language()).into());
        }
        if hit.button == Button::Expand {
            return None;
        }
        let row = hit.row.as_ref()?;
        let index = self.kept.current[..=i]
            .chunk_by(|a, b| a.row == b.row)
            .filter(|part| part[0].row.is_some())
            .count();
        let text = row
            .words
            .iter()
            .flat_map(|w| [&w.come, &w.gone])
            .find(|s| !s.is_empty())?;
        Some(format!(
            "{} {index} · {}",
            m::kept(self.language()),
            printable(&text.chars().take(48).collect::<String>())
        ))
    }
    pub(super) fn inert_text(&self, i: usize) -> bool {
        self.question_text(i) || i != 0 && self.kept.resting && self.kept.focus == Some(i)
    }
    fn question_text(&self, i: usize) -> bool {
        self.kept.current.get(i).is_some_and(|h| {
            h.button == Button::Expand
                && self.kept.question.as_ref().is_some_and(|q| q.row == h.row)
        })
    }
    pub(super) fn kept_press(&mut self, i: usize) {
        if self.question_text(i) {
            return;
        }
        let d = &mut self.kept;
        let question = d.question.take();
        d.layout = None;
        d.changed = false;
        let Some(hit) = d.shown.get(i).cloned() else {
            d.changed = true;
            return;
        };
        if self.active.panel.layers[PanelId::Recovery as usize].dirty
            || d.current.get(i) != Some(&hit)
        {
            d.changed = true;
            return;
        }
        {
            match hit.button.clone() {
                Button::Page(down) => {
                    d.page(down);
                    return;
                }
                Button::Read(repo, address) => {
                    self.offline.requested = Some(Scan::Read(repo, address));
                    return;
                }
                Button::Open(id) => {
                    self.show_document(id);
                    return;
                }
                Button::Reveal(path) => {
                    self.page.request = Some(DesktopAction::Reveal(path));
                    return;
                }
                Button::Dismiss(path) => {
                    self.offline.requested = Some(Scan::Dismiss(path));
                    return;
                }
                Button::Details(text) => {
                    d.copy(&mut self.active.effect, hit, text);
                    return;
                }
                Button::Refresh => {
                    self.offline.requested = Some(Scan::Refresh);
                    return;
                }
                _ => {}
            }
        }
        let Some(row) = &hit.row else {
            self.drawer(false);
            return;
        };
        if row.source == Source::Disk {
            if self.active.at_risk().as_ref() != Some(row) {
                d.changed = true;
                return;
            }
            match hit.button {
                Button::Retry => self.active.handle(self.active.now, Event::Close),
                Button::CopyAll => d.copy(
                    &mut self.active.effect,
                    hit.clone(),
                    row.words[0].come.clone(),
                ),
                Button::Give if !hit.confirm => {
                    d.expanded = hit.row.clone();
                    d.question = Some(hit)
                }
                Button::Give
                    if question
                        == Some(Hit {
                            confirm: false,
                            ..hit.clone()
                        }) =>
                {
                    self.active.document.take();
                    self.active.stopped = true;
                    self.active.effect = Some(Effect::Quit);
                    self.drawer(false);
                }
                _ => d.changed = true,
            }
            return;
        }
        if !matches!(row.source, Source::Offline(..)) && !self.active.kept_rows().contains(row) {
            d.changed = true;
            return;
        }
        let put = hit.button == Button::Put;
        match hit.button {
            Button::Expand => {
                d.expanded = if d.expanded.as_ref() == Some(row) {
                    None
                } else {
                    Some(row.clone())
                };
            }
            Button::Copy => {
                let raw = row
                    .words
                    .iter()
                    .map(|w| w.come.as_str())
                    .collect::<String>();
                let raw = if raw.is_empty() {
                    row.words.iter().map(|w| w.gone.as_str()).collect()
                } else {
                    raw
                };
                d.copy(&mut self.active.effect, hit, raw);
            }
            Button::Put | Button::Discard => {
                if self.active.leaving()
                    || if put {
                        self.active.gate().is_err()
                    } else {
                        !self.active.can_discard()
                    }
                {
                    d.changed = true;
                    return;
                }
                if !put || row.marked {
                    if !hit.confirm {
                        d.expanded = Some(row.clone());
                        d.question = Some(hit);
                        return;
                    }
                    if question
                        != Some(Hit {
                            confirm: false,
                            ..hit.clone()
                        })
                    {
                        d.changed = true;
                        return;
                    }
                }
                d.changed = self.active.recover(&row.source, put).is_err();
                d.expanded = None;
            }
            _ => unreachable!(),
        }
    }
    pub(super) fn covered(&self, x: f32, y: f32) -> bool {
        (self.kept.open || self.page.start)
            && self.active.panel.layers[PanelId::Recovery as usize]
                .frame
                .is_some_and(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)
    }
    pub(super) fn kept_event(&mut self, e: &Event) -> bool {
        if let Event::Taken(ticket, ok) = e
            && self.kept.copying.as_ref().is_some_and(|(t, _)| t == ticket)
        {
            let (_, hit) = self.kept.copying.take().unwrap();
            self.kept.failed_copy = (!ok).then_some(hit);
            return true;
        }
        if !self.kept.open || self.picker.is_some() {
            return false;
        }
        match *e {
            Event::LinkDown(x, y, _) | Event::CommandPress(x, y) | Event::Middle(x, y)
                if self.covered(x, y) =>
            {
                return true;
            }
            Event::Press(x, y, ..) if self.actions.edit.is_some() => return self.covered(x, y),
            _ if self.actions.edit.is_some() => return false,
            Event::Press(x, y, 1, _) | Event::LinkDown(x, y, _) | Event::CommandPress(x, y)
                if !self.covered(x, y) || self.page.start =>
            {
                self.kept.select(None)
            }
            _ => {}
        }
        let d = &mut self.kept;
        let p = &self.active.panel;
        match *e {
            Event::Key(KeyPress::Escape) => self.drawer(false),
            Event::Insert(_) if d.focus.is_some() => self.missed(self.active.now),
            Event::Key(KeyPress::Tab(back)) => {
                let n = d.current.len().max(1);
                let i = d.focus.unwrap_or(0);
                d.select(Some((i + if back { n - 1 } else { 1 }) % n));
            }
            Event::Key(KeyPress::Enter) => {
                let Some(i) = d.focus else { return false };
                if !d.resting {
                    self.kept_press(i)
                }
            }
            Event::Press(x, y, count, _)
                if p.layers[PanelId::Recovery as usize].frame.is_some_and(|r| {
                    x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
                }) && (!self.page.start
                    || p.widgets
                        .iter()
                        .any(|w| matches!(w.action, Action::Line(_)) && w.hit(x, y))) =>
            {
                if count > 1 {
                    return true;
                }
                if let Some(Action::Line(i)) = p
                    .widgets
                    .iter()
                    .rev()
                    .find(|w| w.hit(x, y))
                    .map(|w| w.action)
                {
                    d.select(Some(i));
                    self.kept_press(i)
                }
            }
            Event::Wheel(x, _, dy) if self.page.start || x >= p.width() - 320. => {
                d.first =
                    d.first
                        .saturating_add_signed(if dy > 0. { isize::from(d.more) } else { -1 })
            }
            Event::Key(KeyPress::Up) if d.focus.is_some() => d.first = d.first.saturating_sub(1),
            Event::Key(KeyPress::Down) if d.focus.is_some() => d.first += usize::from(d.more),
            _ => {
                if matches!(
                    e,
                    Event::Press(..)
                        | Event::Invoke(_)
                        | Event::Close
                        | Event::Command(_)
                        | Event::Insert(_)
                        | Event::Key(_)
                ) {
                    d.question = None
                }
                return false;
            }
        }
        true
    }
}
#[cfg(test)]
fn show(s: &mut Shell) {
    s.sync_ui();
    let layer = s.panels()[PanelId::Recovery as usize];
    let r = layer.frame.unwrap();
    let mut buf = vec![0; r.width as usize * r.height as usize * 4];
    s.draw(layer.id, &mut buf, r.width as u32).unwrap();
    s.presented(layer);
}
#[cfg(test)]
fn press(s: &mut Shell, button: Button, n: usize) {
    show(s);
    let i = s
        .kept
        .shown
        .iter()
        .enumerate()
        .filter(|(_, h)| h.button == button)
        .nth(n)
        .unwrap()
        .0;
    s.kept_press(i);
    s.sync_ui();
}
#[cfg(test)]
pub(super) fn history(s: &mut Shell, seed: u32) {
    let now = s.active.now;
    let mut start = fixture::start("abc");
    for (i, c) in ["a", "甲", "乙"].into_iter().enumerate() {
        start.earlier.push(deve_editor::Kept {
            edit: None,
            perhaps: i == 0,
            words: vec![Swap {
                gone: String::new(),
                come: c.into(),
            }],
        });
    }
    let before = start.earlier.clone();
    s.active.editor = Some(Editor::open(start, now).unwrap());
    s.drawer(true);
    let check = |s: &Shell, discarded: Option<&str>| {
        let view = s.active.editor.as_ref().unwrap().view().to_string();
        let rows = s.active.kept_rows();
        for c in ["a", "甲", "乙"] {
            let held = rows.iter().find(|r| r.words[0].come == c);
            assert!(
                view.contains(c) || held.is_some() || discarded == Some(c),
                "{seed} {c}"
            );
            if let Some(r) = held
                && view.contains(c)
            {
                assert!(r.marked, "{seed} {c}")
            }
        }
    };
    check(s, None);
    press(s, Button::Expand, 0);
    check(s, None);
    press(s, Button::Copy, 1);
    assert!(matches!(s.active.effect.take(),Some(Effect::Write(_,text))if text=="甲"));
    check(s, None);
    let discard = seed.is_multiple_of(2);
    let action = if discard {
        Button::Discard
    } else {
        Button::Put
    };
    let n = usize::from(discard);
    press(s, action.clone(), n);
    check(s, None);
    assert_eq!(s.active.count_kept(), 3);
    press(s, action, n);
    assert_eq!(s.active.count_kept(), 2);
    check(s, discard.then_some("甲"));
    let mut start = fixture::start("abc");
    start.earlier = if seed % 4 < 2 {
        before
    } else {
        s.active.editor.as_ref().unwrap().backup()
    };
    s.active.editor = Some(Editor::open(start, now).unwrap());
    s.drawer(true);
    check(s, (discard && seed % 4 >= 2).then_some("甲"));
    press(s, Button::Discard, 0);
    let i = s
        .kept
        .current
        .iter()
        .position(|h| h.button == Button::Discard)
        .unwrap();
    show(s);
    s.active
        .editor
        .as_mut()
        .unwrap()
        .discard_earlier(now, 0)
        .unwrap();
    let old = s.active.count_kept();
    s.kept_press(i);
    assert_eq!(s.active.count_kept(), old);
    assert!(s.kept.changed);
    s.drawer(false);
}

#[test]
fn ax_value_requires_the_whole_editable_document() {
    for case in ["drawer", "composition", "partial"] {
        fixture::window(|s| {
            let original = if case == "partial" {
                "line\n".repeat(1000)
            } else {
                "mine".into()
            };
            fixture::load(s, &original);
            if case == "drawer" {
                s.drawer(true);
                show(s);
            }
            if case == "composition" {
                s.input(0, s.target(), Call::Key);
                s.input(0, s.target(), Call::Mark("ni".into(), 2..2, None));
                assert!(s.active.composing());
            }
            let before = s.active.editor.as_ref().unwrap().selection();
            s.accessible_action(
                1,
                accesskit::ActionRequest {
                    action: accesskit::Action::SetValue,
                    target_tree: accesskit::TreeId::ROOT,
                    target_node: s.active.panel.area,
                    data: Some(accesskit::ActionData::Value("wrong".into())),
                },
            );
            let e = s.active.editor.as_ref().unwrap();
            assert_eq!(e.view().to_string(), original, "{case}");
            assert_eq!(e.selection(), before, "{case}");
            assert_eq!(s.active.composing(), case == "composition");
        })
    }
}

#[test]
fn return_twice_stops_on_the_text() {
    fixture::window(|s| {
        s.active.input.refused.push_back("keep".into());
        s.drawer(true);
        show(s);
        let i = s
            .kept
            .shown
            .iter()
            .position(|h| h.button == Button::Discard)
            .unwrap();
        s.kept.focus = Some(i);
        show(s);
        s.handle(0, Event::Key(KeyPress::Enter));
        show(s);
        let tree = s.accessibility();
        let focused = &tree
            .nodes
            .iter()
            .find(|(id, _)| *id == tree.focus)
            .unwrap()
            .1;
        assert_eq!(focused.role(), Role::Label);
        assert_eq!(focused.label(), Some("keep"));
        assert!(!focused.supports_action(accesskit::Action::Click));
        s.handle(0, Event::Key(KeyPress::Enter));
        assert!(s.kept.question.is_some());
        assert_eq!(s.active.count_kept(), 1);
        let names = |s: &mut Shell| {
            s.accessibility()
                .nodes
                .into_iter()
                .map(|(id, n)| (id, n.label().map(str::to_owned)))
                .collect::<Vec<_>>()
        };
        s.handle(0, Event::Insert("late".into()));
        assert_eq!(s.active.notice, Some(m::edit_failed(s.language())));
        assert_eq!(fixture::poll(s, 0), Some(Effect::Beep));
        assert_eq!(s.active.editor.as_ref().unwrap().view().to_string(), "abc");
        let before = names(s);
        s.handle(0, Event::Key(KeyPress::Tab(false)));
        show(s);
        assert_eq!(names(s), before);
    })
}
#[test]
fn ax_palette_owns_covered_rows() {
    fixture::window(|s| {
        s.handle(0, Event::Resize(760., 560., 1.));
        s.handle(0, Event::Invoke(MenuAction::Palette(true)));
        for id in [PanelId::Sidebar, PanelId::Picker] {
            fixture::present(s, id);
        }
        let tree = s.accessibility();
        let mut count = 0;
        for (id, n) in &tree.nodes {
            if n.role() != Role::TreeItem {
                continue;
            }
            count += 1;
            s.accessible_action(
                1,
                accesskit::ActionRequest {
                    action: accesskit::Action::Click,
                    target_tree: accesskit::TreeId::ROOT,
                    target_node: *id,
                    data: None,
                },
            );
            assert!(s.picker.is_some());
            assert!(!n.supports_action(accesskit::Action::Click));
        }
        assert!(count > 0);
        s.handle(2, Event::Insert("toggle-sidebar".into()));
        fixture::present(s, PanelId::Picker);
        let tree = s.accessibility();
        let (id, _) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some("Toggle Sidebar") && n.role() == Role::ListBoxOption)
            .unwrap();
        let visible = s.side.visible;
        s.accessible_action(
            2,
            accesskit::ActionRequest {
                action: accesskit::Action::Click,
                target_tree: accesskit::TreeId::ROOT,
                target_node: *id,
                data: None,
            },
        );
        assert_ne!(s.side.visible, visible);
    })
}

#[test]
fn ax_controls_follow_their_subject() {
    fixture::window(|s| {
        s.active
            .editor
            .as_mut()
            .unwrap()
            .take(0, HostEvent::Access(deve_editor::Access::ReadWrite));
        s.active.input.refused.extend(["one".into(), "two".into()]);
        s.drawer(true);
        press(s, Button::Discard, 1);
        show(s);
        let ids = |s: &mut Shell| {
            s.accessibility()
                .nodes
                .into_iter()
                .filter_map(|(id, n)| {
                    let name = n.label()?;
                    (n.role() == Role::Button && name.ends_with(" · two")).then_some(id)
                })
                .collect::<Vec<_>>()
        };
        let before = ids(s);
        assert_eq!(before.len(), 3);
        s.side.insert(&deve_model::wire::Node {
            id: Id([66; 32]),
            parent: Id::ROOT,
            kind: NodeKind::Doc,
            name: "a".into(),
        });
        show(s);
        assert_eq!(ids(s), before);
        s.active.discard();
        show(s);
        let after = ids(s);
        assert_eq!(after.len(), 3);
        assert_eq!(&after[..2], &before[..2]);
        assert_ne!(after[2], before[2]);
    })
}
#[test]
fn ax_identical_sibling_retains_its_own_copy_button() {
    fixture::window(|s| {
        fixture::load(s, "abc");
        s.active
            .input
            .refused
            .extend(["same".into(), "same".into()]);
        s.drawer(true);
        let copy = |s: &mut Shell| {
            s.accessibility()
                .nodes
                .into_iter()
                .filter_map(|(id, n)| n.label()?.starts_with("Copy ·").then_some(id))
                .collect::<Vec<_>>()
        };
        show(s);
        let ids = copy(s);
        assert_eq!(ids.len(), 2);
        press(s, Button::Put, 0);
        show(s);
        assert_eq!(copy(s), [ids[1]]);
    })
}
#[test]
fn ax_equal_texts_keep_distinct_ids_while_scrolling() {
    fixture::window(|s| {
        fixture::load(s, "abc");
        s.active
            .input
            .refused
            .extend((0..20).map(|_| "same".into()));
        s.drawer(true);
        let copy = |s: &mut Shell| {
            s.accessibility()
                .nodes
                .into_iter()
                .filter_map(|(id, n)| n.label()?.starts_with("Copy ·").then_some(id))
                .collect::<Vec<_>>()
        };
        show(s);
        let old = copy(s);
        assert!(old.len() > 1);
        for _ in 0..3 {
            s.handle(0, Event::Wheel(s.active.panel.width() - 10., 150., 1.));
            show(s);
        }
        let new = copy(s);
        assert_eq!(old[1], new[0]);
        assert!(!new.contains(&old[0]));
    })
}
#[test]
fn ax_ids_survive_moves_but_not_absence() {
    fixture::window(|s| {
        let p = &mut s.active.panel;
        let row = |i| {
            Widget::new(
                Action::Row(Id([i; 32])),
                Role::TreeItem,
                "same",
                [0., 0., 90., 25.],
            )
        };
        let publish = |p: &mut Panel, list| {
            p.widgets(list, true, String::new());
            p.tree(None)
                .nodes
                .into_iter()
                .filter_map(|(id, n)| (n.role() == Role::TreeItem).then_some(id))
                .collect::<Vec<_>>()
        };
        let old = publish(p, vec![row(1), row(2)]);
        let moved = publish(p, vec![row(2), row(1)]);
        assert_eq!(moved, [old[1], old[0]]);
        publish(p, vec![row(1)]);
        let new = publish(p, vec![row(1), row(2)]);
        assert_ne!(old[1], new[1]);
    })
}
#[test]
fn ax_identity_is_never_a_slot() {
    fixture::window(|s| {
        let p = &mut s.active.panel;
        for make in [Action::Row, Action::Tab, Action::Close] {
            let widget =
                |n| Widget::new(make(Id([n; 32])), Role::Button, "same", [0., 0., 100., 30.]);
            p.widgets(vec![widget(1)], true, String::new());
            let tree = p.tree(None);
            let old = tree
                .nodes
                .iter()
                .find(|(_, n)| n.label() == Some("same"))
                .unwrap()
                .0;
            p.widgets(vec![widget(2)], true, String::new());
            assert!(p.widget(old.0).is_none());
            p.widgets(vec![widget(1)], true, String::new());
            assert!(p.widget(old.0).is_none());
        }
        s.active
            .input
            .refused
            .push_back(format!("{}a", "x".repeat(200)));
        s.drawer(true);
        show(s);
        let copy = |s: &mut Shell| {
            s.accessibility()
                .nodes
                .into_iter()
                .find(|(_, n)| n.label().is_some_and(|l| l.starts_with("Copy ·")))
                .unwrap()
                .0
        };
        let old = copy(s);
        s.active.input.refused[0].push('b');
        show(s);
        assert_ne!(copy(s), old);
    });
}
#[test]
fn ax_value_belongs_to_one_opening() {
    fixture::window(|s| {
        fixture::load(s, "first");
        let area = |s: &mut Shell| {
            s.accessibility()
                .nodes
                .into_iter()
                .find(|(_, n)| n.role() == Role::MultilineTextInput)
                .unwrap()
                .0
        };
        let old = area(s);
        s.active = Opening::new(None, s.active.panel.resources.clone(), EN);
        s.doc = Id([3; 32]);
        fixture::load(s, "second");
        let current = area(s);
        let set = |target_node| accesskit::ActionRequest {
            action: accesskit::Action::SetValue,
            target_tree: accesskit::TreeId::ROOT,
            target_node,
            data: Some(accesskit::ActionData::Value("changed".into())),
        };
        s.accessible_action(1, set(old));
        assert_eq!(
            s.active.editor.as_ref().unwrap().view().to_string(),
            "second"
        );
        assert_ne!(current, old);
        s.accessible_action(2, set(current));
        assert_eq!(
            s.active.editor.as_ref().unwrap().view().to_string(),
            "changed"
        );
    })
}
#[test]
fn ax_copy_names_its_text() {
    fixture::window(|s| {
        s.active
            .input
            .refused
            .extend(["first".into(), "second".into()]);
        s.drawer(true);
        show(s);
        let tree = s.accessibility();
        let (id, node) = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.label().is_some_and(|s| s.starts_with("Copy · ")))
            .nth(1)
            .unwrap();
        assert!(node.label().unwrap().contains("second"));
        s.accessible_action(
            0,
            accesskit::ActionRequest {
                action: accesskit::Action::Click,
                target_tree: accesskit::TreeId::ROOT,
                target_node: *id,
                data: None,
            },
        );
        assert!(matches!(s.active.effect.take(),Some(Effect::Write(_,text))if text=="second"));
    });
}
#[test]
fn ax_value_respects_preview() {
    fixture::window(|s| {
        fixture::load(s, "original");
        let target_node = s.active.panel.area;
        let change = || accesskit::ActionRequest {
            action: accesskit::Action::SetValue,
            target_tree: accesskit::TreeId::ROOT,
            target_node,
            data: Some(accesskit::ActionData::Value("changed".into())),
        };
        s.handle(0, Event::Mode(Mode::Preview));
        let before = s.active.editor.as_ref().unwrap().selection();
        s.accessible_action(0, change());
        let editor = s.active.editor.as_ref().unwrap();
        assert_eq!(editor.view().to_string(), "original");
        assert_eq!(editor.selection(), before);
        s.handle(0, Event::Mode(Mode::Source));
        s.accessible_action(0, change());
        assert_eq!(
            s.active.editor.as_ref().unwrap().view().to_string(),
            "changed"
        );
    })
}
#[test]
fn ax_old_discard_cannot_confirm() {
    fixture::window(|s| {
        s.active.input.refused.push_back("keep me".into());
        s.drawer(true);
        show(s);
        let discard = |s: &mut Shell| {
            s.accessibility()
                .nodes
                .iter()
                .find(|(_, n)| {
                    n.label()
                        .is_some_and(|name| name.starts_with(m::discard(EN)))
                })
                .unwrap()
                .0
        };
        let click = |s: &mut Shell, target_node| {
            s.accessible_action(
                0,
                accesskit::ActionRequest {
                    action: accesskit::Action::Click,
                    target_tree: accesskit::TreeId::ROOT,
                    target_node,
                    data: None,
                },
            );
            show(s);
        };
        let original = discard(s);
        click(s, original);
        assert!(s.kept.question.is_some());
        click(s, original);
        assert_eq!(s.active.count_kept(), 1);
        let confirmation = discard(s);
        click(s, confirmation);
        assert_eq!(s.active.count_kept(), 0);
    })
}
#[test]
fn ax_page_to_the_last_line() {
    use accesskit::Action as A;
    for buttons in [false, true] {
        fixture::window(|s| {
            fixture::load(s, "abc");
            let body = (0..60)
                .map(|i| format!("line{i:02}"))
                .collect::<Vec<_>>()
                .join("\n");
            s.active.input.refused.push_back(body);
            s.drawer(true);
            let send = |s: &mut Shell, label: &str, action| {
                let tree = s.accessibility();
                let (id, _) = tree
                    .nodes
                    .iter()
                    .find(|(_, n)| {
                        n.label().is_some_and(|l| l.starts_with(label)) && n.supports_action(action)
                    })
                    .unwrap_or_else(|| panic!("missing {label} {action:?}"));
                s.accessible_action(
                    0,
                    accesskit::ActionRequest {
                        action,
                        target_tree: accesskit::TreeId::ROOT,
                        target_node: *id,
                        data: None,
                    },
                );
            };
            show(s);
            send(s, "Discard", A::Click);
            let mut read = std::collections::BTreeSet::new();
            for page in 0..12 {
                show(s);
                for (_, n) in s.accessibility().nodes {
                    if let Some(l) = n.label().filter(|l| l.starts_with("line")) {
                        read.insert(l.to_owned());
                    }
                }
                if !s.kept.more {
                    break;
                }
                let before = s.kept.first;
                if buttons {
                    send(s, "Next page", A::Click);
                } else {
                    send(
                        s,
                        if page == 0 { "line00" } else { "Kept texts" },
                        A::ScrollDown,
                    );
                }
                assert!(s.kept.first > before + 1);
                assert!(!s.kept.asking());
            }
            assert_eq!(read.len(), 60);
            let end = s.kept.first;
            if buttons {
                send(s, "Previous page", A::Click);
            } else {
                send(s, "line59", A::ScrollUp);
            }
            assert!(s.kept.first < end - 1);
            show(s);
            send(s, "Kept texts", A::ScrollDown);
            show(s);
            send(s, "Discard", A::Click);
            show(s);
            send(s, "Discard for good", A::Click);
            assert_eq!(s.active.count_kept(), 0);
            assert_eq!(s.active.editor.as_ref().unwrap().view().to_string(), "abc");
        })
    }
}
#[test]
fn ax_partial_question_cannot_discard() {
    fixture::window(|s| {
        fixture::load(s, "abc");
        s.active.input.refused.push_back("keep".into());
        s.drawer(true);
        press(s, Button::Discard, 0);
        let mut layer = s.panels()[PanelId::Recovery as usize];
        let r = layer.frame.unwrap();
        let mut pixels = vec![0; r.width as usize * r.height as usize * 4];
        s.draw(layer.id, &mut pixels, r.width as u32).unwrap();
        let (id, node) = s
            .accessibility()
            .nodes
            .into_iter()
            .find(|(_, n)| n.label().is_some_and(|l| l.starts_with("Discard for good")))
            .unwrap();
        layer.frame.as_mut().unwrap().height = node.bounds().unwrap().y1 as f32 - r.y - 1.;
        s.presented(layer);
        s.accessible_action(
            1,
            accesskit::ActionRequest {
                action: accesskit::Action::Click,
                target_tree: accesskit::TreeId::ROOT,
                target_node: id,
                data: None,
            },
        );
        assert_eq!(s.active.count_kept(), 1);
        show(s);
        s.accessible_action(
            2,
            accesskit::ActionRequest {
                action: accesskit::Action::Click,
                target_tree: accesskit::TreeId::ROOT,
                target_node: id,
                data: None,
            },
        );
        assert_eq!(s.active.count_kept(), 0);
    });
}
#[test]
fn recovery_leaves_status_bar_clickable() {
    fixture::window(|s| {
        s.active.input.refused.push_back("draft".into());
        s.drawer(true);
        show(s);
        let r = s.panels()[PanelId::Recovery as usize].frame.unwrap();
        let press = |y| Event::Press(r.x + 10., y, 1, false);
        assert!(!s.kept_event(&press(r.y + r.height)));
        assert!(s.kept_event(&press(r.y + r.height - 1.)));
    })
}

#[test]
fn question_requires_same_list_and_placement() {
    for change in 0..5 {
        fixture::window(|s| {
            s.active
                .input
                .refused
                .extend(["first".into(), "second".into(), "third".into()]);
            s.drawer(true);
            press(s, Button::Discard, 0);
            show(s);
            let copy = s
                .active
                .panel
                .widgets
                .iter()
                .filter(|w| w.name == m::copy(EN))
                .nth(1)
                .unwrap()
                .rect;
            match change {
                0 => {
                    let e = s.active.editor.as_mut().unwrap();
                    e.insert(0, "draft").unwrap();
                    e.give_up(0);
                }
                1 => s.active.input.refused.swap(1, 2),
                2 => s.active.input.refused.push_back("last".into()),
                3 => s.kept.first = 1,
                _ => s.handle(0, Event::Resize(900., 600., 1.)),
            }
            show(s);
            s.handle(0, Event::Press(copy.x + 10., copy.y + 10., 1, false));
            assert!(s.active.refused().any(|w| w == "first"), "{change}");
            assert!(!s.kept.shown.iter().any(|h| h.confirm), "{change}");
        })
    }
}
#[test]
fn confirmation_needs_a_new_frame() {
    for disk in [false, true] {
        fixture::window(|s| {
            s.active.retry = disk;
            s.active.input.refused.push_back("first".into());
            s.drawer(true);
            press(s, if disk { Button::Give } else { Button::Discard }, 0);
            let i = s.kept.current.iter().position(|h| h.confirm).unwrap();
            s.kept_press(i);
            assert!(!s.active.stopped);
            assert_eq!(s.active.count_kept(), 1);
            assert!(s.kept.question.is_none());
        })
    }
}
#[test]
fn recovery_second_discard() {
    fixture::window(|s| {
        fixture::load(s, "abc");
        s.active
            .input
            .refused
            .extend(["left".into(), "right".into()]);
        let saved = std::rc::Rc::new(std::cell::RefCell::new(None));
        let log = saved.clone();
        s.active.observe_handoff(move |r| {
            if let Request::Backup(b) = r {
                log.replace(Some(b.clone()));
            }
        });
        s.drawer(true);
        press(s, Button::Discard, 1);
        press(s, Button::Discard, 1);
        assert_eq!(s.active.refused().collect::<Vec<_>>(), ["left"]);
        let b = saved.take().expect("immediate replacement backup");
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].words[0].come, "left");
    })
}
#[test]
fn recovery_put_once() {
    fixture::window(|s| {
        fixture::load(s, "abc");
        s.active.input.refused.push_back("placed".into());
        s.drawer(true);
        press(s, Button::Put, 0);
        assert!(
            s.active
                .editor
                .as_ref()
                .unwrap()
                .view()
                .to_string()
                .contains("placed")
        );
        assert_eq!(s.active.count_kept(), 0);
    })
}
#[test]
fn recovery_question_follows_tail() {
    fixture::window(|s| {
        s.active
            .input
            .refused
            .push_back("1\n2\n3\n4\n5\n6\ntail".into());
        s.drawer(true);
        press(s, Button::Discard, 0);
        let names = s
            .active
            .panel
            .widgets
            .iter()
            .map(|w| w.name.as_str())
            .collect::<Vec<_>>();
        let tail = names.iter().position(|&n| n == "tail").expect("last line");
        assert!(names[tail + 1..].contains(&m::forever(EN)));
    })
}
#[test]
fn drawer_copy_feedback() {
    fixture::window(|s| {
        s.active
            .input
            .refused
            .extend(["first".into(), "second".into()]);
        s.drawer(true);
        press(s, Button::Copy, 1);
        let Some(Effect::Write(ticket, text)) = s.active.effect.take() else {
            panic!()
        };
        assert_eq!(text, "second");
        s.handle(0, Event::Taken(ticket, false));
        let names = s
            .active
            .panel
            .widgets
            .iter()
            .map(|w| w.name.as_str())
            .collect::<Vec<_>>();
        let second = names.iter().position(|&n| n == "second").unwrap();
        assert!(names[second + 1..].contains(&"Copy failed. Try again."));
        assert_eq!(s.active.count_kept(), 2);
        press(s, Button::Copy, 1);
        let Some(Effect::Write(ticket, _)) = s.active.effect.take() else {
            panic!()
        };
        s.handle(1, Event::Taken(ticket, true));
        assert!(
            !s.active
                .panel
                .widgets
                .iter()
                .any(|w| w.name == "Copy failed. Try again.")
        );
    })
}
#[test]
fn drawer_copy_and_give_apart() {
    fixture::window(|s| {
        s.active.retry = true;
        s.offer_kept();
        show(s);
        let rect = |name: &str| {
            s.active
                .panel
                .widgets
                .iter()
                .find(|w| w.name == name)
                .unwrap()
                .rect
        };
        let (copy, give) = (rect(m::copy_all(EN)), rect(m::give(EN)));
        assert!(give.x >= copy.x + copy.width);
        press(s, Button::CopyAll, 0);
        let Some(Effect::Write(ticket, _)) = s.active.effect.take() else {
            panic!()
        };
        s.handle(0, Event::Taken(ticket, false));
        assert!(
            s.active
                .panel
                .widgets
                .iter()
                .any(|w| w.name == "Copy failed. Try again.")
        );
        assert!(
            !s.active
                .panel
                .widgets
                .iter()
                .any(|w| w.name == m::give(EN) && w.focus)
        );
    })
}
#[test]
fn drawer_keys_follow_focus() {
    fixture::window(|s| {
        s.active.input.refused.push_back("example".into());
        s.drawer(true);
        s.focus_control(Some(Action::Sidebar));
        show(s);
        let visible = s.side.visible;
        s.handle(0, s.binding("↵", false).unwrap());
        assert_ne!(s.side.visible, visible);
        assert!(s.kept.open);
        s.handle(0, Event::Key(KeyPress::Tab(false)));
        show(s);
        assert!(s.navigating());
        assert!(matches!(s.binding("↵", true), Some(Event::Wake)));
        s.handle(0, s.binding("↵", false).unwrap());
        assert!(s.kept.expanded.is_some());
        s.handle(0, Event::Key(KeyPress::Escape));
        assert!(!s.kept.open);
    })
}
#[test]
fn drawer_from_tree() {
    fixture::window(|s| {
        let id = Id([3; 32]);
        s.side.chosen = Some(id);
        s.focus_control(Some(Action::Row(id)));
        s.active.input.refused.push_back("note".into());
        s.drawer(true);
        show(s);
        s.handle(0, Event::Key(KeyPress::Tab(false)));
        show(s);
        let enter = s.binding("↵", false).unwrap();
        assert!(matches!(enter, Event::Key(KeyPress::Enter)));
        s.handle(0, enter);
        assert!(s.kept.expanded.is_some());
        assert!(s.kept.open);
    })
}
#[test]
fn drawer_survives_discard_and_return() {
    fixture::window(|s| {
        fixture::load(s, "abc");
        s.handle(0, Event::Command(Command::SelectAll));
        s.active.input.refused.push_back("note".into());
        s.drawer(true);
        press(s, Button::Discard, 0);
        show(s);
        s.kept.select(s.kept.current.iter().position(|h| h.confirm));
        s.handle(1, Event::Key(KeyPress::Enter));
        assert_eq!(s.active.count_kept(), 0);
        show(s);
        if let Some(key) = s.binding("↵", false) {
            s.handle(2, key);
        } else {
            s.input(2, s.target(), Call::Command("insertNewline:".into()));
        }
        assert_eq!(s.active.editor.as_ref().unwrap().view().to_string(), "abc");
        assert!(s.kept.open && s.navigating());
        s.handle(3, Event::Key(KeyPress::Escape));
        assert!(!s.kept.open && !s.navigating());
    })
}
#[test]
fn drawer_returns_to_block_then_last_then_head() {
    fixture::window(|s| {
        s.active
            .input
            .refused
            .extend(["a".into(), "b".into(), "c".into()]);
        s.drawer(true);
        show(s);
        s.kept.select(
            s.kept
                .current
                .iter()
                .enumerate()
                .filter(|(_, h)| h.button == Button::Copy)
                .nth(1)
                .map(|(i, _)| i),
        );
        for (remove, expected) in [(1, "c"), (1, "a"), (0, m::kept(EN))] {
            s.active.input.refused.remove(remove);
            show(s);
            let tree = s.accessibility();
            let (_, n) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
            assert_eq!(n.label(), Some(expected));
            assert!(!n.supports_action(accesskit::Action::Click));
            s.handle(0, Event::Key(KeyPress::Enter));
            assert!(s.kept.open && s.kept.expanded.is_none());
        }
    })
}
#[test]
fn drawer_survives_external_changes() {
    fixture::window(|s| {
        fixture::load(s, "abc");
        s.drawer(true);
        s.active
            .input
            .refused
            .extend(["a".into(), "b".into(), "c".into()]);
        show(s);
        s.kept.focus = s
            .kept
            .current
            .iter()
            .rposition(|h| h.button == Button::Copy);
        let mut seed = 39u32;
        for now in 1..=512 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let rows = &mut s.active.input.refused;
            match seed >> 29 {
                0 if !rows.is_empty() => {
                    rows.pop_back();
                }
                1 => rows.clear(),
                2 => rows.push_front(format!("first {now}")),
                _ => rows.push_back(format!("last {now}")),
            }
            s.sync_ui();
            match (seed >> 16) % 5 {
                0 => s.handle(now, Event::Key(KeyPress::Enter)),
                1 => s.handle(now, Event::Command(Command::Enter)),
                2 => s.handle(now, Event::Insert("x".into())),
                3 => {
                    s.input(now, s.target(), Call::Command("insertNewline:".into()));
                }
                _ => s.handle(now, Event::Key(KeyPress::Down)),
            }
            assert_eq!(s.active.editor.as_ref().unwrap().view().to_string(), "abc");
            assert!(s.kept.open && s.navigating(), "step {now}");
        }
    })
}
#[test]
fn drawer_after_put_repeat() {
    fixture::window(|s| {
        fixture::load(s, "abc");
        s.active.input.refused.push_back("note".into());
        s.drawer(true);
        show(s);
        let i = s
            .kept
            .shown
            .iter()
            .position(|h| h.button == Button::Put)
            .unwrap();
        s.kept.focus = Some(i);
        s.handle(0, s.binding("↵", false).unwrap());
        assert_eq!(s.active.count_kept(), 0);
        assert!(matches!(s.binding("↵", true), Some(Event::Wake)));
    })
}
#[test]
fn drawer_focused_field() {
    fixture::window(|s| {
        s.active.input.refused.push_back("Discard".into());
        s.drawer(true);
        show(s);
        let w = s.active.panel.widgets.iter().find(|w| w.field_bg).unwrap();
        let r = w.rect;
        s.handle(0, Event::Press(r.x + 1., r.y + 1., 1, false));
        let w = s.active.panel.widgets.iter().find(|w| w.field_bg).unwrap();
        assert!(w.focus);
        assert_eq!(w.role, Role::Label);
        let frame = s.panels()[PanelId::Recovery as usize].frame.unwrap();
        let mut pixels = vec![0; 4 * frame.width as usize * frame.height as usize];
        s.draw(PanelId::Recovery, &mut pixels, frame.width as u32)
            .unwrap();
        let offset =
            ((r.y - frame.y + 2.) as usize * frame.width as usize + (r.x - frame.x) as usize) * 4;
        assert_eq!(pixels[offset..offset + 4], s.active.panel.theme.body.accent);
        assert_eq!(pixels[offset + 8..offset + 12], s.active.panel.theme.bar);
    })
}
#[test]
fn drawer_click_series() {
    fixture::window(|s| {
        fixture::load(s, "abc");
        s.active
            .input
            .refused
            .extend(["first".into(), "second".into()]);
        s.drawer(true);
        show(s);
        let r = s
            .active
            .panel
            .widgets
            .iter()
            .find(|w| w.name == m::put(EN))
            .unwrap()
            .rect;
        let click = |n| Event::Press(r.x + 3., r.y + 3., n, false);
        s.handle(0, click(1));
        // The fixture has no running driver. Model a successful handoff.
        s.active.failed = false;
        s.sync_ui();
        s.handle(0, click(1));
        assert_eq!(s.active.count_kept(), 1);
        show(s);
        s.handle(1, click(2));
        assert_eq!(s.active.count_kept(), 1);
        show(s);
        s.handle(2, click(1));
        assert_eq!(s.active.count_kept(), 0);
    });
}
#[test]
fn drawer_start_series() {
    let mut s = Fonts::new(vec![]).unwrap().start_page(EN, str::cmp);
    s.welcome(vec![], false);
    let r = s
        .active
        .panel
        .widgets
        .iter()
        .find(|w| w.action == Action::Page(0))
        .unwrap()
        .rect;
    for n in 1..=3 {
        s.handle(0, Event::Press(r.x + 1., r.y + 1., n, false));
        assert_eq!(
            s.desktop_action(),
            (n == 1).then_some(DesktopAction::Folder)
        );
    }
}
#[test]
fn double_press_keeps_text() {
    fixture::window(|s| {
        s.active.input.refused.push_back("keep me".into());
        s.drawer(true);
        show(s);
        let rect = s
            .active
            .panel
            .widgets
            .iter()
            .find(|w| w.name == m::discard(EN))
            .unwrap()
            .rect;
        for _ in 0..2 {
            s.handle(0, Event::Press(rect.x + 8., rect.y + 6., 1, false));
            show(s);
            for w in &s.active.panel.widgets {
                if let Action::Line(_) = w.action {
                    assert_eq!(
                        s.active
                            .panel
                            .widgets
                            .iter()
                            .filter(|v| matches!(v.action, Action::Line(_))
                                && v.hit(w.rect.x + 1., w.rect.y + 1.))
                            .count(),
                        1
                    );
                }
            }
        }
        assert_eq!(s.active.count_kept(), 1);
    })
}
#[test]
fn each_half() {
    for half in 0..2 {
        for action in [Button::Copy, Button::Put, Button::Discard] {
            fixture::window(|s| {
                let e = s.active.editor.as_mut().unwrap();
                e.insert(0, "猫").unwrap();
                e.end_step(0);
                let _ = e.requests();
                e.insert(0, "狗").unwrap();
                e.give_up(0);
                s.drawer(true);
                assert_eq!(s.active.count_kept(), 2);
                press(s, action.clone(), half);
                if action == Button::Copy {
                    assert!(
                        matches!(s.active.effect.take(),Some(Effect::Write(_,text))if text==["猫","狗"][half])
                    );
                    assert_eq!(s.active.count_kept(), 2);
                    return;
                }
                if action == Button::Discard || half == 0 {
                    assert_eq!(s.active.count_kept(), 2);
                    press(s, action.clone(), half);
                }
                let rows = s.active.kept_rows();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].words[0].come, ["狗", "猫"][half]);
                assert_eq!(
                    s.active
                        .editor
                        .as_ref()
                        .unwrap()
                        .view()
                        .to_string()
                        .contains(["猫", "狗"][half]),
                    action == Button::Put
                )
            })
        }
    }
}
#[test]
fn incomplete_and_idle() {
    fixture::window(|s| {
        let data = Inventory {
            read_at: 0,
            list: deve_client::Overview {
                more: true,
                changing: true,
                ..Default::default()
            },
            read: None,
        };
        s.inventory(None, std::sync::Arc::new(data));
        for text in [m::more(EN), m::changing(EN)] {
            assert!(s.active.panel.widgets.iter().any(|w| w.name == text))
        }
        let _ = s.scan();
        for now in [1, 1000, 90000] {
            s.handle(now, Event::Wake);
            assert_eq!(s.scan(), None)
        }
    })
}
#[test]
fn give_up_needs_the_current_presented_loss() {
    fixture::window(|s| {
        s.active.retry = true;
        s.inventory(
            None,
            std::sync::Arc::new(Inventory {
                read_at: 0,
                list: deve_client::Overview {
                    more: true,
                    ..Default::default()
                },
                read: None,
            }),
        );
        s.offer_kept();
        press(s, Button::CopyAll, 0);
        assert!(matches!(s.active.effect.take(),Some(Effect::Write(_,t)) if t=="abc"));
        press(s, Button::Give, 0);
        assert!(!s.active.stopped);
        show(s);
        let i = s
            .kept
            .shown
            .iter()
            .position(|h| h.button == Button::Give)
            .unwrap();
        s.active.input.refused.push_back("late".into());
        s.kept_press(i);
        assert!(!s.active.stopped);
        press(s, Button::Give, 0);
        assert!(!s.active.stopped);
        press(s, Button::Give, 0);
        assert!(s.active.stopped)
    });
}
#[cfg(test)]
pub(super) fn crash_walk(windows: &mut [&mut Shell; 2], seed: u32) {
    // Each typed scalar has a unique owner. Branch at every action boundary
    // into a simulated kill with either the old or the newly published file.
    let mut random = seed.wrapping_add(11777);
    let mut pick = |n: u32| {
        random = random.wrapping_mul(1664525).wrapping_add(1013904223);
        (random >> 8) % n
    };
    let mut written = [Vec::new(), Vec::new()];
    let mut discarded = Vec::new();
    for w in windows.iter_mut() {
        w.active.input.refused.clear();
        w.active.editor = Some(Editor::open(fixture::start("base"), w.active.now).unwrap());
        w.drawer(false);
    }
    for step in 0..20 {
        let i = pick(2) as usize;
        let w = &mut windows[i];
        let now = w.active.now;
        let durable = |w: &Shell| {
            let mut b = w.active.editor.as_ref().unwrap().backup();
            w.active.input.include(&mut b);
            b
        };
        let old = durable(w);
        let rows = w.active.kept_rows();
        let mut entered = false;
        let mut just_discarded = None;
        if rows.is_empty() || pick(4) == 0 {
            let c = char::from_u32(0x5000 + seed * 20 + step).unwrap();
            // A confirmation now transfers focus to a non-editable line.
            // Leave the drawer before recording the next editor input.
            if w.kept.focus.is_some() {
                assert!(w.navigating());
                w.handle(now, Event::Key(KeyPress::Escape));
                assert!(!w.navigating());
            }
            written[i].push(c);
            w.handle(now, Event::Insert(c.to_string()));
            w.active.editor.as_mut().unwrap().end_step(now);
            entered = true;
        } else {
            let row = &rows[pick(rows.len() as u32) as usize];
            let action = [Button::Copy, Button::Expand, Button::Discard, Button::Put]
                [pick(4) as usize]
                .clone();
            w.drawer(true);
            let click = |w: &mut Shell| {
                // The physical list is paged. Move only to an acknowledged action.
                for _ in 0..128 {
                    show(w);
                    if let Some(i) = w
                        .kept
                        .shown
                        .iter()
                        .position(|h| h.button == action && h.row.as_deref() == Some(row))
                    {
                        w.kept_press(i);
                        w.sync_ui();
                        return;
                    }
                    w.kept.first += 5;
                }
                panic!("missing row {seed} {step}")
            };
            click(w);
            if action == Button::Copy {
                assert!(matches!(w.active.effect.take(), Some(Effect::Write(..))))
            }
            if action == Button::Discard || action == Button::Put && row.marked {
                assert_eq!(old, durable(w));
                if pick(3) != 0 {
                    click(w);
                    if action == Button::Discard {
                        just_discarded = Some(row.words[0].come.clone());
                    }
                }
            }
        }
        // A submission cannot pass its backup fence. An old publication
        // after discard may still contain the text and must offer it again.
        let kill = pick(4);
        if kill < 3 {
            let mut start = fixture::start("base");
            start.earlier = if kill == 0 && !entered {
                old
            } else {
                durable(w)
            };
            if kill == 1 {
                let workspace = w.workspace();
                w.restore_workspace(&workspace)
            } else {
                w.active.restore = None
            }
            w.active.editor = Some(Editor::open(start, now).unwrap());
            w.active.input.refused.clear();
            w.drawer(false);
        }
        if let Some(t) = just_discarded {
            discarded.extend(t.chars())
        }
        for (i, w) in windows.iter().enumerate() {
            let text = w.active.editor.as_ref().unwrap().view().to_string();
            let rows = w.active.kept_rows();
            for &c in &written[i] {
                let row = rows
                    .iter()
                    .find(|r| r.words.iter().any(|x| x.come.contains(c)));
                assert!(
                    text.contains(c) || row.is_some() || discarded.contains(&c),
                    "{seed} {step} {c}"
                );
                if let Some(r) = row
                    && text.contains(c)
                {
                    assert!(r.marked)
                }
            }
        }
    }
}
