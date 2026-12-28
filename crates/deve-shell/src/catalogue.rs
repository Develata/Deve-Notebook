//! One definition per user command. A chord uses canonical modifier order.
use super::*;
use KeyPress as K;
use MenuAction::*;
use msg::{command as c, tree as t};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Identity carried between user interfaces and the window.
pub enum MenuAction {
    /// Leave all documents.
    Quit,
    /// Show the start page.
    Repository,
    /// Leave this repository.
    WindowClose,
    /// Search names, or start with the command prefix.
    Palette(bool),
    /// Focus the heading list.
    Outline,
    /// Toggle a fixed column.
    Pin,
    /// Close the current tab or the empty window.
    Close,
    /// An editing command.
    Edit(Command),
    /// Choose a presentation.
    View(Mode),
    /// Switch live and source.
    Toggle,
    /// A focus-sensitive window operation.
    Key(K),
    /// Create a child or sibling.
    New(NodeKind),
    /// Restore the last deletion.
    Restore,
    /// Restore into the repository root.
    Root,
    /// End a temporary offer.
    EndOffer,
    /// Open the new document.
    Created,
    /// Acknowledge the displayed result.
    Dismiss,
    /// Clear a local message.
    Clear,
    /// Stop waiting for the displayed request.
    Abandon,
    /// Cancel a pending opening.
    Cancel,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Where the shortcut is interpreted.
pub enum Scope {
    /// Global.
    Window,
    /// Text or field.
    Text,
    /// Focused tree row only.
    Tree,
}
/// One static catalogue record.
pub struct MenuItem {
    /// Stable identifier.
    pub id: &'static str,
    /// Localized menu.
    pub group: fn(Lang) -> &'static str,
    /// Localized label.
    pub title: fn(Lang) -> &'static str,
    /// Dispatch identity.
    pub action: MenuAction,
    /// Binding domain.
    pub scope: Scope,
    mac: &'static str,
    pc: &'static str,
}
macro_rules! item {
    ($group:ident,$id:literal,$title:path,$action:expr,$scope:ident,$mac:literal,$pc:literal) => {
        MenuItem {
            id: $id,
            group: msg::menu::$group,
            title: $title,
            action: $action,
            scope: Scope::$scope,
            mac: $mac,
            pc: $pc,
        }
    };
}
/// Menu order and shortcuts.
pub const MENU: &[MenuItem] = &[
    item!(app, "app.quit", c::quit, Quit, Window, "⌘Q", "Alt+F4"),
    item!(
        file,
        "repo.open",
        msg::desktop::repository,
        Repository,
        Window,
        "⌘O",
        "Ctrl+O"
    ),
    item!(
        file,
        "window.close",
        msg::desktop::window,
        WindowClose,
        Window,
        "⇧⌘W",
        "Ctrl+Shift+W"
    ),
    item!(
        file,
        "palette.open",
        msg::palette::open,
        Palette(false),
        Window,
        "⌘K",
        "Ctrl+K"
    ),
    item!(
        file,
        "palette.commands",
        msg::palette::commands,
        Palette(true),
        Window,
        "⇧⌘P",
        "Ctrl+Shift+P"
    ),
    item!(
        file,
        "doc.create",
        t::menu::create_doc,
        New(NodeKind::Doc),
        Window,
        "⌘N",
        "Ctrl+N"
    ),
    item!(
        file,
        "dir.create",
        t::menu::create_folder,
        New(NodeKind::Dir),
        Window,
        "",
        ""
    ),
    item!(
        file,
        "node.open",
        t::menu::open,
        Key(K::Open(false)),
        Tree,
        "⌘↓",
        "Ctrl+Down"
    ),
    item!(
        file,
        "tab.open",
        t::menu::open_new_tab,
        Key(K::Open(true)),
        Tree,
        "⌘↵",
        "Ctrl+Enter"
    ),
    item!(
        file,
        "node.rename",
        t::menu::rename,
        Key(K::Enter),
        Tree,
        "↵",
        "F2"
    ),
    item!(
        file,
        "node.delete",
        t::menu::delete,
        Key(K::Delete),
        Tree,
        "⌘⌫",
        "Delete"
    ),
    item!(
        file,
        "node.restore",
        t::menu::put_back,
        Restore,
        Window,
        "",
        ""
    ),
    item!(file, "node.restore-root", t::root, Root, Window, "", ""),
    item!(
        file,
        "doc.open-created",
        c::created,
        Created,
        Window,
        "",
        ""
    ),
    item!(file, "tree.abandon", t::abandon, Abandon, Window, "", ""),
    item!(file, "tree.dismiss", t::dismiss, Dismiss, Window, "", ""),
    item!(file, "tree.clear", c::clear, Clear, Window, "", ""),
    item!(
        file,
        "tree.end-offer",
        c::end_offer,
        EndOffer,
        Window,
        "",
        ""
    ),
    item!(file, "tab.cancel", msg::tab::cancel, Cancel, Window, "", ""),
    item!(file, "tab.close", c::close, Close, Window, "⌘W", "Ctrl+W"),
    item!(
        edit,
        "undo",
        c::undo,
        Edit(Command::Undo),
        Text,
        "⌘Z",
        "Ctrl+Z"
    ),
    item!(
        edit,
        "redo",
        c::redo,
        Edit(Command::Redo),
        Text,
        "⇧⌘Z",
        "Ctrl+Y"
    ),
    item!(
        edit,
        "cut",
        c::cut,
        Edit(Command::Cut),
        Text,
        "⌘X",
        "Ctrl+X"
    ),
    item!(
        edit,
        "copy",
        c::copy,
        Edit(Command::Copy),
        Text,
        "⌘C",
        "Ctrl+C"
    ),
    item!(
        edit,
        "paste",
        c::paste,
        Edit(Command::Paste),
        Text,
        "⌘V",
        "Ctrl+V"
    ),
    item!(
        edit,
        "select-all",
        c::select_all,
        Edit(Command::SelectAll),
        Text,
        "⌘A",
        "Ctrl+A"
    ),
    item!(
        edit,
        "composition.put",
        msg::composition::put,
        Edit(Command::PutRefused),
        Text,
        "",
        ""
    ),
    item!(
        edit,
        "composition.copy",
        msg::composition::copy,
        Edit(Command::CopyRefused),
        Text,
        "",
        ""
    ),
    item!(
        edit,
        "composition.discard",
        msg::composition::remove,
        Edit(Command::DiscardRefused),
        Text,
        "",
        ""
    ),
    item!(
        view,
        "outline.open",
        msg::outline::open,
        Outline,
        Window,
        "⇧⌘O",
        "Ctrl+Shift+O"
    ),
    item!(view, "outline.pin", msg::outline::pin, Pin, Window, "", ""),
    item!(
        view,
        "tab.next",
        msg::tab::next,
        Key(K::Cycle(false)),
        Window,
        "⌃⇥",
        "Ctrl+Tab"
    ),
    item!(
        view,
        "tab.prev",
        msg::tab::previous,
        Key(K::Cycle(true)),
        Window,
        "⌃⇧⇥",
        "Ctrl+Shift+Tab"
    ),
    item!(
        view,
        "view.toggle-sidebar",
        t::sidebar,
        Key(K::Sidebar),
        Window,
        "⌃⌘S",
        "Ctrl+\\"
    ),
    item!(
        view,
        "view.toggle-source",
        c::toggle,
        Toggle,
        Window,
        "⌘/",
        "Ctrl+/"
    ),
    item!(
        view,
        "view.mode.live",
        c::live,
        View(Mode::Live),
        Window,
        "",
        ""
    ),
    item!(
        view,
        "view.mode.source",
        c::source,
        View(Mode::Source),
        Window,
        "",
        ""
    ),
    item!(
        view,
        "view.mode.split",
        c::split,
        View(Mode::Split),
        Window,
        "",
        ""
    ),
    item!(
        view,
        "view.mode.preview",
        c::preview,
        View(Mode::Preview),
        Window,
        "",
        ""
    ),
];
impl MenuItem {
    /// Default shortcut on this platform.
    pub fn keys(&self, p: Platform) -> &'static str {
        if p == Platform::Macos {
            self.mac
        } else {
            self.pc
        }
    }
    /// Safe native key equivalent, or empty.
    pub fn equivalent(&self) -> &'static str {
        if self.scope == Scope::Tree || self.mac.ends_with('⇥') {
            ""
        } else {
            self.mac
        }
    }
}
impl Shell {
    pub(super) fn press_control(&mut self, control: Action) {
        let cmd = match control {
            Action::Sidebar => Key(K::Sidebar),
            Action::New(k) => New(k),
            Action::Close(id) if id == self.doc => Close,
            _ => {
                if let Some(e) = MENU.iter().find(|e| self.button(e.action) == Some(control)) {
                    e.action
                } else {
                    return self.activate(control);
                }
            }
        };
        self.invoke(cmd)
    }
    fn button(&self, a: MenuAction) -> Option<Action> {
        self.active
            .panel
            .widgets
            .iter()
            .find(|w| {
                matches!(
                    (a, w.action),
                    (Restore, Action::Restore)
                        | (Root, Action::Root)
                        | (Dismiss, Action::Dismiss)
                        | (Clear, Action::Clear)
                        | (Created, Action::Created(_))
                        | (EndOffer, Action::EndOffer)
                        | (Abandon, Action::Abandon(_))
                        | (Cancel, Action::Cancel)
                )
            })
            .map(|w| w.action)
    }
    /// Current permission or localized reason.
    pub fn available(&self, a: MenuAction) -> Result<(), String> {
        let l = self.language();
        if self.tabs.quitting.is_some() {
            return Err(msg::status::closing(l).into());
        }
        if matches!(a, Quit | Repository | WindowClose) {
            return Ok(());
        }
        if self.page.start && a != Close {
            return Err(c::unavailable(l).into());
        }
        let ok = match a {
            Edit(c) => {
                if self.enabled(c) {
                    true
                } else {
                    if self.focus.is_none() && !matches!(c, Command::Copy | Command::SelectAll) {
                        self.active.gate()?;
                    }
                    false
                }
            }
            _ if self.naming() => false,
            Outline | Pin => !self.active.panel.headings.is_empty() && !self.active.leaving(),
            Close | Palette(_) => !self.active.leaving(),
            View(_) | Toggle => self.active.editor.is_some() && !self.active.leaving(),
            Key(K::Sidebar) => true,
            Key(K::Cycle(_)) => self.tabs.order.len() > 1 && !self.active.leaving(),
            Key(_) => {
                let Some(Action::Row(id)) = self.focus else {
                    return Err(c::choose(l).into());
                };
                if !self.side.live(id) {
                    return Err(msg::problem::item_missing(l).into());
                }
                !self.actions.busy(id) && self.side.visible
            }
            New(_) => self.tree.is_some() && !self.active.leaving(),
            _ => self.button(a).is_some(),
        };
        ok.then_some(()).ok_or_else(|| c::unavailable(l).into())
    }
    /// Validate a native item.
    pub fn menu(&self, index: usize) -> Option<Event> {
        let a = MENU.get(index)?.action;
        if let Some(p) = &self.picker
            && let Edit(c) = a
        {
            return p.entry.enabled(c).then_some(Event::Command(c));
        }
        self.available(a).ok()?;
        Some(Event::Invoke(a))
    }
    /// Translate a chord without consuming ordinary text.
    pub fn binding(&self, chord: &str, repeat: bool) -> Option<Event> {
        if self.marked_text() {
            return None;
        }
        if self.picker.is_some() {
            let key = match chord {
                "↵" => Some(K::Enter),
                "⌘↵" => Some(K::Open(true)),
                "↑" => Some(K::Up),
                "↓" => Some(K::Down),
                "Esc" => Some(K::Escape),
                _ => None,
            };
            if let Some(k) = key {
                return Some(if repeat && !matches!(k, K::Up | K::Down) {
                    Event::Wake
                } else {
                    Event::Key(k)
                });
            }
        }
        if let Some(item) = MENU.iter().find(|e| {
            !chord.is_empty()
                && e.mac == chord
                && (e.scope != Scope::Tree
                    || self.picker.is_none() && matches!(self.focus, Some(Action::Row(_))))
        }) {
            return Some(if repeat {
                Event::Wake
            } else {
                Event::Invoke(item.action)
            });
        }
        let nav = self.navigating();
        let k = match chord {
            "Esc" => K::Escape,
            "⇥" => K::Tab(false),
            "⇧⇥" => K::Tab(true),
            "↵" if nav || self.naming() => K::Enter,
            "↑" if nav => K::Up,
            "↓" if nav => K::Down,
            "←" if nav => K::Left,
            "→" if nav => K::Right,
            _ => return None,
        };
        Some(
            if repeat && !matches!(k, K::Up | K::Down | K::Left | K::Right) {
                Event::Wake
            } else {
                Event::Key(k)
            },
        )
    }
    pub(super) fn invoke(&mut self, a: MenuAction) {
        let now = self.active.now;
        self.actions.auto_open = None;
        self.actions.interacted = true;
        if a == Edit(Command::DiscardRefused) && self.available(a).is_err() {
            return;
        }
        if self.active.composing() {
            self.active.end_input();
            self.active.refresh(Scroll::Keep, false);
        }
        if let Err(why) = self.available(a) {
            self.actions.local = Some(why);
            return;
        }
        match a {
            Outline => self.show_outline(true),
            Pin => self.pin_outline(),
            Palette(commands) => self.open_picker(commands),
            Repository => self.page.request = Some(DesktopAction::Start),
            WindowClose => self.page.request = Some(DesktopAction::Close),
            Quit => self.quit(now),
            Close if self.doc == Id::ROOT => self.quit(now),
            Close => self.close_tab(self.doc),
            Edit(c) => self.handle(now, Event::Command(c)),
            Toggle => self.handle(
                now,
                Event::Mode(if self.active.panel.mode == Mode::Live {
                    Mode::Source
                } else {
                    Mode::Live
                }),
            ),
            View(m) => self.handle(now, Event::Mode(m)),
            New(kind) => {
                self.side.visible = true;
                self.active.panel.sidebar = true;
                self.begin_name(Some(kind))
            }
            Key(K::Sidebar) => self.activate(Action::Sidebar),
            Key(k) => self.handle(now, Event::Key(k)),
            _ => {
                if let Some(button) = self.button(a) {
                    self.activate(button)
                }
            }
        }
    }
}
#[test]
fn catalogue_chords() {
    for p in [Platform::Macos, Platform::Windows, Platform::Linux] {
        let mut keys = std::collections::BTreeSet::new();
        let mut ids = std::collections::BTreeSet::new();
        for e in MENU {
            assert!(ids.insert(e.id));
            let k = e.keys(p);
            assert!(k.is_empty() || keys.insert(k));
            assert!(!["⌘⌫", "↵", "⌘↵", "⌘↓", "↑", "↓", "←", "→"].contains(&e.equivalent()));
        }
        assert!(keys.contains(if p == Platform::Macos {
            "⌃⌘S"
        } else {
            "Ctrl+\\"
        }));
    }
    crate::fixture::window(|s| {
        assert!(s.binding("⌘⌫", false).is_none());
        s.focus = Some(Action::Row(s.doc));
        assert!(matches!(s.binding("⌘⌫", true), Some(Event::Wake)));
        s.begin_name(Some(NodeKind::Dir));
        assert!(s.naming());
        assert!(s.binding("⌘⌫", false).is_none());
    });
}
