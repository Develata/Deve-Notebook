use super::*;
use crate::layout::{self, Layout, Window};
use deve_model::{BranchId, NodeId, RepoId};
use deve_shell::{DesktopAction, Fonts};
use std::{cell::Cell, collections::BTreeMap, path::PathBuf};

#[derive(Clone)]
struct Native {
    id: u64,
    repo: Option<(RepoId, PathBuf)>,
    window: Retained<NSWindow>,
    view: Retained<View>,
}
impl Native {
    fn detach(&self) {
        self.window.setDelegate(None);
        if let Some(s) = self.view.ivars().take() {
            if let Some(c) = s.client {
                c.shutdown()
            }
            if s.shown {
                // SAFETY: unregister the same main-thread observer before releasing it.
                unsafe {
                    NSWorkspace::sharedWorkspace()
                        .notificationCenter()
                        .removeObserver(&self.view);
                }
                self.window.close()
            }
        }
    }
}
pub(super) struct Desktop {
    network: RefCell<Option<Network>>,
    reader: RefCell<Option<inventory::Reader>>,
    windows: RefCell<Vec<Native>>,
    pub(super) next: Cell<u64>,
    shown: bool,
    clock: Rc<dyn Fn() -> u64>,
    faces: Rc<RefCell<fonts::Faces>>,
    fonts: Fonts,
    board: Retained<NSPasteboard>,
    timer: RefCell<Option<Events>>,
    due: RefCell<BTreeMap<u64, u64>>,
    mtm: MainThreadMarker,
    writer: layout::Writer,
    layout: RefCell<Layout>,
    starting: Cell<bool>,
    voting: Cell<bool>,
    quitting: Cell<bool>,
    waived: Cell<bool>,
}
impl Desktop {
    pub fn new(
        network: Network,
        shown: bool,
        clock: Rc<dyn Fn() -> u64>,
        mtm: MainThreadMarker,
    ) -> Result<Rc<Self>, &'static str> {
        let dir = network.options.root.join("desktop");
        let layout = Layout::read(&dir);
        let arg = if layout.newer() || network.options.store.as_os_str().is_empty() {
            None
        } else {
            Some(network.identify(&network.options.store)?)
        };
        let doc = network.options.doc;
        let faces = fonts::Faces::system();
        let fonts = Fonts::new(faces.files()).map_err(|_| "Cannot load fonts.")?;
        let d = Rc::new(Self {
            reader: RefCell::new(Some(inventory::Reader::new(network.files.clone())?)),
            network: RefCell::new(Some(network)),
            windows: Default::default(),
            next: Cell::new(1),
            shown,
            clock,
            faces: Rc::new(RefCell::new(faces)),
            fonts,
            board: if shown {
                NSPasteboard::generalPasteboard()
            } else {
                NSPasteboard::pasteboardWithUniqueName()
            },
            timer: Default::default(),
            due: Default::default(),
            mtm,
            writer: layout::Writer::new(dir),
            layout: RefCell::new(layout.clone()),
            starting: Cell::new(true),
            voting: Cell::new(false),
            quitting: Cell::new(false),
            waived: Cell::new(false),
        });
        if let Some((repo, p)) = &arg {
            let saved = layout
                .windows
                .iter()
                .find(|w| w.repo == repo.0 && layout::path(&w.path) == *p);
            d.create(Some((*repo, p.clone())), saved, doc)?;
            d.remember(*repo, p)
        }
        for w in &layout.windows {
            if arg.as_ref().is_some_and(|(id, _)| id.0 == w.repo) {
                continue;
            }
            let p = layout::path(&w.path);
            let found = d.network.borrow().as_ref().unwrap().identify(&p);
            let repo = found.ok().filter(|(r, _)| r.0 == w.repo);
            if repo.is_none() && d.windows.borrow().iter().any(|n| n.repo.is_none()) {
                continue;
            }
            d.create(repo, Some(w), None)?;
        }
        if d.windows.borrow().is_empty() {
            d.create(None, None, None)?;
        }
        d.starting.set(false);
        if !d.first().0.isMiniaturized() {
            d.reveal(&d.first().1);
        }
        d.snapshot(false);
        Ok(d)
    }
    pub fn first(&self) -> (Retained<NSWindow>, Retained<View>) {
        let windows = self.windows.borrow();
        (windows[0].window.clone(), windows[0].view.clone())
    }
    #[cfg(feature = "testkit")]
    pub(super) fn hidden(&self, index: usize) -> (Retained<NSWindow>, Retained<View>) {
        assert!(!self.shown);
        let windows = self.windows.borrow();
        (windows[index].window.clone(), windows[index].view.clone())
    }
    fn live(&self) -> Vec<Native> {
        self.windows.borrow().clone()
    }
    pub fn front(&self, v: &View) {
        if self.shown {
            NSApplication::sharedApplication(self.mtm).setMainMenu(Some(&input::menu(v)))
        }
        if !self.starting.get() {
            let mut windows = self.windows.borrow_mut();
            if let Some(i) = windows.iter().position(|w| std::ptr::eq(&*w.view, v)) {
                windows[..=i].rotate_right(1)
            }
        }
    }
    fn reveal(&self, v: &View) {
        if self.shown
            && let Some(w) = v.window()
        {
            self.front(v);
            w.deminiaturize(None);
            w.makeKeyAndOrderFront(None);
        }
    }
    fn remember(&self, id: RepoId, p: &Path) {
        let mut l = self.layout.borrow_mut();
        l.recent.retain(|r| r.0 != id.0);
        l.recent.insert(
            0,
            (
                id.0,
                p.as_os_str().as_bytes().to_vec(),
                std::time::UNIX_EPOCH
                    .elapsed()
                    .unwrap_or_default()
                    .as_secs(),
            ),
        );
        l.recent.truncate(10);
        if !self.starting.get() {
            self.writer.save(l.clone(), false)
        }
    }
    fn create(
        self: &Rc<Self>,
        repo: Option<(RepoId, PathBuf)>,
        saved: Option<&Window>,
        doc: Option<NodeId>,
    ) -> Result<(), &'static str> {
        let shown = self.shown;
        let mtm = self.mtm;
        let app = NSApplication::sharedApplication(mtm);
        let id = self.next.get();
        self.next.set(id + 1);
        let (mut shell, client, drained) = if let Some((repo, p)) = &repo {
            let (client, rx) = self
                .network
                .borrow()
                .as_ref()
                .unwrap()
                .start(*repo, p.clone())?;
            let front = doc.or_else(|| saved?.front.map(NodeId));
            let mut shell = self
                .fonts
                .repository(
                    client.clone(),
                    BranchId::MAIN,
                    front,
                    language(shown),
                    compare,
                )
                .map_err(|_| {
                    client.shutdown();
                    "Cannot open document."
                })?;
            if let Some(saved) = saved {
                shell.restore_workspace(&saved.workspace())
            }
            (shell, Some(client), Some(rx))
        } else {
            let mut shell = self.fonts.start_page(language(shown), compare);
            shell.welcome(
                self.layout
                    .borrow()
                    .recent
                    .iter()
                    .map(|(id, p, _)| (layout::path(p), *id))
                    .collect(),
                saved.is_some(),
            );
            (shell, None, None)
        };
        shell.image_addresses(web::address);
        let size = NSSize::new(960., 640.);
        let frame = NSRect::new(NSPoint::new(0., 0.), size);
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::FullSizeContentView;
        // SAFETY: main thread, valid buffered backing, ownership held by
        // Application alone across close. Initialize superclass exactly once.
        let (window, view) = unsafe {
            let w = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                style,
                NSBackingStoreType::Buffered,
                true,
            );
            w.setReleasedWhenClosed(false);
            let this = View::alloc(mtm).set_ivars(RefCell::new(None));
            let v: Retained<View> = msg_send![super(this),initWithFrame:frame];
            (w, v)
        };
        window.setTitle(&NSString::from_str("Deve"));
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitlebarAppearsTransparent(true);
        window.setContentMinSize(NSSize::new(640., 400.));
        window.setContentView(Some(&view));
        view.setWantsLayer(true);
        // SAFETY: immutable system pasteboard type.
        view.registerForDraggedTypes(&NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]));

        view.ivars().replace(Some(State {
            ax: access::Access::new(&view),
            shell,
            #[cfg(feature = "trace")]
            recorder: trace::Recorder::default(),
            bindings: vec![],
            #[cfg(feature = "testkit")]
            notifications: (0, 0),
            #[cfg(feature = "testkit")]
            opened: vec![],
            #[cfg(feature = "testkit")]
            before_write: None,
            board: self.board.clone(),
            fonts: self.faces.clone(),
            events: Events::new(&view),
            surfaces: std::array::from_fn(|_| Surfaces::new()),
            clock: self.clock.clone(),
            shown,
            visible: false,
            appearance: (false, false),
            scale: 1.,
            quitting: false,
            done: false,
            #[cfg(feature = "testkit")]
            calls: 0,
            desktop: Rc::downgrade(self),
            id,
            client,
            drained,
            restart: None,
        }));
        let target = view.ivars().borrow().as_ref().unwrap().shell.target();
        view.install(target, shown);
        self.windows.borrow_mut().push(Native {
            id,
            repo,
            window: window.clone(),
            view: view.clone(),
        });
        window.setDelegate(Some(ProtocolObject::from_ref(&*view)));
        app.setDelegate(Some(ProtocolObject::from_ref(&*view)));

        if shown {
            window.setAcceptsMouseMovedEvents(true);
            // SAFETY: the main-thread observer takes one notification and is removed on drop.
            unsafe {
                NSWorkspace::sharedWorkspace()
                    .notificationCenter()
                    .addObserver_selector_name_object(
                        &view,
                        sel!(deveWake:),
                        Some(NSWorkspaceDidWakeNotification),
                        None,
                    );
                NSWorkspace::sharedWorkspace()
                    .notificationCenter()
                    .addObserver_selector_name_object(
                        &view,
                        sel!(deveContrast:),
                        Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
                        None,
                    );
            }
            view.appearance_changed();
            window.center();
            if let Some(w) = saved {
                let [x, y, width, height] = w.frame;
                let r = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
                if NSScreen::screens(mtm).iter().any(|screen| {
                    let f = screen.visibleFrame();
                    x + width > f.origin.x + 80.
                        && x < f.origin.x + f.size.width - 80.
                        && y + height > f.origin.y + 40.
                        && y + height <= f.origin.y + f.size.height + 1.
                }) {
                    window.setFrame_display(r, false)
                }
            }
            self.reveal(&view);
            window.makeFirstResponder(Some(&view));
            if saved.is_some_and(|w| w.mini) {
                window.miniaturize(None)
            }
            view.changed();
        }
        self.scan(&view, Some(deve_shell::Scan::Refresh));
        view.drive(None);

        Ok(())
    }
    fn snapshot(&self, flush: bool) {
        if self.starting.get() || self.quitting.get() {
            return;
        }
        let mut windows = vec![];
        for w in self.live() {
            let Some((repo, p)) = w.repo else { continue };
            let r = w.window.frame();
            let mut state = w.view.ivars().borrow_mut();
            let s = state.as_mut().unwrap();
            if s.done || s.quitting {
                return;
            }
            windows.push(Window::new(
                repo.0,
                &p,
                [r.origin.x, r.origin.y, r.size.width, r.size.height],
                w.window.isMiniaturized(),
                s.shell.workspace(),
            ));
        }
        let mut l = self.layout.borrow_mut();
        if flush || l.windows != windows {
            l.windows = windows;
            self.writer.save(l.clone(), flush)
        }
    }
    pub fn schedule(&self, id: u64, v: &View, now: u64, next: Option<u64>) {
        let mut due = self.due.borrow_mut();
        if let Some(t) = next {
            due.insert(id, t);
        } else {
            due.remove(&id);
        }
        let mut timer = self.timer.borrow_mut();
        let e = timer.get_or_insert_with(|| Events::new(v));
        e.schedule(v, now, due.values().copied().min())
    }
    #[cfg(feature = "testkit")]
    pub fn deadline(&self) -> Option<u64> {
        self.timer.borrow().as_ref()?.deadline()
    }
    pub fn tick(&self) {
        let now = (self.clock)();
        for w in self.live() {
            if self.due.borrow().get(&w.id).is_some_and(|t| *t <= now) {
                w.view.drive(None)
            }
        }
    }
    pub fn terminating(&self) -> NSApplicationTerminateReply {
        let windows = self.live();
        if windows.iter().all(|w| {
            w.view
                .ivars()
                .borrow()
                .as_ref()
                .is_none_or(|s| s.done && s.restart.is_none())
        }) {
            NSApplicationTerminateReply::TerminateNow
        } else if let Some(busy) = windows.iter().find(|w| {
            w.view
                .ivars()
                .borrow()
                .as_ref()
                .is_some_and(|s| s.restart.is_some() || s.quitting)
        }) {
            busy.view
                .ivars()
                .borrow_mut()
                .as_mut()
                .unwrap()
                .shell
                .logout_refused();
            busy.view.setNeedsDisplay(true);
            NSApplicationTerminateReply::TerminateCancel
        } else {
            self.request(&windows[0].view, true);
            NSApplicationTerminateReply::TerminateLater
        }
    }
    pub fn request(&self, v: &View, all: bool) {
        if self.quitting.get() {
            return;
        }
        let windows = self.live();
        self.snapshot(all || windows.len() == 1);
        self.quitting.set(all);
        self.voting.set(all);
        let now = (self.clock)();
        for w in windows {
            if !all && !std::ptr::eq(&*w.view, v) {
                continue;
            }
            let mut state = w.view.ivars().borrow_mut();
            let s = state.as_mut().unwrap();
            s.quitting = true;
            if all {
                s.shell.prepare_quit(now)
            } else {
                s.shell.handle(now, Event::Close)
            }
            #[cfg(feature = "trace")]
            s.recorder.action(&s.shell, "quit");
            s.events.waker.wake_by_ref();
        }
    }
    fn remove(&self, id: u64) {
        self.timer.borrow_mut().take();
        self.due.borrow_mut().remove(&id);
        let mut windows = self.windows.borrow_mut();
        let Some(i) = windows.iter().position(|w| w.id == id) else {
            return;
        };
        let old = windows.remove(i);
        drop(windows);
        let (_, next) = self.first();
        NSApplication::sharedApplication(self.mtm)
            .setDelegate(Some(ProtocolObject::from_ref(&*next)));
        old.detach();
        self.reveal(&next);
        self.scan(&next, Some(deve_shell::Scan::Refresh));
        next.drive(None);
    }
    pub fn restarting(&self, v: &View) -> bool {
        let mut state = v.ivars().borrow_mut();
        let Some(s) = state.as_mut() else { return true };
        if !s.done || s.restart.is_none() {
            return false;
        }
        let Some(rx) = s.drained.as_mut() else {
            return true;
        };
        if !drained(rx, &s.events.waker) {
            return true;
        }
        let w = s.restart.take().unwrap();
        let Some((id, path)) = self
            .live()
            .into_iter()
            .find(|n| n.id == s.id)
            .and_then(|n| n.repo)
        else {
            return true;
        };
        let l = s.shell.language();
        let next = self
            .network
            .borrow()
            .as_ref()
            .unwrap()
            .start(id, path)
            .ok()
            .and_then(|(c, rx)| {
                let mut shell = self
                    .fonts
                    .repository(c.clone(), BranchId::MAIN, w.front.map(NodeId), l, compare)
                    .inspect_err(|_| c.shutdown())
                    .ok()?;
                shell.restore_workspace(&w);
                Some((shell, c, rx))
            });
        if let Some((shell, c, rx)) = next {
            s.shell = shell;
            s.client = Some(c);
            s.drained = Some(rx)
        } else {
            s.shell = self.fonts.start_page(l, compare);
            s.shell.welcome(vec![], true)
        }
        s.shell.image_addresses(web::address);
        let (dark, high) = s.appearance;
        s.shell
            .handle((self.clock)(), Event::Appearance(dark, high));
        s.done = false;
        s.quitting = false;
        drop(state);
        let size = v.bounds().size;
        let scale = v.ivars().borrow().as_ref().unwrap().scale;
        v.drive(Some(Event::Resize(
            size.width as f32,
            size.height as f32,
            scale as f32,
        )));
        true
    }
    fn scan(&self, v: &View, job: Option<deve_shell::Scan>) {
        let waker = v.ivars().borrow().as_ref().unwrap().events.waker.clone();
        let result = self
            .reader
            .borrow_mut()
            .as_mut()
            .and_then(|r| r.drive(job, waker));
        if let Some(data) = result {
            for w in self.live() {
                let mut state = w.view.ivars().borrow_mut();
                if let Some(s) = state.as_mut()
                    && !s.done
                {
                    s.shell.inventory(w.repo.map(|r| r.0), data.clone());
                    if s.visible && s.shell.marked() {
                        w.view.setNeedsDisplay(true)
                    }
                }
            }
        }
    }
    pub fn after(self: &Rc<Self>, v: &View, decision: Option<Effect>, closing: bool) {
        let Some(id) = v.ivars().borrow().as_ref().map(|s| s.id) else {
            return;
        };
        let app = NSApplication::sharedApplication(self.mtm);
        let windows = self.live();
        let job = v.ivars().borrow_mut().as_mut().unwrap().shell.scan();
        self.scan(v, job);
        let stay = decision == Some(Effect::Stay);
        let voting = self.voting.get();
        if self.voting.get()
            && (stay
                || windows
                    .iter()
                    .all(|w| w.view.ivars().borrow().as_ref().unwrap().shell.prepared()))
        {
            self.voting.set(false);
            for w in &windows {
                let mut state = w.view.ivars().borrow_mut();
                let s = state.as_mut().unwrap();
                s.shell.resolve_quit(!stay);
                s.quitting = !stay;
                s.events.waker.wake_by_ref()
            }
        }
        if stay {
            // A sibling may have finished its final write before this refusal.
            // Restore its view only after that driver has released its files.
            if self.quitting.get() && !voting {
                for other in &windows {
                    if other.id == id {
                        continue;
                    }
                    let mut state = other.view.ivars().borrow_mut();
                    let s = state.as_mut().unwrap();
                    if let Some((repo, _)) = &other.repo {
                        if let Some(saved) = self
                            .layout
                            .borrow()
                            .windows
                            .iter()
                            .find(|w| w.repo == repo.0)
                        {
                            s.restart = Some(saved.workspace());
                            if s.done {
                                s.client.take();
                            }
                            s.events.waker.wake_by_ref();
                        }
                    } else {
                        s.shell.resolve_quit(false);
                        s.done = false;
                        s.quitting = false;
                    }
                }
            }
            if self.shown
                && let Some(w) = v.window()
            {
                after_close(
                    &Effect::Stay,
                    || w.deminiaturize(None),
                    || w.makeKeyAndOrderFront(None),
                )
            }
            if self.quitting.replace(false) && self.shown {
                app.replyToApplicationShouldTerminate(false)
            }
            return;
        }
        if decision == Some(Effect::Quit) {
            if v.ivars().borrow().as_ref().unwrap().shell.waived_write() {
                self.waived.set(true)
            }
            if self.quitting.get() {
                if self.shown
                    && windows
                        .iter()
                        .all(|w| w.view.ivars().borrow().as_ref().unwrap().done)
                {
                    app.replyToApplicationShouldTerminate(true)
                }
            } else if windows.len() > 1 {
                self.remove(id);
                self.snapshot(true)
            } else if self.shown {
                app.terminate(None)
            }
            return;
        }
        if closing || self.quitting.get() {
            return;
        }
        let action = v
            .ivars()
            .borrow_mut()
            .as_mut()
            .unwrap()
            .shell
            .desktop_action();
        match action {
            Some(DesktopAction::Restart) => {
                let mut state = v.ivars().borrow_mut();
                let s = state.as_mut().unwrap();
                s.restart = Some(s.shell.workspace());
                s.quitting = true;
                s.shell.handle((self.clock)(), Event::Close);
                s.events.waker.wake_by_ref()
            }
            Some(DesktopAction::Reveal(path)) if self.shown => {
                if let Some(url) = NSURL::from_file_path(path) {
                    NSWorkspace::sharedWorkspace()
                        .activateFileViewerSelectingURLs(&NSArray::from_slice(&[&*url]))
                }
            }
            Some(DesktopAction::Start) => {
                if let Some(start) = windows.iter().find(|w| w.repo.is_none()) {
                    self.reveal(&start.view)
                } else {
                    let _ = self.create(None, None, None);
                }
            }
            Some(DesktopAction::Quit) if self.shown => app.terminate(None),
            Some(DesktopAction::Quit) => self.request(v, true),
            Some(DesktopAction::Close) => self.request(v, false),
            Some(DesktopAction::Folder) if self.shown => {
                let panel = NSOpenPanel::openPanel(self.mtm);
                panel.setCanChooseDirectories(true);
                panel.setCanChooseFiles(false);
                if panel.runModal() == 1
                    && let Some(p) = panel.URL().and_then(|url| url.to_file_path())
                    && !self.quitting.get()
                    && v.ivars()
                        .borrow()
                        .as_ref()
                        .is_some_and(|s| !s.done && !s.quitting)
                {
                    self.choose(v, id, p, None)
                }
            }
            Some(DesktopAction::Recent(p, repo)) => self.choose(v, id, p, Some(RepoId(repo))),
            _ => {}
        }
        self.snapshot(false)
    }
    pub(super) fn folder(self: &Rc<Self>, v: &View, path: PathBuf) -> bool {
        let Some(id) = v
            .ivars()
            .borrow()
            .as_ref()
            .filter(|s| !s.done && !s.quitting)
            .map(|s| s.id)
        else {
            return false;
        };
        if self.quitting.get() || !path.is_dir() {
            return false;
        }
        self.choose(v, id, path, None);
        self.snapshot(false);
        true
    }
    fn choose(self: &Rc<Self>, v: &View, id: u64, p: PathBuf, expected: Option<RepoId>) {
        let found = self.network.borrow().as_ref().unwrap().identify(&p);
        let mut conflict = None;
        if let Ok((repo, path)) = found
            && expected.is_none_or(|r| r == repo)
        {
            let existing = self
                .live()
                .into_iter()
                .find(|w| w.repo.as_ref().is_some_and(|r| r.0 == repo));
            let ok = if let Some(w) = existing {
                if w.repo.as_ref().unwrap().1 == path {
                    self.reveal(&w.view);
                    true
                } else {
                    conflict = w.repo.map(|r| r.1);
                    false
                }
            } else {
                self.create(Some((repo, path.clone())), None, None).is_ok()
            };
            if ok {
                self.remember(repo, &path);
                // A live repository must go through the normal leave gate.
                if self.live().iter().any(|w| w.id == id && w.repo.is_none()) {
                    self.remove(id);
                }
                return;
            }
        }
        v.ivars()
            .borrow_mut()
            .as_mut()
            .unwrap()
            .shell
            .folder_error(conflict.as_deref());
        v.setNeedsDisplay(true)
    }
    #[cfg(feature = "testkit")]
    pub fn inventoried(&self) -> bool {
        self.reader.borrow().as_ref().unwrap().idle()
            && self.live().iter().all(|w| {
                w.view
                    .ivars()
                    .borrow()
                    .as_ref()
                    .unwrap()
                    .shell
                    .tree_loaded()
            })
    }
    #[cfg(feature = "testkit")]
    pub fn progress(&self) -> Vec<(usize, bool)> {
        self.live()
            .into_iter()
            .map(|w| {
                let state = w.view.ivars().borrow();
                let s = state.as_ref().unwrap();
                assert!(!s.shown);
                (s.calls, s.done)
            })
            .collect()
    }
    pub fn stop(&self) {
        self.timer.borrow_mut().take();
        for w in self.windows.take() {
            w.detach()
        }
        if let Some(reader) = self.reader.borrow_mut().take() {
            reader.end()
        }
        if let Some(n) = self.network.borrow_mut().take() {
            n.finish(self.waived.get())
        }
    }
}

fn drained(rx: &mut tokio::sync::oneshot::Receiver<()>, wake: &std::task::Waker) -> bool {
    std::pin::Pin::new(rx)
        .poll(&mut Context::from_waker(wake))
        .is_ready()
}

#[test]
fn drain_before_replacement() {
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    let w = std::task::Waker::noop();
    assert!(!drained(&mut rx, w));
    tx.send(()).unwrap();
    assert!(drained(&mut rx, w));
}
