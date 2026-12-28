use super::*;
use KeyPress as K;
use deve_render::{Heading, Rect};
use msg::outline as m;

#[derive(Default)]
pub(super) struct Outline {
    pub pinned: bool,
    open: bool,
    pub focus: bool,
    pub due: Option<u64>,
    index: usize,
    choice: Option<(deve_render::TextRevision, std::ops::Range<usize>)>,
    unseen: bool,
    first: usize,
    target: Option<TargetId>,
}
/// Preserve the document order. If the highest level alone overflows,
/// sample it evenly. The full list always retains every entry.
pub fn marks(h: &[Heading], cap: usize) -> Vec<usize> {
    if cap == 0 {
        return vec![];
    }
    let mut counts = [0usize; 7];
    for entry in h {
        counts[entry.level as usize] += 1;
    }
    let mut n = 0;
    let mut level = 0;
    for (i, k) in counts.into_iter().enumerate() {
        if n > 0 && n + k > cap {
            break;
        }
        n += k;
        level = i;
    }
    let mut seen = 0;
    h.iter()
        .enumerate()
        .filter_map(|(i, h)| {
            if h.level as usize > level {
                return None;
            }
            let show = n <= cap || seen * cap % n < cap;
            seen += 1;
            show.then_some(i)
        })
        .collect()
}
#[cfg(test)]
mod checks;
impl Shell {
    pub(super) fn show_outline(&mut self, focus: bool) {
        if self.available(MenuAction::Outline).is_err() {
            return;
        }
        if self.active.panel.width() < 900. {
            self.side.visible = false;
            self.active.panel.sidebar = false;
        }
        let o = &mut self.outline;
        o.open = true;
        o.focus = focus;
        o.due = None;
        o.choice = None;
        o.unseen = false;
        o.index = self.active.panel.current.unwrap_or(0);
        o.first = o.index.saturating_sub(3);
        if focus {
            self.active.end_input();
            self.active.release();
            self.active.panel.outside = true;
            self.focus = None;
            self.active.refresh(Scroll::Keep, false)
        }
    }
    fn hide_outline(&mut self) {
        self.outline.open = false;
        self.outline.due = None;
        if std::mem::take(&mut self.outline.focus) {
            self.focus_control(None)
        }
    }
    pub(super) fn pin_outline(&mut self) {
        self.outline.pinned = !self.outline.pinned;
        self.active.panel.pinned = self.outline.pinned;
        self.hide_outline();
        self.active.refresh(Scroll::Keep, false);
    }
    pub(super) fn go_heading(&mut self, i: usize) {
        if !self.finish_name(false) {
            return;
        }
        if let Some(h) = self.active.panel.headings.get(i) {
            let start = h.range.start;
            self.hide_outline();
            self.focus_control(None);
            self.jump(start);
        }
    }
    pub(super) fn outline_tick(&mut self, now: u64) {
        if self.outline.due.is_some_and(|t| t <= now) {
            self.outline.due = None;
            if self.outline.open {
                self.hide_outline()
            } else {
                self.show_outline(false)
            }
        }
    }
    pub(super) fn outline_event(&mut self, event: &Event) -> bool {
        let panel = &self.active.panel;
        let column = panel.column();
        let inside = |x, y| {
            panel.layers[9]
                .frame
                .is_some_and(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)
        };
        let o = &mut self.outline;
        match *event {
            Event::Hover(x, y, _) => {
                let over = inside(x, y);
                if !column && !o.focus && over != o.open && self.actions.edit.is_none() {
                    let now = self.active.now;
                    let o = &mut self.outline;
                    o.due
                        .get_or_insert(now.saturating_add(if over { 300 } else { 500 }));
                } else {
                    o.due = None
                }
                if over {
                    self.link_event(&Event::Hover(0., 0., false));
                    return true;
                }
            }
            Event::Press(x, y, ..) | Event::CommandPress(x, y) | Event::LinkDown(x, y, _) => {
                if inside(x, y) {
                    self.actions.auto_open = None;
                    self.actions.interacted = true;
                    if !o.open && !column {
                        self.show_outline(true)
                    } else if let Some(w) = panel
                        .widgets
                        .iter()
                        .find(|w| w.layer() == PanelId::Outline && w.hit(x, y))
                    {
                        match w.action {
                            Action::Pin => self.invoke(MenuAction::Pin),
                            Action::Heading(i) => self.go_heading(i),
                            _ => {}
                        }
                    }
                    return true;
                }
                self.hide_outline()
            }
            Event::Wheel(x, y, d) if inside(x, y) && (column || o.open) => {
                o.first = o.first.saturating_add_signed((d / 10.).round() as isize);
                return true;
            }
            Event::Key(K::Escape) if o.open || o.due.is_some() => {
                self.hide_outline();
                return true;
            }
            Event::Command(_) | Event::Invoke(MenuAction::Edit(_)) if o.focus => return true,
            Event::Key(K::Enter) if o.focus => {
                if !o.unseen {
                    self.go_heading(self.outline.index);
                }
                return true;
            }
            Event::Key(k @ (K::Up | K::Down)) if o.focus => {
                let count = ((panel.layers[0].frame.unwrap().height - 36.) / 28.) as usize;
                o.index = o
                    .index
                    .saturating_add_signed(if k == K::Up { -1 } else { 1 })
                    .min(panel.headings.len().saturating_sub(1));
                o.first = o.first.clamp((o.index + 1).saturating_sub(count), o.index);
                return true;
            }
            Event::Key(_)
            | Event::Close
            | Event::Invoke(_)
            | Event::Mode(_)
            | Event::Front(false) => self.hide_outline(),
            _ => {}
        }
        false
    }
    pub(super) fn outline_presented(&mut self) {
        if self
            .active
            .panel
            .widgets
            .iter()
            .any(|w| w.focus && w.action == Action::Heading(self.outline.index))
        {
            self.outline.unseen = false;
        }
    }
    pub(super) fn outline_widgets(&mut self, list: &mut Vec<Widget>) {
        let l = self.language();
        let target = self.active.target();
        if self.outline.target != Some(target) || self.active.panel.headings.is_empty() {
            if self.outline.focus {
                self.active.panel.outside = self.focus.is_some();
            }
            self.outline = Outline {
                target: Some(target),
                pinned: self.outline.pinned,
                ..Default::default()
            };
        }
        let o = &mut self.outline;
        let p = &mut self.active.panel;
        if p.headings.is_empty() {
            p.layers[9].place(None);
            return;
        }
        let Some(doc) = frame(&mut self.active.editor) else {
            p.layers[9].place(None);
            return;
        };
        let mapped = |rev, span: &std::ops::Range<usize>| {
            use deve_render::{Affinity, Pos};
            let start = doc.map(
                rev,
                Pos {
                    offset: span.start,
                    affinity: Affinity::After,
                },
            );
            let end = doc.map(
                rev,
                Pos {
                    offset: span.end,
                    affinity: Affinity::Before,
                },
            );
            (start, end)
        };
        for w in &mut p.widgets {
            if let Some(Subject::Heading(rev, span)) = w.owner.as_deref_mut()
                && *rev != doc.revision()
            {
                let (start, end) = mapped(*rev, span);
                if let (Some(a), Some(b)) = (start, end)
                    && a.offset < b.offset
                {
                    *rev = doc.revision();
                    *span = a.offset..b.offset;
                }
            }
        }
        if o.focus {
            // Track both ends. A deletion can leave the next heading at
            // exactly the old offset, even with the same title.
            if let Some((rev, span)) = o.choice.take()
                && rev != doc.revision()
            {
                let (start, end) = mapped(rev, &span);
                if let Some(start) = start {
                    o.index = p.headings.partition_point(|h| h.range.start < start.offset);
                }
                o.unseen |= !matches!((start,end),(Some(a),Some(b)) if a.offset < b.offset && p.headings.get(o.index).is_some_and(|h|h.range.start==a.offset));
                o.first = o.index.saturating_sub(3);
                if o.unseen {
                    p.damage(PanelId::Outline);
                }
            }
            o.index = o.index.min(p.headings.len() - 1);
            o.choice = Some((doc.revision(), p.headings[o.index].range.clone()));
        }
        let body = p.layers[0].frame.unwrap();
        if p.sidebar && p.width() < 900. || self.actions.edit.is_some() {
            p.layers[9].place(None);
            o.due = None;
            return;
        }
        let expanded = o.open || p.column();
        let x = p.sidebar_width();
        let width = if expanded { 236. } else { 38. };
        p.layers[9].place(Some(Rect { x, width, ..body }));
        let start = list.len();
        if expanded {
            let count = ((body.height - 36.) / 28.) as usize;
            let n = p.headings.len();
            o.first = o.first.min(n.saturating_sub(count));
            o.index = o.index.min(n - 1);
            list.push(Widget::new(
                Action::Label,
                Role::Label,
                m::open(l),
                [x + 8., body.y, 180., 36.],
            ));
            let mut pin = Widget::new(
                Action::Pin,
                Role::Button,
                m::pin(l),
                [x + 198., body.y + 2., 32., 32.],
            );
            pin.selected = o.pinned;
            list.push(pin);
            for (j, h) in p.headings.iter().skip(o.first).take(count).enumerate() {
                let i = o.first + j;
                let mut w = Widget::new(
                    Action::Heading(i),
                    Role::ListBoxOption,
                    printable(&h.title),
                    [x + 4., body.y + 36. + 28. * j as f32, 228., 28.],
                );
                w.identify(Subject::Heading(doc.revision(), h.range.clone()));
                w.indent = 10. * h.level as f32;
                w.bold = p.current == Some(i);
                w.focus = o.focus && o.index == i;
                w.selected = if o.focus { w.focus } else { w.bold };
                list.push(w)
            }
        } else {
            let step = (body.height / p.marks.len() as f32).min(18.);
            for (j, &i) in p.marks.iter().enumerate() {
                let mut w = Widget::new(
                    Action::Mark(p.headings[i].level),
                    Role::Button,
                    m::open(l),
                    [x, body.y + (j as f32 + 0.5) * step - 3., width, 6.],
                );
                w.identify(Subject::Heading(
                    doc.revision(),
                    p.headings[i].range.clone(),
                ));
                w.bold = Some(i) == p.current;
                list.push(w)
            }
        }
        for w in &mut list[start..] {
            w.overlay = Some(PanelId::Outline)
        }
    }
}
