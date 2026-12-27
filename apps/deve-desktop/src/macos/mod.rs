//! AppKit owns the event loop. No callbacks reach the connection thread.
mod fonts;
mod surface;
mod wake;
use crate::{Options, connector::Connection};
use deve_shell::{Effect, Event, Shell, TreeUpdate};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{NSObjectProtocol, ProtocolObject},
    sel,
};
use objc2_app_kit::*;
use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};
use objc2_foundation::*;
use std::{
    cell::RefCell, ffi::CString, os::unix::ffi::OsStrExt, path::Path, ptr::NonNull, task::Context,
    thread::JoinHandle, time::Duration,
};
use surface::Surfaces;
use wake::Events;

pub(super) fn exclude(path: &Path) -> Result<(), ()> {
    let mut bytes = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| ())?
        .into_bytes_with_nul();
    // SAFETY: NSURL copies the terminated native path. The resource key
    // takes an NSNumber boolean. No file name is converted through Unicode.
    unsafe {
        let url = NSURL::fileURLWithFileSystemRepresentation_isDirectory_relativeToURL(
            NonNull::new(bytes.as_mut_ptr().cast()).unwrap(),
            true,
            None,
        );
        url.setResourceValue_forKey_error(
            Some(&NSNumber::numberWithBool(true)),
            NSURLIsExcludedFromBackupKey,
        )
        .map_err(|_| ())
    }
}

struct State {
    shell: Shell,
    fonts: fonts::Faces,
    events: Events,
    surfaces: [Surfaces; 4],
    clock: Box<dyn Fn() -> u64>,
    shown: bool,
    visible: bool,
    size: NSSize,
    scale: f64,
    quitting: bool,
    done: bool,
    calls: usize,
    worker: Option<JoinHandle<()>>,
}
impl State {
    fn schedule(&mut self, view: &View, now: u64) {
        let next = self
            .shell
            .next_wake()
            .into_iter()
            .chain(self.surfaces.iter().filter_map(|s| s.retry))
            .min();
        self.events.schedule(view, now, next);
    }
}

define_class!(
    // SAFETY: NSView subclass with main-thread ivars and no custom dealloc.
    #[unsafe(super(NSView))]
    #[thread_kind=MainThreadOnly]
    #[ivars=RefCell<Option<State>>]
    struct View;

    // SAFETY: inherited NSObject implementation.
    unsafe impl NSObjectProtocol for View {}
    impl View {
        #[unsafe(method(isFlipped))]
        fn flipped(&self)->bool{true}
        #[unsafe(method(wantsUpdateLayer))]
        fn wants_layer_update(&self)->bool{true}
        #[unsafe(method(updateLayer))]
        fn update(&self){self.display_panel();}
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self)->bool{true}
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self,event:&NSEvent){
            let point=self.convertPoint_fromView(event.locationInWindow(),None);
            if point.y<38. && let Some(window)=self.window(){
                if event.clickCount()==1{window.performWindowDragWithEvent(event);}
                else{
                    // SAFETY: pass the original mouse-down to the inherited
                    // responder for the system title bar double-click action.
                    unsafe{let _:()=msg_send![super(self),mouseDown:event];}
                }
            }
        }
        #[unsafe(method(scrollWheel:))]
        fn wheel(&self,event:&NSEvent){
            let unit=if event.hasPreciseScrollingDeltas(){1.}else{26.};
            self.drive(Some(Event::Scroll((-unit*event.scrollingDeltaX()) as f32,(-unit*event.scrollingDeltaY()) as f32)));
        }
    }
    // SAFETY: AppKit invokes these delegate selectors on the main thread.
    unsafe impl NSWindowDelegate for View {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self,_:&NSWindow)->bool{self.request(false);false}
        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self,_:&NSNotification){self.changed();}
        #[unsafe(method(windowDidChangeBackingProperties:))]
        fn window_did_change_backing_properties(&self,_:&NSNotification){self.changed();}
        #[unsafe(method(windowDidChangeOcclusionState:))]
        fn window_did_change_occlusion_state(&self,_:&NSNotification){self.changed();}
        #[unsafe(method(windowDidMiniaturize:))]
        fn window_did_miniaturize(&self,_:&NSNotification){self.changed();}
        #[unsafe(method(windowDidDeminiaturize:))]
        fn window_did_deminiaturize(&self,_:&NSNotification){self.changed();}
    }
    // SAFETY: the app retains the delegate until termination has settled.
    unsafe impl NSApplicationDelegate for View {
        #[unsafe(method(applicationShouldTerminate:))]
        fn application_should_terminate(&self,_:&NSApplication)->NSApplicationTerminateReply{
            if self.ivars().borrow().as_ref().is_none_or(|s|s.done){return NSApplicationTerminateReply::TerminateNow;}
            self.request(true);
            NSApplicationTerminateReply::TerminateLater
        }
    }
);

