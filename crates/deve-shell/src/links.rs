//! Resolve a relative reference once, in the displayed tree, on release.
use super::*;
use deve_render::{Affinity, Align, Pos, TargetClass};
use msg::link as m;

#[derive(PartialEq)]
struct Hit {
    target: TargetId,
    revision: deve_render::TextRevision,
    right: bool,
    range: std::ops::Range<usize>,
    url: String,
    class: TargetClass,
}
#[derive(Default)]
pub(super) struct Links {
    down: Option<(Hit, bool)>,
    pointer: Option<(f32, f32)>,
    hover: Option<String>,
    shown: Option<String>,
    pub external: Option<String>,
    fragment: Option<(Id, String)>,
}
impl Links {
    pub fn hint(&self) -> Option<&str> {
        self.hover.as_deref()
    }
}
fn decode(s: &str) -> Option<String> {
    let mut bytes = s.bytes();
    let mut out = Vec::with_capacity(s.len());
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let a = char::from(bytes.next()?).to_digit(16)?;
            let b = char::from(bytes.next()?).to_digit(16)?;
            (16 * a + b) as u8
        } else {
            b
        });
    }
    String::from_utf8(out).ok()
}
fn unsafe_text(s: &str) -> bool {
    s.contains('\\') || printable(s) != s
}
fn slug(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' '))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}
fn heading(h: &[deve_render::Heading], fragment: &str) -> Option<usize> {
    let mut used = std::collections::HashMap::<String, usize>::new();
    for item in h {
        let base = slug(&item.title);
        let mut key = base.clone();
        let mut n = used.get(&base).copied().unwrap_or(0);
        for _ in 0..=h.len() {
            if !used.contains_key(&key) {
                break;
            }
            n += 1;
            key = format!("{base}-{n}")
        }
        if key == fragment {
            return Some(item.range.start);
        }
        used.insert(base, n);
        used.entry(key).or_default();
    }
    None
}
impl Shell {
    /// Hand pointer while Command is held over a renderer link.
    pub fn pointing(&self) -> bool {
        self.links.hover.is_some()
    }
    fn hit_link(&mut self, x: f32, y: f32) -> Option<Hit> {
        if self.side.visible && x < 264. || self.active.panel.inside(x, y) || self.covered(x, y) {
            return None;
        }
        let target = self.target();
        let doc = frame(&mut self.active.editor)?;
        let (right, l) = self.active.panel.link(doc, x, y)?;
        Some(Hit {
            target,
            revision: doc.revision(),
            right,
            range: l.range,
            url: l.target.into(),
            class: l.class,
        })
    }
    pub(super) fn refresh_link(&mut self) {
        self.links.hover = self
            .links
            .pointer
            .and_then(|(x, y)| self.hit_link(x, y))
            .map(|l| printable(&l.url));
    }
    pub(super) fn link_presented(&mut self) {
        self.links.shown = self.links.hover.clone().filter(|url| {
            self.active
                .panel
                .widgets
                .iter()
                .any(|w| w.status && w.name == *url)
        });
    }
    pub(super) fn link_event(&mut self, event: &Event) -> bool {
        match *event {
            Event::Hover(x, y, cmd) => {
                self.links.pointer = cmd.then_some((x, y));
            }
            Event::LinkDown(x, y, shift) => {
                self.actions.auto_open = None;
                self.actions.interacted = true;
                self.links.pointer = Some((x, y));
                self.links.down = self
                    .hit_link(x, y)
                    .filter(|h| self.links.shown.as_ref() == Some(&printable(&h.url)))
                    .map(|l| (l, shift));
            }
            Event::LinkUp(x, y, cmd) => {
                self.links.pointer = cmd.then_some((x, y));
                if let Some((hit, shift)) = self.links.down.take()
                    && cmd
                    && self.links.shown.as_ref() == Some(&printable(&hit.url))
                    && self.hit_link(x, y).as_ref() == Some(&hit)
                {
                    self.links.pointer = None;
                    self.follow(&hit.url, hit.class, shift);
                }
            }
            Event::OpenFailed => self.actions.local = Some(m::application(self.language()).into()),
            Event::Drag(..)
            | Event::Release
            | Event::Front(false)
            | Event::Press(..)
            | Event::CommandPress(..) => {
                let captured = self.links.down.take().is_some();
                self.links.pointer = None;
                return captured && matches!(event, Event::Drag(..) | Event::Release);
            }
            _ => return false,
        }
        true
    }
    fn follow(&mut self, url: &str, class: TargetClass, new: bool) {
        use TargetClass::*;
        let l = self.language();
        self.actions.local = None;
        if unsafe_text(url) || class == Inert {
            self.actions.local = Some(m::inert(l).into());
            return;
        }
        if matches!(class, Web | Mail) {
            self.links.external = Some(url.into());
            return;
        }
        let (raw, frag) = url.split_once('#').unwrap_or((url, ""));
        let raw = raw.split('?').next().unwrap();
        let id = if class == Fragment {
            self.doc
        } else {
            if !self.drain_tree() {
                return;
            }
            let Some(path) = decode(raw).filter(|p| !unsafe_text(p) && !p.starts_with('/')) else {
                self.actions.local = Some(m::inert(l).into());
                return;
            };
            let Some(id) = self.relative(&path) else {
                self.actions.local = Some(m::missing(l).into());
                return;
            };
            if self.side.folder(id) || id == Id::ROOT {
                self.actions.local = Some(m::folder(l).into());
                return;
            }
            id
        };
        self.focus_control(None);
        if id != self.doc {
            self.open_tab(id, new)
        }
        self.links.fragment = decode(frag).filter(|s| !s.is_empty()).map(|s| (id, s));
        self.follow_fragment();
    }
    fn relative(&self, path: &str) -> Option<Id> {
        if !self.side.live(self.doc) {
            return None;
        }
        let mut id = self.side.parent(self.doc)?;
        for part in path.split('/') {
            if id != Id::ROOT && !self.side.folder(id) {
                return None;
            }
            id = match part {
                "." => id,
                ".." => self.side.parent(id)?,
                "" => return None,
                _ => self.side.named(id, part)?,
            };
        }
        Some(id)
    }
    pub(super) fn follow_fragment(&mut self) {
        let Some((id, f)) = &self.links.fragment else {
            return;
        };
        if self.doc != *id {
            if !self.tabs.waiting_for(*id) {
                self.links.fragment = None
            }
            return;
        }
        if self.active.editor.is_none() {
            return;
        }
        let at = heading(&self.active.panel.headings, f);
        self.links.fragment = None;
        if let Some(offset) = at {
            self.jump(offset)
        }
    }
    pub(super) fn jump(&mut self, offset: usize) {
        let o = &mut self.active;
        o.panel.in_right = false;
        let Some(mut place) = o
            .editor
            .as_ref()
            .and_then(|e| e.view().pos_of(deve_editor::Byte(offset)).ok())
            .map(deve_editor::Selection::caret)
        else {
            return;
        };
        let step = o.end_input();
        let Some(e) = &mut o.editor else { return };
        if let Some(step) = step {
            place = place.carried(&step, e.view());
        }
        let Ok(deve_editor::Byte(offset)) = e.view().byte_of(place.head) else {
            return;
        };
        if o.panel.mode != Mode::Preview {
            e.select(o.now, place);
            o.flush();
        }
        o.refresh(
            Scroll::To {
                at: Pos {
                    offset,
                    affinity: Affinity::After,
                },
                align: Align::Start,
            },
            false,
        )
    }
}
#[test]
fn gesture() {
    crate::fixture::window(|s| {
        s.active.editor = Some(
            Editor::open(
                crate::fixture::start("plain\n\n[go](https://example.org)"),
                0,
            )
            .unwrap(),
        );
        for mode in [Mode::Source, Mode::Live, Mode::Preview, Mode::Split] {
            s.handle(0, Event::Mode(mode));
            for i in 0..=usize::from(mode == Mode::Split) {
                let r = s.panels()[i].frame.unwrap();
                let (x, y) = (0..150)
                    .step_by(3)
                    .flat_map(|dy| {
                        (40..180)
                            .step_by(4)
                            .map(move |dx| (r.x + dx as f32, r.y + dy as f32))
                    })
                    .find(|&(x, y)| s.hit_link(x, y).is_some())
                    .unwrap_or_else(|| panic!("{mode:?} pane {i}"));
                s.handle(0, Event::Hover(x, y, true));
                assert!(s.pointing());
                let p = s.panels()[PanelId::Status as usize];
                let r = p.frame.unwrap();
                let mut pixels = vec![0; r.width as usize * r.height as usize * 4];
                s.draw(p.id, &mut pixels, r.width as u32).unwrap();
                s.presented(p);
                s.handle(0, Event::LinkDown(x, y, false));
                s.handle(0, Event::Drag(x + 1., y));
                s.handle(0, Event::LinkUp(x, y, true));
                assert!(s.links.external.is_none());
                s.handle(0, Event::LinkDown(x, y, false));
                s.handle(0, Event::LinkUp(x, y, true));
                assert_eq!(
                    s.links.external.take().as_deref(),
                    Some("https://example.org")
                );
            }
        }
    });
}
#[test]
fn destinations() {
    crate::fixture::window(|s| {
        use TargetClass::*;
        let id = Id([33; 32]);
        for (i, name) in [(33, "%41"), (34, "A"), (35, "A")] {
            s.side.insert(&deve_model::wire::Node {
                id: Id([i; 32]),
                parent: Id::ROOT,
                kind: NodeKind::Doc,
                name: name.into(),
            });
        }
        s.side.arrange();
        for raw in [
            "javascript:x",
            "file:///x",
            "//host",
            "\\x",
            "x\\y",
            "../n01",
            "..%2f..",
            "%2fn01",
            "n02",
            "%00",
            "%zz",
            "n01/..",
            "https://a/\u{202e}",
        ] {
            s.follow(raw, TargetClass::of(raw), true);
            assert!(
                s.actions.local.is_some() && s.links.external.is_none() && s.doc == Id([1; 32]),
                "{raw}"
            );
        }
        for raw in ["https://a/", "http://a", "mailto:x@y"] {
            s.follow(raw, TargetClass::of(raw), false);
            assert_eq!(s.links.external.take().as_deref(), Some(raw))
        }
        assert_eq!(s.relative("n02/.././A"), Some(Id([34; 32])));
        s.follow("%2541?q#part", Relative, true);
        assert_eq!(s.doc, id);
    });
    let doc =
        deve_render::Document::new("# A 中!\n\n## A 中!\n".into(), deve_render::TextRevision(0))
            .unwrap();
    let heads: Vec<_> = doc.outline().collect();
    assert_eq!(heading(&heads, "a-中-1"), Some(heads[1].range.start));
    assert_eq!(heading(&heads, "none"), None);
}
#[cfg(test)]
mod jumps {
    use super::*;
    use crate::fixture::*;
    use deve_editor::{Pos as P, Selection};
    fn link_at(s: &mut Shell, nth: usize) -> (f32, f32) {
        let r = s.panels()[0].frame.unwrap();
        let mut seen: Vec<std::ops::Range<usize>> = vec![];
        for dy in (0..500).step_by(4) {
            for dx in (0..600).step_by(3) {
                let (x, y) = (r.x + dx as f32, r.y + dy as f32);
                if let Some(h) = s.hit_link(x, y)
                    && !seen.contains(&h.range)
                {
                    if seen.len() == nth {
                        return (x, y);
                    }
                    seen.push(h.range)
                }
            }
        }
        panic!("no link")
    }
    const TEXT: &str = "start of text\n\n[go](#part)\n\n[other](n03)\n\n# Part\n\nend";

