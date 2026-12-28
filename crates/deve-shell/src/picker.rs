//! Hold IDs, never editor references or snapshots of command permissions.
use super::*;
use KeyPress as K;
use msg::palette as m;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Choice {
    Doc(Id),
    Command(usize),
}
pub(super) struct Picker {
    pub entry: actions::Entry,
    target: TargetId,
    focus: Option<Action>,
    query: String,
    version: Option<u64>,
    results: TargetId,
    rows: Vec<Choice>,
    total: usize,
    index: usize,
    #[cfg(test)]
    scans: usize,
}
fn lower(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
}
fn score(name: &str, path: impl FnOnce() -> String, q: &str, words: &[&str]) -> Option<usize> {
    if q.is_empty() {
        return Some(0);
    }
    let n = lower(name);
    if n.starts_with(q) {
        return Some(0);
    }
    if n.split_whitespace().any(|w| w.starts_with(q)) {
        return Some(1);
    }
    let mut missing = words.iter().filter(|w| !n.contains(**w)).peekable();
    if missing.peek().is_none() {
        return Some(2);
    }
    let p = lower(&path());
    missing.all(|w| p.contains(*w)).then_some(3)
}
impl Picker {
    fn update(&mut self, side: &sidebar::Sidebar, recent: &[Id], lang: Lang) {
        let field = &self.entry.field;
        let changed = field.field.marked().is_none() && field.text() != self.query;
        if !changed && self.version == Some(side.version) {
            return;
        }
        #[cfg(test)]
        {
            self.scans += 1
        }
        let prior = self
            .version
            .and_then(|_| self.rows.get(self.index))
            .copied();
        self.version = Some(side.version);
        if changed {
            self.query = field.text().to_owned();
        }
        let commands = self.query.starts_with('>');
        let q = lower(self.query.strip_prefix('>').unwrap_or(&self.query).trim());
        let words: Vec<_> = q.split_whitespace().collect();
        let mut by_rank: [Vec<Choice>; 4] = Default::default();
        self.results = TargetId::new();
        self.rows.clear();
        self.total = 0;
        if commands {
            for (i, e) in MENU.iter().enumerate() {
                if let Some(rank) = score((e.title)(lang), || e.id.into(), &q, &words) {
                    by_rank[rank].push(Choice::Command(i));
                    self.total += 1;
                }
            }
        } else {
            if q.is_empty() {
                for &id in recent {
                    if id != Id::ROOT && side.live(id) && !side.folder(id) {
                        self.rows.push(Choice::Doc(id));
                        self.total += 1;
                    }
                }
            }
            side.documents(|id, name| {
                if q.is_empty() && recent.contains(&id) {
                    return;
                }
                if let Some(rank) = score(
                    name,
                    || side.parent(id).map_or_else(String::new, |p| side.path(p)),
                    &q,
                    &words,
                ) {
                    self.total += 1;
                    if by_rank[rank].len() < 50 {
                        by_rank[rank].push(Choice::Doc(id))
                    }
                }
            });
        }
        self.rows
            .extend(by_rank.into_iter().flatten().take(50 - self.rows.len()));
        self.index = if changed {
            0
        } else if let Some(old) = prior {
            self.rows
                .iter()
                .position(|r| *r == old)
                .unwrap_or(self.rows.len())
        } else {
            0
        };
    }
}