impl View {
    fn request(&self, quit: bool) {
        if let Some(s) = self.ivars().borrow_mut().as_mut() {
            s.quitting |= quit;
            s.shell.handle((s.clock)(), Event::Close);
            // Answer the delegate before a synchronous close can complete.
            s.events.waker.wake_by_ref();
        }
    }
    fn changed(&self) {
        if !self.ivars().borrow().as_ref().is_some_and(|s| s.shown) {
            return;
        }
        if let Some(w) = self.window() {
            self.visibility(
                w.isVisible() && !w.isMiniaturized(),
                w.occlusionState().contains(NSWindowOcclusionState::Visible),
                w.backingScaleFactor(),
            );
        }
    }
    fn visibility(&self, visible: bool, front: bool, scale: f64) {
        if !scale.is_finite() || scale <= 0. || scale > 16. {
            return;
        }
        let size = self.bounds().size;
        let visible = visible && front && size.width >= 640. && size.height >= 400.;
        {
            let mut state = self.ivars().borrow_mut();
            let Some(s) = state.as_mut() else { return };
            s.visible = visible;
            if !visible {
                for layer in &mut s.surfaces {
                    layer.hide();
                }
            }
            s.size = size;
            s.scale = scale;
        }
        self.drive(Some(Event::Resize(
            size.width as f32,
            size.height as f32,
            scale as f32,
        )));
    }
    fn drive(&self, event: Option<Event>) {
        let (redraw, quit, decision, shown) = {
            let mut state = self.ivars().borrow_mut();
            let Some(s) = state.as_mut() else { return };
            if s.done {
                return;
            }
            s.calls += 1;
            let now = (s.clock)();
            if let Some(event) = event {
                s.shell.handle(now, event);
            }
            let result = s.shell.poll(now, &mut Context::from_waker(&s.events.waker));
            for layer in &mut s.surfaces {
                if s.shell.idle() {
                    layer.back = None;
                }
                layer.retry.take_if(|due| *due <= now);
            }
            s.schedule(self, now);
            let quit = s.quitting;
            s.done = result == Some(Effect::Quit);
            if s.done
                && let Some(worker) = s.worker.take()
            {
                let _ = worker.join();
            }
            if result.is_some() {
                s.quitting = false;
            }
            (
                s.visible && s.shell.marked() && s.surfaces.iter().all(|l| l.retry.is_none()),
                quit,
                result,
                s.shown,
            )
        };
        if redraw {
            self.setNeedsDisplay(true);
        }
        if shown && let Some(effect) = decision {
            let app = NSApplication::sharedApplication(self.mtm());
            if quit {
                app.replyToApplicationShouldTerminate(effect == Effect::Quit);
            } else if effect == Effect::Quit {
                app.terminate(None);
            }
        }
    }
    fn display_panel(&self) {
        let Some(layer) = self.layer() else { return };
        let mut state = self.ivars().borrow_mut();
        let Some(s) = state.as_mut() else { return };
        if !s.visible || s.done || !s.shell.marked() {
            return;
        }
        s.calls += 1;
        let now = (s.clock)();
        s.fonts.resolve(&mut s.shell);
        // Never-shown windows have no display whose refresh rate we can use.
        let hz = if s.shown {
            self.window()
                .and_then(|w| w.screen())
                .map(|screen| screen.maximumFramesPerSecond())
                .filter(|n| *n > 0)
                .unwrap_or(60)
        } else {
            60
        };
        let retry_at = now.saturating_add(1000u64.div_ceil(hz as u64));
        for (i, surface) in s.surfaces.iter_mut().enumerate() {
            let id = s.shell.panels()[i].id;
            surface.show(&layer, &mut s.shell, id, s.scale, retry_at);
        }
        s.schedule(self, now);
    }
}

fn menu(app: &NSApplication, mtm: MainThreadMarker) {
    let bar = NSMenu::new(mtm);
    let item = NSMenuItem::new(mtm);
    let menu = NSMenu::new(mtm);
    // SAFETY: standard one-sender actions resolved through the responder chain.
    unsafe {
        menu.addItemWithTitle_action_keyEquivalent(
            &NSString::from_str("Close"),
            Some(sel!(performClose:)),
            &NSString::from_str("w"),
        );
        menu.addItemWithTitle_action_keyEquivalent(
            &NSString::from_str("Quit Deve"),
            Some(sel!(terminate:)),
            &NSString::from_str("q"),
        );
    }
    item.setSubmenu(Some(&menu));
    bar.addItem(&item);
    app.setMainMenu(Some(&bar));
}

/// The only window and its connection. Create and drop on the main thread.
pub struct Application {
    app: Retained<NSApplication>,
    window: Retained<NSWindow>,
    view: Retained<View>,
    client: deve_client::Client,
}