    #[test]
    fn link_over_retry() {
        window(|s| {
            load(s, TEXT);
            s.page.terminal = true;
            s.page.paused = Some("ConnectionLimit".into());
            s.sync_ui();
            let (x, y) = link_at(s, 0);
            s.handle(0, Event::Hover(x, y, true));
            assert!(
                s.active
                    .panel
                    .widgets
                    .iter()
                    .any(|w| w.status && w.name == "#part")
            );
            s.handle(0, Event::Hover(x, y, false));
            assert!(
                s.active
                    .panel
                    .widgets
                    .iter()
                    .any(|w| w.action == Action::Retry)
            );
        })
    }
    #[test]
    fn link_under_drawer() {
        window(|s| {
            load(
                s,
                "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx [go](#part)",
            );
            s.handle(0, Event::Resize(640., 500., 1.));
            s.handle(0, Event::Key(KeyPress::Sidebar));
            let (x, y) = link_at(s, 0);
            assert!(x >= 320.);
            s.drawer(true);
            s.sync_ui();
            s.handle(0, Event::Hover(x, y, true));
            assert!(!s.pointing());
            assert!(s.kept_event(&Event::LinkDown(x, y, false)));
            assert!(s.kept_event(&Event::Press(x, y, 1, false)));
            s.begin_name(Some(NodeKind::Doc));
            assert!(s.naming());
            assert!(s.kept_event(&Event::LinkDown(x, y, false)));
            assert!(s.kept_event(&Event::Press(x, y, 1, false)));
        })
    }
    /// Where does a composed word land after a jump inside of the document?
    #[test]
    fn composition_and_jump() {
        for way in ["fragment", "pinned", "hovered", "plain click"] {
            window(|s| {
                load(s, TEXT);
                let e = s.active.editor.as_mut().unwrap();
                e.select(0, Selection::caret(P(5)));
                s.active.refresh(Scroll::Keep, false);
                if way == "pinned" {
                    s.handle(0, Event::Invoke(MenuAction::Pin));
                }
                let id = s.target();
                s.input(1, id, Call::Key);
                assert_eq!(
                    s.input(1, id, Call::Mark("zhong".into(), 5..5, None)),
                    Answer::Done
                );
                assert!(s.marked_text());
                match way {
                    "fragment" => {
                        let (x, y) = link_at(s, 0);
                        s.handle(2, Event::Hover(x, y, true));
                        present(s, PanelId::Status);
                        s.handle(2, Event::LinkDown(x, y, false));
                        s.handle(2, Event::LinkUp(x, y, true));
                    }
                    "plain click" => {
                        let (x, y) = link_at(s, 0);
                        s.handle(2, Event::Press(x, y, 1, false));
                        s.handle(2, Event::Release);
                    }
                    _ => {
                        if way == "hovered" {
                            s.handle(2, Event::Hover(276., 100., false));
                            poll(s, 400);
                            assert!(!s.outline.focus);
                        }
                        let w = s
                            .active
                            .panel
                            .widgets
                            .iter()
                            .find(|w| w.action == Action::Heading(0))
                            .unwrap()
                            .rect;
                        s.handle(500, Event::Press(w.x + 20., w.y + 5., 1, false));
                        s.handle(500, Event::Release);
                    }
                }
                assert!(!s.marked_text(), "{way}");
                assert!(s.take_discard().is_some());
                let e = s.active.editor.as_ref().unwrap();
                assert_eq!(
                    e.view().to_string(),
                    TEXT.replacen("start", "startzhong", 1)
                );
                if way != "plain click" {
                    assert!(
                        e.view().to_string()[e.selection().head.0 as usize..].starts_with("# Part"),
                        "{way}"
                    );
                }
            })
        }
    }