impl Shell {
    pub(super) fn open_picker(&mut self, commands: bool) {
        self.actions.cancel_destination();
        self.active.release();
        self.held = None;
        self.active.panel.outside = true;
        self.active.refresh(Scroll::Keep, false);
        self.link_event(&Event::Hover(0., 0., false));
        self.picker = Some(Picker {
            entry: actions::Entry::new(Control::new(if commands { ">" } else { "" })),
            target: self.active.target(),
            focus: self.focus,
            query: String::new(),
            version: None,
            results: TargetId::new(),
            rows: vec![],
            total: 0,
            index: 0,
            #[cfg(test)]
            scans: 0,
        });
    }
    pub(super) fn renew_picker(&mut self) {
        if let Some(p) = &mut self.picker {
            p.target = self.active.target();
            p.focus = self.focus;
            p.version = None;
            self.active.panel.outside = true;
        }
    }
    fn dismiss_picker(&mut self) {
        if let Some(p) = self.picker.take()
            && p.entry.field.pending
        {
            self.actions.discard = Some(p.entry.field.id())
        }
        self.active.panel.overlay(None, None);
        self.focus_control(self.focus);
    }
    fn permission(&self, p: &Picker, c: Choice) -> Result<(), String> {
        if self.active.target() != p.target || self.focus != p.focus {
            return Err(msg::command::unavailable(self.language()).into());
        }
        match c {
            Choice::Command(i) => self.available(MENU[i].action),
            Choice::Doc(id) if self.side.live(id) && !self.active.leaving() => Ok(()),
            _ => Err(msg::problem::item_missing(self.language()).into()),
        }
    }
    pub(super) fn choose_result(&mut self, i: usize) {
        if let Some(p) = &mut self.picker
            && p.entry.field.field.marked().is_none()
        {
            p.index = i;
            self.choose(false);
        }
    }
    fn choose(&mut self, new: bool) {
        let Some(p) = &self.picker else { return };
        let Some(&c) = p.rows.get(p.index) else {
            return;
        };
        if self.permission(p, c).is_err() {
            return;
        }
        self.dismiss_picker();
        match c {
            Choice::Doc(id) => self.open_tab(id, new),
            Choice::Command(i) => self.invoke(MENU[i].action),
        }
    }
    pub(super) fn picker_input(&mut self, id: TargetId, call: Call) -> Answer {
        let p = self.picker.as_mut().unwrap();
        if p.entry.field.id() != id {
            return Answer::None;
        }
        if let Some(a) = self.active.panel.geometry(&p.entry.field.field, &call) {
            return a;
        }
        let answer = p.entry.field.input(call, 65536);
        if answer == Answer::Done {
            self.sync_ui();
        }
        answer
    }
    pub(super) fn picker_event(&mut self, e: &Event) -> bool {
        let p = self.picker.as_mut().unwrap();
        match e {
            Event::Key(_) if p.entry.field.field.marked().is_some() => {}
            Event::Key(K::Escape) => self.dismiss_picker(),
            Event::Key(K::Up) => p.index = p.index.saturating_sub(1),
            Event::Key(K::Down) => p.index = (p.index + 1).min(p.rows.len().saturating_sub(1)),
            Event::Key(K::Enter | K::Open(_)) | Event::Command(Command::Enter) => {
                self.choose(matches!(e, Event::Key(K::Open(true))))
            }
            Event::Command(c) | Event::Invoke(MenuAction::Edit(c)) => p.entry.command(*c),
            Event::Insert(s) => {
                p.entry.field.input(Call::Insert(s.clone(), None), 65536);
            }
            Event::Pasted(t, _) | Event::Taken(t, _) => return p.entry.answer(t, e),
            Event::Press(x, y, ..) | Event::CommandPress(x, y) | Event::LinkDown(x, y, _) => {
                if let Some(w) = self
                    .active
                    .panel
                    .widgets
                    .iter()
                    .find(|w| w.layer() == PanelId::Picker && w.hit(*x, *y))
                {
                    if let Action::Result(i) = w.action {
                        p.index = i;
                        self.choose(!matches!(e, Event::Press(..)))
                    }
                } else {
                    self.dismiss_picker()
                }
            }
            Event::Close | Event::Invoke(_) | Event::Mode(_) => {
                self.dismiss_picker();
                return false;
            }
            Event::Resize(..)
            | Event::Appearance(..)
            | Event::Front(_)
            | Event::Wake
            | Event::OpenFailed => return false,
            _ => {}
        }
        true
    }
    pub(super) fn picker_widgets(&mut self, list: &mut Vec<Widget>) {
        let l = self.language();
        let panel = &mut self.active.panel;
        let Some(p) = &mut self.picker else {
            panel.layers[8].place(None);
            return;
        };
        p.update(&self.side, &self.recent, l);
        for w in list.iter_mut() {
            w.focus = false
        }
        let x = (panel.width() - 640.) / 2.;
        let count = (((panel.height() - 156.) / 30.) as usize)
            .clamp(1, 14)
            .min(p.rows.len());
        let first = (p.index + 1)
            .saturating_sub(count)
            .min(p.rows.len() - count);
        let height = 82. + count as f32 * 30.;
        panel.layers[8].place(Some(deve_render::Rect {
            x,
            y: 42.,
            width: 640.,
            height,
        }));
        let mut field = Widget::new(
            Action::Field,
            Role::TextInput,
            m::open(l),
            [x + 12., 50., 616., 30.],
        );
        field.focus = true;
        field.overlay = Some(PanelId::Picker);
        panel.place_line(Some(&p.entry.field.field), Some(field.rect), true);
        list.push(field);
        let p = self.picker.as_ref().unwrap();
        let mut footer = if p.rows.is_empty() {
            m::none(l).into()
        } else if p.total > 50 {
            m::more(l, &(p.total - 50).to_string())
        } else {
            String::new()
        };
        for i in first..first + count {
            let c = p.rows[i];
            let (title, hint) = match c {
                Choice::Doc(id) => (
                    self.side.title(id),
                    self.side
                        .parent(id)
                        .map_or_else(String::new, |p| self.side.path(p)),
                ),
                Choice::Command(k) => {
                    let cmd = &MENU[k];
                    (
                        (cmd.title)(l).into(),
                        format!("{}     {}", cmd.id, cmd.keys(l.platform)),
                    )
                }
            };
            let mut w = Widget::new(
                Action::Result(i),
                Role::ListBoxOption,
                title,
                [x + 6., 86. + (i - first) as f32 * 30., 628., 30.],
            );
            w.owner = Some(p.results);
            w.overlay = Some(PanelId::Picker);
            w.selected = p.index == i;
            w.hint = hint;
            if let Err(why) = self.permission(p, c) {
                w.disabled = true;
                if w.selected {
                    footer = why;
                }
            }
            list.push(w)
        }
        let mut f = Widget::new(
            Action::Label,
            Role::Label,
            footer,
            [x + 6., 42. + height - 34., 628., 30.],
        );
        f.overlay = Some(PanelId::Picker);
        list.push(f)
    }
}
#[cfg(test)]
mod checks {
    use super::*;
    use crate::fixture::window;
    #[test]
    fn revalidate() {
        window(|s| {
            s.handle(0, s.binding("⇧⌘P", false).unwrap());
            s.handle(0, Event::Insert("select-all".into()));
            let id = s.target();
            s.active.input.id = TargetId::new();
            s.handle(1, Event::Key(K::Enter));
            assert_eq!(s.target(), id);
            assert!(s.active.editor.as_ref().unwrap().selection().is_empty());
            s.handle(2, Event::Key(K::Escape));
            s.handle(3, s.binding("⇧⌘P", false).unwrap());
            s.handle(3, Event::Insert("paste".into()));
            s.active.trashed = true;
            s.handle(4, Event::Key(K::Enter));
            assert!(s.picker.is_some());
            assert!(s.active.effect.is_none());
        })
    }
    #[test]
    fn original_selection() {
        window(|s| {
            let id = s.target();
            s.handle(0, s.binding("⇧⌘P", false).unwrap());
            s.handle(0, Event::Insert("select-all".into()));
            s.handle(1, Event::Key(K::Enter));
            assert_eq!(s.target(), id);
            assert!(!s.active.editor.as_ref().unwrap().selection().is_empty());
        })
    }
    #[test]
    fn matching() {
        assert_eq!(score("The Sea", String::new, "sea", &["sea"]), Some(1));
        assert_eq!(score("Seaside", String::new, "sea", &["sea"]), Some(0));
        assert_eq!(
            score("North Sea", String::new, "sea north", &["sea", "north"]),
            Some(2)
        );
        assert_eq!(
            score("North", || "Sea".into(), "sea north", &["sea", "north"]),
            Some(3)
        );
        window(|s| {
            for n in 1..=10000u32 {
                let mut bytes = [33; 32];
                bytes[..4].copy_from_slice(&n.to_be_bytes());
                s.side.insert(&deve_model::wire::Node {
                    id: Id(bytes),
                    parent: Id::ROOT,
                    kind: NodeKind::Doc,
                    name: format!("Title {n}").into(),
                });
            }
            s.side.arrange();
            s.recent = vec![Id([9; 32]), s.doc];
            s.handle(0, s.binding("⌘K", false).unwrap());
            assert_eq!(s.picker.as_ref().unwrap().rows[0], Choice::Doc(Id([9; 32])));
            let id = s.target();
            s.input(1, id, Call::Mark("ti".into(), 2..2, None));
            assert!(s.binding("↵", false).is_none());
            assert_eq!(s.picker.as_ref().unwrap().scans, 1);
            s.input(2, id, Call::Insert("TITLE".into(), None));
            for t in 3..13 {
                s.handle(t, Event::Wake);
            }
            let p = s.picker.as_ref().unwrap();
            assert_eq!((p.scans, p.total, p.rows.len()), (2, 10000, 50));
            s.handle(14, Event::Press(30., 620., 1, false));
            assert_eq!(
                s.input(14, id, Call::Insert("x".into(), None)),
                Answer::None
            );
        })
    }
    #[test]
    fn catalogue_routes() {
        for (i, item) in MENU.iter().enumerate() {
            let mut outcomes = vec![];
            for route in 0..3 {
                if route == 2 && item.keys(Platform::Macos).is_empty() {
                    continue;
                }
                window(|s| {
                    if item.scope == Scope::Tree {
                        s.focus_control(Some(Action::Row(s.doc)));
                        s.side.chosen = Some(s.doc);
                    }
                    if matches!(item.action, MenuAction::Edit(Command::Copy | Command::Cut)) {
                        s.handle(0, Event::Command(Command::SelectAll))
                    }
                    s.sync_ui();
                    let allowed = s.available(item.action);
                    let event = match route {
                        0 => s.menu(i),
                        1 => {
                            s.handle(0, Event::Invoke(MenuAction::Palette(true)));
                            s.handle(0, Event::Insert(item.id.into()));
                            let p = s.picker.as_mut().unwrap();
                            p.index = p
                                .rows
                                .iter()
                                .position(|r| *r == Choice::Command(i))
                                .unwrap();
                            s.sync_ui();
                            if let Err(why) = &allowed {
                                assert!(
                                    s.active.panel.widgets.iter().any(|w| w.name == *why),
                                    "{}",
                                    item.id
                                );
                            }
                            Some(Event::Key(K::Enter))
                        }
                        _ => s.binding(item.keys(Platform::Macos), false),
                    };
                    if route != 1 && allowed.is_ok() {
                        assert!(
                            matches!(event,Some(Event::Invoke(a))if a==item.action),
                            "{}",
                            item.id
                        )
                    }
                    if let Some(e) = event {
                        s.handle(1, e)
                    }
                    if allowed.is_err() {
                        if route == 1 {
                            assert!(s.picker.is_some());
                            s.dismiss_picker();
                        }
                        assert_eq!(s.available(item.action), allowed);
                    }
                    let o = &s.active;
                    outcomes.push(format!(
                        "{:?}",
                        (
                            s.tabs.quitting,
                            o.panel.mode,
                            s.side.visible,
                            s.focus,
                            s.naming(),
                            s.picker.as_ref().map(|p| &p.query),
                            o.editor.as_ref().unwrap().selection(),
                            o.effect.as_ref().map(std::mem::discriminant),
                            o.editor.as_ref().unwrap().view().to_string()
                        )
                    ));
                });
            }
            assert!(
                outcomes.windows(2).all(|x| x[0] == x[1]),
                "{} {outcomes:?}",
                item.id
            );
        }
    }
}