impl Application {
    /// A hidden application is prohibited from activation and never ordered in.
    pub fn new(
        options: Options,
        shown: bool,
        clock: impl Fn() -> u64 + 'static,
    ) -> Result<Self, &'static str> {
        let connection = Connection::prepare(options)?;
        let mtm = MainThreadMarker::new().ok_or("The desktop requires the main thread.")?;
        let app = NSApplication::sharedApplication(mtm);
        let policy = if shown {
            NSApplicationActivationPolicy::Regular
        } else {
            NSApplicationActivationPolicy::Prohibited
        };
        app.setActivationPolicy(policy);
        if app.activationPolicy() != policy {
            return Err("Cannot set activation policy.");
        }
        let client = connection.client.clone();
        let fonts = fonts::Faces::system();
        let shell = Shell::new(client.clone(), connection.address, fonts.files())
            .map_err(|_| "Cannot open document.")?;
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
        let worker = connection.start()?;
        view.ivars().replace(Some(State {
            shell,
            fonts,
            events: Events::new(&view),
            surfaces: std::array::from_fn(|_| Surfaces::new()),
            clock: Box::new(clock),
            shown,
            visible: false,
            size,
            scale: 1.,
            quitting: false,
            done: false,
            calls: 0,
            worker: Some(worker),
        }));
        window.setDelegate(Some(ProtocolObject::from_ref(&*view)));
        app.setDelegate(Some(ProtocolObject::from_ref(&*view)));
        if shown {
            menu(&app, mtm);
            window.center();
            window.makeKeyAndOrderFront(None);
            window.makeFirstResponder(Some(&view));
            view.changed();
        }
        view.drive(None);
        Ok(Self {
            app,
            window,
            view,
            client,
        })
    }

    /// Enter AppKit for a visible session only.
    pub fn run(&self) {
        assert!(self.view.ivars().borrow().as_ref().unwrap().shown);
        self.app.run();
    }
    /// Drive the same visibility transition as the delegate without showing the window.
    pub fn visibility(&self, visible: bool, front: bool, scale: f64) {
        self.view.visibility(visible, front, scale);
    }
    /// As updateLayer, without requiring a visible window.
    pub fn display(&self) {
        self.view.display_panel();
    }
    /// Run one bounded iteration. No events are posted.
    pub fn turn(&self, duration: Duration) {
        objc2::rc::autoreleasepool(|_| {
            // SAFETY: immutable system mode, main thread by construction.
            CFRunLoop::run_in_mode(
                unsafe { kCFRunLoopDefaultMode },
                duration.as_secs_f64(),
                true,
            );
        });
    }
    /// Advance an injected clock to a deadline.
    pub fn tick(&self) {
        self.view.drive(Some(Event::Wake));
    }
    /// Ask the delegate to close.
    pub fn close(&self) {
        NSWindowDelegate::windowShouldClose(&*self.view, &self.window);
    }
    /// Current accessibility tree, before the system adapter.
    pub fn tree(&self) -> TreeUpdate {
        self.view
            .ivars()
            .borrow_mut()
            .as_mut()
            .unwrap()
            .shell
            .accessibility()
    }
    /// Is the disk finished?
    pub fn done(&self) -> bool {
        self.view.ivars().borrow().as_ref().unwrap().done
    }
    /// Number of surfaces, deadline and application callback count.
    pub fn activity(&self) -> (usize, Option<u64>, usize) {
        let state = self.view.ivars().borrow();
        let s = state.as_ref().unwrap();
        (
            usize::from(s.surfaces[0].front.is_some()) + usize::from(s.surfaces[0].back.is_some()),
            s.events.deadline(),
            s.calls,
        )
    }
    /// Check the view coordinate system used by the presentation.
    pub fn flipped(&self) -> bool {
        self.view.isFlipped()
    }
    /// Count displayed body glyphs.
    pub fn glyphs(&self) -> usize {
        self.view
            .ivars()
            .borrow_mut()
            .as_mut()
            .unwrap()
            .shell
            .glyphs()
    }
    /// Keep both buffers in use while exercising a delayed presentation.
    pub fn hold_surfaces(&self) -> impl Drop + use<> {
        struct Held(Vec<objc2_core_foundation::CFRetained<objc2_io_surface::IOSurfaceRef>>);
        impl Drop for Held {
            fn drop(&mut self) {
                for buffer in &self.0 {
                    buffer.decrement_use_count();
                }
            }
        }
        let state = self.view.ivars().borrow();
        let s = &state.as_ref().unwrap().surfaces;
        let held = Held(
            s.iter()
                .flat_map(|l| l.front.iter().chain(&l.back))
                .cloned()
                .collect(),
        );
        for buffer in &held.0 {
            buffer.increment_use_count();
        }
        held
    }
    /// Snapshot of the last status panel.
    pub fn status_pixels(&self) -> Option<Vec<u8>> {
        self.view.ivars().borrow().as_ref()?.surfaces[2].sample()
    }
    /// Snapshot of the last body presentation, including padding.
    pub fn pixels(&self) -> Option<Vec<u8>> {
        self.view.ivars().borrow().as_ref().unwrap().surfaces[0].sample()
    }
}
impl Drop for Application {
    fn drop(&mut self) {
        self.window.setDelegate(None);
        self.app.setDelegate(None);
        let worker = self.view.ivars().take().and_then(|s| s.worker);
        self.client.shutdown();
        if let Some(worker) = worker {
            let _ = worker.join();
        }
    }
}