    #[test]
    fn release_rechecks_link_and_modifier() {
        window(|s| {
            for change in [true, false] {
                let url = "[a](https://a.example/)\n\nx";
                s.active.editor = Some(Editor::open(start(url), 0).unwrap());
                s.active.refresh(Scroll::Keep, false);
                let (x, y) = link_at(s, 0);
                s.handle(0, Event::Hover(x, y, true));
                present(s, PanelId::Status);
                s.handle(0, Event::LinkDown(x, y, false));
                assert!(s.links.down.is_some());
                if change {
                    s.active.editor = Some(
                        Editor::open(start(&url.replace("a.example", "b.example")), 0).unwrap(),
                    );
                    s.active.refresh(Scroll::Keep, false);
                }
                s.handle(1, Event::LinkUp(x, y, change));
                assert!(s.links.external.is_none());
            }
            s.handle(2, Event::OpenFailed);
            assert!(s.actions.local.is_some());
        });
    }
    #[test]
    fn fragment_needs_its_document_and_editor() {
        window(|s| {
            load(s, TEXT);
            let before = s.active.editor.as_ref().unwrap().selection();
            s.links.fragment = Some((Id([3; 32]), "part".into()));
            s.follow_fragment();
            assert_eq!(s.active.editor.as_ref().unwrap().selection(), before);
            s.links.fragment = Some((s.doc, "part".into()));
            let editor = s.active.editor.take();
            s.follow_fragment();
            s.active.editor = editor;
            s.follow_fragment();
            assert_ne!(s.active.editor.as_ref().unwrap().selection(), before);
        });
    }
    #[test]
    fn link_controls_and_trash() {
        window(|s| {
            load(s, "[a](https://a.example/\u{202e}x)\n\n# h");
            let (x, y) = link_at(s, 0);
            s.handle(0, Event::Hover(x, y, true));
            assert!(s.links.hover.as_ref().unwrap().contains(r"\u{202e}"));
            s.follow("n03%5c", TargetClass::of("n03%5c"), true);
            assert_eq!(s.actions.local.as_deref(), Some(m::inert(EN)));
            let parent = Id([2; 32]);
            s.side.insert(&deve_model::wire::Node {
                id: parent,
                parent: Id::TRASH,
                kind: NodeKind::Dir,
                name: "folder".into(),
            });
            for id in [1, 3] {
                s.side.insert(&deve_model::wire::Node {
                    id: Id([id; 32]),
                    parent,
                    kind: NodeKind::Doc,
                    name: format!("n0{id}").into(),
                });
            }
            s.side.arrange();
            assert!(s.relative("n03").is_none());
        });
    }
}
