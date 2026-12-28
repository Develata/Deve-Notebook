//! Only controls in an acknowledged picture can authorize a mutation.
use super::*;
use deve_editor::{DraftId, Half, Swap, Words};
use msg::desktop as m;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Draft(DraftId, Half),
    Earlier(usize),
    Input(usize),
    Offline(usize),
    Disk,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    target: TargetId,
    source: Source,
    words: Words,
    marked: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    Expand,
    Copy,
    Put,
    Discard,
    Close,
    Retry,
    CopyAll,
    Give,
    Read(usize),
    Open(Id),
    Dismiss(usize),
    Reveal(usize),
    Refresh,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hit {
    row: Option<std::rc::Rc<Row>>,
    button: Button,
    confirm: bool,
}
#[derive(Default)]
pub(super) struct Drawer {
    pub open: bool,
    offered: Option<TargetId>,
    first: usize,
    focus: usize,
    question: Option<Hit>,
    expanded: Option<std::rc::Rc<Row>>,
    current: Vec<Hit>,
    shown: Vec<Hit>,
    changed: bool,
}
impl Drawer {
    pub fn present(&mut self) {
        self.shown.clone_from(&self.current)
    }
    fn lines(
        &mut self,
        rows: Vec<Row>,
        lang: Lang,
        put: bool,
        discard: bool,
    ) -> Vec<(String, Option<Hit>)> {
        let mut lines = vec![];
        if rows.is_empty() {
            lines.push((m::empty(lang).into(), None))
        }
        for row in rows {
            let r = std::rc::Rc::new(row);
            let hit = |button, confirm| Hit {
                row: Some(r.clone()),
                button,
                confirm,
            };
            let asked = |button| self.question.as_ref() == Some(&hit(button, false));
            if r.marked {
                lines.push((m::mark(lang).into(), None))
            }
            let full = self.expanded.as_ref() == Some(&r);
            let mut limit = if full { usize::MAX } else { 3 };
            for swap in &r.words {
                for (gone, text) in [(true, &swap.gone), (false, &swap.come)] {
                    if text.is_empty() {
                        continue;
                    }
                    for line in text.split('\n') {
                        let mut chars = line.chars().peekable();
                        loop {
                            if limit == 0 {
                                break;
                            }
                            let mut text = String::new();
                            for c in chars.by_ref().take(16) {
                                text.push_str(&printable(&c.to_string()));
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
                        if limit == 0 {
                            break;
                        }
                    }
                }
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
            (Source::Offline(_) | Source::Disk, _) => return Err(deve_editor::InputError::NoDraft),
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
        self.save_list();
        let scroll = commands::bring(self.editor.as_mut().unwrap()).unwrap_or(Scroll::Keep);
        self.refresh(scroll, false);
        Ok(())
    }
}
impl Shell {
    pub(super) fn drawer(&mut self, open: bool) {
        self.kept = Drawer {
            open,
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
        .then(|| (m::count(l, n as u64), Action::Kept, m::kept(l)))
    }
    pub(super) fn kept_widgets(&mut self, list: &mut Vec<Widget>) {
        if !self.kept.open {
            if !self.page.start {
                self.active.panel.layers[10].place(None)
            }
            return;
        }
        let l = self.language();
        let rows = self.active.kept_rows();
        let mut lines = self.kept.lines(
            rows,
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
            if asked {
                for word in &row.words {
                    for t in [&word.gone, &word.come] {
                        for line in t.split('\n').filter(|s| !s.is_empty()) {
                            let mut chars = line.chars().peekable();
                            while chars.peek().is_some() {
                                disk.push((
                                    printable(&chars.by_ref().take(16).collect::<String>()),
                                    None,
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
        let d = &mut self.kept;
        let p = &mut self.active.panel;
        let x = p.width() - 320.;
        let height = p.height() - 68.;
        if !self.page.start {
            p.layers[10].place(Some(deve_render::Rect {
                x,
                y: 38.,
                width: 320.,
                height,
            }))
        }
        let count = ((height - 38.) / 25.) as usize;
        d.first = d.first.min(lines.len().saturating_sub(count));
        let mut hits = vec![];
        let mut line = |name: String, y: f32, hit: Option<Hit>| {
            let action = if let Some(hit) = hit {
                hits.push(hit);
                Action::Line(hits.len() - 1)
            } else {
                Action::Label
            };
            let mut w = Widget::new(
                action,
                if action == Action::Label {
                    Role::Label
                } else {
                    Role::Button
                },
                name,
                [x + 9., y, 302., 25.],
            );
            w.focus = action == Action::Line(d.focus);
            w.bold = y < 76.;
            w.overlay = Some(PanelId::Recovery);
            list.push(w)
        };
        line(
            format!("×   {}", if d.changed { m::changed(l) } else { m::kept(l) }),
            44.,
            Some(Hit {
                button: Button::Close,
                row: None,
                confirm: false,
            }),
        );
        for (i, (name, hit)) in lines.into_iter().skip(d.first).take(count).enumerate() {
            line(name, 76. + 25. * i as f32, hit)
        }
        if d.current != hits {
            p.damage(PanelId::Recovery);
            d.current = hits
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
        let hex = |id: [u8; 32]| id.iter().map(|b| format!("{b:02x}")).collect::<String>();
        for repo in repos
            .into_iter()
            .filter(|repo| self.offline.repo.is_none_or(|r| *repo == r))
        {
            if self.page.start {
                extra.push((hex(repo.0), None))
            }
            for (i, d) in list
                .documents
                .iter()
                .enumerate()
                .filter(|(_, d)| d.repo == repo && !d.open)
            {
                let id = d.address.doc;
                let live =
                    !self.page.start && self.side.live(id) && d.address.branch == self.branch;
                let name = if live { self.side.title(id) } else { hex(id.0) };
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
                extra.push((format!("{} · {size} B · {time}", m::count(l, count)), None));
                if live && self.page.paused.is_none() && self.doc != id {
                    extra.push((m::open(l).into(), button(Button::Open(id))))
                }
                if !live && !self.page.start {
                    extra.push((m::gone(l).into(), None))
                }
                extra.push((m::read(l).into(), button(Button::Read(i))));
                if let Some((r, a, texts)) = &data.read
                    && *r == repo
                    && *a == d.address
                {
                    let rows = texts
                        .iter()
                        .enumerate()
                        .map(|(j, t)| Row {
                            target: self.active.input.id,
                            words: t.words.clone(),
                            source: Source::Offline(j),
                            marked: true,
                        })
                        .collect();
                    extra.extend(self.kept.lines(rows, l, false, false))
                }
            }
            for (i, r) in list
                .rejected
                .iter()
                .enumerate()
                .filter(|(_, r)| r.repo == repo)
            {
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
                extra.push((
                    m::record(l, &format!("{:?}", r.method), &name, reason),
                    None,
                ));
                extra.push((m::dismiss(l).into(), button(Button::Dismiss(i))))
            }
            for c in list.commands.iter().filter(|c| c.repo == repo) {
                extra.push((
                    format!(
                        "{} · {}",
                        m::waiting(l),
                        printable(&format!("{:?}", c.command))
                    ),
                    None,
                ))
            }
        }
        for (i, (p, _)) in list.unreadable.iter().enumerate() {
            extra.push((
                printable(&p.file_name().unwrap_or_default().to_string_lossy()),
                None,
            ));
            extra.push((m::reveal(l).into(), button(Button::Reveal(i))))
        }
        if !extra.is_empty() && self.active.count_kept() == 0 {
            lines.clear()
        }
        lines.extend(extra)
    }
    fn kept_press(&mut self, i: usize) {
        let d = &mut self.kept;
        let question = d.question.take();
        d.changed = false;
        let Some(hit) = d.shown.get(i).cloned() else {
            d.changed = true;
            return;
        };
        if self.active.panel.layers[10].dirty || d.current.get(i) != Some(&hit) {
            d.changed = true;
            return;
        }
        if let Some(data) = &self.offline.inventory {
            let list = &data.list;
            match hit.button {
                Button::Read(i) => {
                    if let Some(doc) = list.documents.get(i) {
                        self.offline.requested = Some(Scan::Read(doc.repo, doc.address))
                    }
                    return;
                }
                Button::Open(id) => {
                    self.show_document(id);
                    return;
                }
                Button::Reveal(i) => {
                    if let Some((p, _)) = list.unreadable.get(i) {
                        self.page.request = Some(DesktopAction::Reveal(p.clone()))
                    }
                    return;
                }
                Button::Dismiss(i) => {
                    if let Some(r) = list.rejected.get(i) {
                        self.offline.requested = Some(Scan::Dismiss(r.record.path().into()))
                    }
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
                Button::CopyAll => {
                    self.active.effect = Some(Effect::Write(
                        Ticket(Default::default()),
                        row.words[0].come.clone(),
                    ))
                }
                Button::Give if !hit.confirm => d.question = Some(hit),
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
        if !matches!(row.source, Source::Offline(_)) && !self.active.kept_rows().contains(row) {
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
                if self.active.effect.is_none() {
                    self.active.effect = Some(Effect::Write(Ticket(std::sync::Arc::new(())), raw))
                }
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
    pub(super) fn kept_event(&mut self, e: &Event) -> bool {
        if !self.kept.open {
            return false;
        }
        let d = &mut self.kept;
        let p = &self.active.panel;
        match *e {
            Event::Key(KeyPress::Escape) => self.drawer(false),
            Event::Key(KeyPress::Tab(back)) => {
                let n = d.current.len().max(1);
                d.focus = (d.focus + if back { n - 1 } else { 1 }) % n;
            }
            Event::Key(KeyPress::Enter) => {
                let i = d.focus;
                self.kept_press(i)
            }
            Event::Press(x, y, ..) if x >= p.width() - 320. && y >= 38. && y < p.height() - 30. => {
                if let Some(Action::Line(i)) = p
                    .widgets
                    .iter()
                    .rev()
                    .find(|w| w.hit(x, y))
                    .map(|w| w.action)
                {
                    self.kept_press(i)
                }
            }
            Event::Wheel(x, _, dy) if x >= p.width() - 320. => {
                d.first = d.first.saturating_add_signed(if dy > 0. { 1 } else { -1 })
            }
            Event::Key(KeyPress::Up) => d.first = d.first.saturating_sub(1),
            Event::Key(KeyPress::Down) => d.first += 1,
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
    let layer = s.panels()[10];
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
    let discard = seed % 2 == 0;
    let action = if discard {
        Button::Discard
    } else {
        Button::Put
    };
    let n = usize::from(discard);
    press(s, action, n);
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
                press(s, action, half);
                if action == Button::Copy {
                    assert!(
                        matches!(s.active.effect.take(),Some(Effect::Write(_,text))if text==["猫","狗"][half])
                    );
                    assert_eq!(s.active.count_kept(), 2);
                    return;
                }
                if action == Button::Discard || half == 0 {
                    assert_eq!(s.active.count_kept(), 2);
                    press(s, action, half);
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
