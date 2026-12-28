//! AppKit owns the event loop. No callbacks reach the connection thread.
mod client;
mod fonts;
mod input;
#[cfg(any(feature = "trace", feature = "testkit"))]
mod trace;
use deve_shell::{Call, Lang, Locale, Platform};
fn after_close(result: &Effect, restore: impl FnOnce(), front: impl FnOnce()) {
    if *result == Effect::Stay {
        restore();
        front();
    }
}
fn join_worker(waived: bool, finished: bool) -> bool {
    !waived || finished
}
#[test]
fn stay_restores_and_waiver_never_blocks() {
    let order = std::cell::RefCell::new(String::new());
    for e in [Effect::Stay, Effect::Quit] {
        after_close(
            &e,
            || order.borrow_mut().push('r'),
            || order.borrow_mut().push('f'),
        );
    }
    assert_eq!(*order.borrow(), "rf");
    assert!(!join_worker(true, false));
    assert!(join_worker(false, false));
}
fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    NSString::from_str(a)
        .localizedStandardCompare(&NSString::from_str(b))
        .into()
}
fn language(shown: bool) -> Lang {
    let locale = if shown {
        let names: Vec<_> = NSLocale::preferredLanguages()
            .iter()
            .map(|n| n.to_string())
            .collect();
        Locale::choose(None, &names.iter().map(String::as_str).collect::<Vec<_>>())
    } else {
        Locale::En
    };
    Lang {
        locale,
        platform: Platform::Macos,
    }
}
use deve_shell::{MENU, MenuAction};
use input::{missing, plain};
mod surface;
mod wake;
use crate::{Options, connector::Connection};
#[cfg(feature = "testkit")]
use deve_shell::TreeUpdate;
use deve_shell::{Effect, Event, Shell};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel},
    sel,
};
use objc2_app_kit::*;
#[cfg(feature = "testkit")]
use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};
use objc2_foundation::*;
use std::{
    cell::RefCell, ffi::CString, os::unix::ffi::OsStrExt, path::Path, ptr::NonNull, task::Context,
    thread::JoinHandle,
};
use surface::Surfaces;
use wake::Events;

fn open_url(raw: &str, launch: impl FnOnce(&NSURL) -> bool) -> bool {
    if raw.contains('\\') || deve_shell::printable(raw) != raw {
        return false;
    }
    let Some(url) = NSURL::URLWithString(&NSString::from_str(raw)) else {
        return false;
    };
    let Some(s) = url.scheme() else { return false };
    matches!(
        s.to_string().to_ascii_lowercase().as_str(),
        "http" | "https" | "mailto"
    ) && launch(&url)
}
#[test]
fn check_native_scheme() {
    for address in [
        "file:///tmp/n",
        "javascript:void(0)",
        "//host",
        "https://a\\b",
        "http://x\u{202e}",
        "data:text/plain,x",
    ] {
        assert!(!open_url(address, |_| panic!(
            "unexpected dispatch {address}"
        )))
    }
    for address in [
        "Https://example.org",
        "http://example.org",
        "mailto:a@example.org",
    ] {
        assert!(open_url(address, |_| true));
        assert!(!open_url(address, |_| false));
    }
}
fn directory_url(path: &Path) -> Result<Retained<NSURL>, ()> {
    let mut bytes = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| ())?
        .into_bytes_with_nul();
    // SAFETY: NSURL copies the terminated native path. The resource key
    // takes an NSNumber boolean. No file name is converted through Unicode.
    unsafe {
        Ok(
            NSURL::fileURLWithFileSystemRepresentation_isDirectory_relativeToURL(
                NonNull::new(bytes.as_mut_ptr().cast()).unwrap(),
                true,
                None,
            ),
        )
    }
}

pub(super) fn exclude(path: &Path) -> Result<(), ()> {
    // SAFETY: the resource key takes an NSNumber boolean.
    unsafe {
        directory_url(path)?
            .setResourceValue_forKey_error(
                Some(&NSNumber::numberWithBool(true)),
                NSURLIsExcludedFromBackupKey,
            )
            .map_err(|_| ())
    }
}

struct State {
    shell: Shell,
    #[cfg(feature = "trace")]
    recorder: trace::Recorder,
    bindings: Vec<client::Binding>,
    #[cfg(feature = "testkit")]
    notifications: (usize, usize),
    board: Retained<NSPasteboard>,
    #[cfg(feature = "testkit")]
    opened: Vec<String>,
    #[cfg(feature = "testkit")]
    before_write: Option<Box<dyn FnOnce(TreeUpdate)>>,
    fonts: fonts::Faces,
    events: Events,
    surfaces: [Surfaces; 10],
    clock: Box<dyn Fn() -> u64>,
    shown: bool,
    visible: bool,
    scale: f64,
    quitting: bool,
    done: bool,
    #[cfg(feature = "testkit")]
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
        #[unsafe(method(keyDown:))]
        fn key(&self,event:&NSEvent){
            if self.bound(event){return}
            if let Some(client) = self.client() {
                let context = self.inputContext();
                client.dispatch(Call::Key, Some((event.keyCode(), event.isARepeat())));
                if let Some(context) = context {
                    context.handleEvent(event);
                }
            }
        }
        #[unsafe(method_id(inputContext))]
        fn input_context(&self)->Option<Retained<NSTextInputContext>>{
            self.ivars().try_borrow().ok().and_then(|s|s.as_ref().and_then(|s|self.context(s.shell.target())))
        }
        #[unsafe(method(insertText:))]
        fn insert_plain(&self,string:&AnyObject){if let Some(text)=plain(string) && let Some(c)=self.client(){c.call(Call::Insert(text,None));}}
        #[unsafe(method(deveAction:))]
        fn action(&self,item:&NSMenuItem){
            if NSApplication::sharedApplication(self.mtm()).currentEvent().is_some_and(|e| e.r#type()==NSEventType::KeyDown && e.isARepeat()){return}
            let id=item.tag() as usize;
            let event=self.ivars().borrow().as_ref().and_then(|s|s.shell.menu(id));
            if let Some(event)=event{
                match MENU[id].action{
                    MenuAction::Quit=>{NSApplication::sharedApplication(self.mtm()).terminate(None);}
                    MenuAction::Close if matches!(event,Event::Close)=>self.request(false),
                    _=>self.drive(Some(event))
                }
            }
        }
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn new_appearance(&self){
            // SAFETY: forward this NSView notification to the superclass.
            unsafe{let _:()=msg_send![super(self),viewDidChangeEffectiveAppearance];}
            self.appearance_changed();
        }
        #[unsafe(method(deveContrast:))]
        fn contrast(&self,_:&NSNotification){self.appearance_changed();}
        #[unsafe(method(mouseMoved:))]
        fn moved(&self,event:&NSEvent){self.hover(event);}
        #[unsafe(method(flagsChanged:))]
        fn flags(&self,event:&NSEvent){self.hover(event);}
        #[unsafe(method(mouseDragged:))]
        fn drag(&self,event:&NSEvent){
            let p=self.convertPoint_fromView(event.locationInWindow(),None);
            self.drive(Some(Event::Drag(p.x as f32,p.y as f32)));
        }
        #[unsafe(method(mouseUp:))]
        fn up(&self,event:&NSEvent){
 let p=self.convertPoint_fromView(event.locationInWindow(),None);
 self.drive(Some(Event::LinkUp(p.x as f32,p.y as f32,event.modifierFlags().contains(NSEventModifierFlags::Command))));
 self.drive(Some(Event::Release));
}
        #[unsafe(method(rightMouseDown:))]
        fn right(&self,_:&NSEvent){self.drive(Some(Event::Release));}
        #[unsafe(method(otherMouseDown:))]
        fn other(&self,event:&NSEvent){
            if event.buttonNumber()==2{
                let p=self.convertPoint_fromView(event.locationInWindow(),None);
                self.drive(Some(Event::Middle(p.x as f32,p.y as f32)));
            }else{self.drive(Some(Event::Release))}
        }
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self,event:&NSEvent){
            let point=self.convertPoint_fromView(event.locationInWindow(),None);
            if point.y>=38.||self.ivars().borrow().as_ref().is_some_and(|s|s.shell.control_at(point.x as f32,point.y as f32)){
                if event.modifierFlags().contains(NSEventModifierFlags::Command)&&point.x<264.&&point.y>=38.&&self.ivars().borrow().as_ref().is_some_and(|s|s.shell.control_at(point.x as f32,point.y as f32)){
                    self.drive(Some(Event::CommandPress(point.x as f32,point.y as f32)));return
                }
                if event.modifierFlags().contains(NSEventModifierFlags::Command)&&point.y>=38.{
 self.drive(Some(Event::LinkDown(point.x as f32,point.y as f32,event.modifierFlags().contains(NSEventModifierFlags::Shift))));return
 }
                self.drive(Some(Event::Press(point.x as f32,point.y as f32,event.clickCount().clamp(1,3) as u8,event.modifierFlags().contains(NSEventModifierFlags::Shift))));
                return;
            }
            self.drive(Some(Event::Release));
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
            let p=self.convertPoint_fromView(event.locationInWindow(),None);
            let (x,y)=(p.x as f32,p.y as f32);
            let (dx,dy)=((-unit*event.scrollingDeltaX()) as f32,(-unit*event.scrollingDeltaY()) as f32);
            if y<38.||self.ivars().borrow().as_ref().is_some_and(|s|[7,9].iter().any(|&i|s.shell.panels()[i].frame.is_some_and(|r|x>=r.x&&x<r.x+r.width&&y>=r.y&&y<r.y+r.height))){
                self.drive(Some(Event::Wheel(x,y,if y<38.&&dx!=0.{dx}else{dy})))
            }else{self.drive(Some(Event::Scroll(dx,dy)))}
        }
    }
    // SAFETY: AppKit validates our tagged items on the main thread.
    unsafe impl NSMenuItemValidation for View{
        #[unsafe(method(validateMenuItem:))]
        fn validate(&self,item:&NSMenuItem)->bool{
            let i=item.tag() as usize;
            let validation=self.ivars().borrow().as_ref().and_then(|s|Some(((MENU.get(i)?.title)(s.shell.language()),s.shell.menu(i).is_some())));
            validation.is_some_and(|(title,enabled)|{item.setTitle(&NSString::from_str(title));enabled})
        }
    }

    // SAFETY: AppKit invokes these delegate selectors on the main thread.
    unsafe impl NSWindowDelegate for View {
        #[unsafe(method(windowDidBecomeKey:))]
        fn became_key(&self,_:&NSNotification){self.drive(Some(Event::Front(true)));}
        #[unsafe(method(windowDidResignKey:))]
        fn lost_key(&self,_:&NSNotification){self.drive(Some(Event::Front(false)));}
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
    fn hover(&self, event: &NSEvent) {
        let p = self.convertPoint_fromView(event.locationInWindow(), None);
        self.drive(Some(Event::Hover(
            p.x as f32,
            p.y as f32,
            event
                .modifierFlags()
                .contains(NSEventModifierFlags::Command),
        )));
        let hand = self
            .ivars()
            .borrow()
            .as_ref()
            .filter(|s| s.shown)
            .map(|s| s.shell.pointing());
        if let Some(hand) = hand {
            if hand {
                NSCursor::pointingHandCursor()
            } else {
                NSCursor::arrowCursor()
            }
            .set()
        }
    }
    fn appearance_changed(&self) {
        if !self
            .ivars()
            .try_borrow()
            .is_ok_and(|s| s.as_ref().is_some_and(|s| s.shown))
        {
            return;
        }
        // SAFETY: AppKit exports immutable appearance names on supported macOS.
        let (light, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
        let matched = self
            .effectiveAppearance()
            .bestMatchFromAppearancesWithNames(&NSArray::from_slice(&[light, dark]));
        let high = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldIncreaseContrast();
        self.drive(Some(Event::Appearance(
            matched.as_deref() == Some(dark),
            high,
        )));
    }
    fn bound(&self, event: &NSEvent) -> bool {
        let flags = event.modifierFlags();
        let mut chord = String::new();
        for (modifier, symbol) in [
            (NSEventModifierFlags::Control, '⌃'),
            (NSEventModifierFlags::Option, '⌥'),
            (NSEventModifierFlags::Shift, '⇧'),
            (NSEventModifierFlags::Command, '⌘'),
        ] {
            if flags.contains(modifier) {
                chord.push(symbol)
            }
        }
        let chars = event
            .charactersIgnoringModifiers()
            .map(|s| s.to_string().to_uppercase())
            .unwrap_or_default();
        chord.push_str(match event.keyCode() {
            53 => "Esc",
            48 => "⇥",
            36 | 76 => "↵",
            51 => "⌫",
            125 => "↓",
            126 => "↑",
            123 => "←",
            124 => "→",
            1 if chars.is_empty() => "S",
            _ => &chars,
        });
        let input = {
            let state = self.ivars().borrow();
            let Some(s) = state.as_ref() else {
                return false;
            };
            if s.shell.marked_text() {
                return false;
            }
            if let Some(input) = s.shell.binding(&chord, event.isARepeat()) {
                input
            } else if s.shell.navigating() {
                if chars.is_empty()
                    || flags
                        .intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control)
                {
                    return true;
                }
                Event::Insert(String::new())
            } else {
                return false;
            }
        };
        self.drive(Some(input));
        true
    }
    fn request(&self, quit: bool) {
        if let Some(s) = self.ivars().borrow_mut().as_mut() {
            s.quitting |= quit;
            s.shell.handle((s.clock)(), Event::Close);
            #[cfg(feature = "trace")]
            s.recorder.action(&s.shell, "quit");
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
            s.scale = scale;
        }
        self.drive(Some(Event::Resize(
            size.width as f32,
            size.height as f32,
            scale as f32,
        )));
    }
    fn drive(&self, event: Option<Event>) {
        self.dispatch(event, false);
    }
    fn drive_input(&self) {
        self.dispatch(None, true);
    }
    fn dispatch(&self, event: Option<Event>, from_input: bool) {
        #[cfg(feature = "trace")]
        let probe;
        let (redraw, quit, decision, shown, discard, invalidate) = {
            let mut state = self.ivars().borrow_mut();
            let Some(s) = state.as_mut() else { return };
            if s.done {
                return;
            }
            #[cfg(feature = "testkit")]
            {
                s.calls += 1;
            }
            let now = (s.clock)();
            if let Some(event) = event {
                s.shell.handle(now, event);
            }
            let result = s.shell.poll(now, &mut Context::from_waker(&s.events.waker));
            #[cfg(feature = "trace")]
            {
                probe = if s.shown {
                    s.recorder.begin(&mut s.shell)
                } else {
                    None
                };
            }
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
                && join_worker(s.shell.waived_write(), worker.is_finished())
            {
                let _ = worker.join();
            }
            if matches!(result, Some(Effect::Stay | Effect::Quit)) {
                s.quitting = false;
            }
            let discard = s.shell.take_discard();
            let invalidate = !from_input && s.shell.marked();
            #[cfg(feature = "testkit")]
            {
                s.notifications.0 += usize::from(discard.is_some());
                s.notifications.1 += usize::from(invalidate);
            }
            (
                s.visible
                    && s.shell
                        .panels()
                        .iter()
                        .zip(&s.surfaces)
                        .any(|(p, l)| p.dirty && l.retry.is_none()),
                quit,
                result,
                s.shown,
                discard,
                invalidate,
            )
        };
        #[cfg(feature = "trace")]
        if let Some(id) = probe {
            self.install(id, true);
        }
        if redraw {
            self.setNeedsDisplay(true);
        }
        if let Some(id) = discard
            && let Some(context) = self.context(id)
        {
            context.discardMarkedText();
            #[cfg(feature = "trace")]
            eprintln!("discardMarkedText returned");
        }
        let target = self.ivars().borrow().as_ref().unwrap().shell.target();
        if self.client().is_none() {
            self.install(target, shown)
        }
        // Releasing a context can call back into the view.
        let retired = {
            let mut state = self.ivars().borrow_mut();
            let s = state.as_mut().unwrap();
            s.bindings
                .extract_if(.., |b| !s.shell.live_target(b.id()))
                .collect::<Vec<_>>()
        };
        drop(retired);
        if shown
            && invalidate
            && let Some(input) = self.inputContext()
        {
            input.invalidateCharacterCoordinates();
        }
        // Pasteboard providers may reenter AppKit. No state borrow crosses the call.
        if let Some(effect @ (Effect::Write(..) | Effect::Read(_))) = decision {
            let board = self.ivars().borrow().as_ref().unwrap().board.clone();
            let answer = match effect {
                Effect::Write(id, text) => {
                    #[cfg(feature = "testkit")]
                    let observation = self.ivars().borrow_mut().as_mut().and_then(|s| {
                        s.before_write
                            .take()
                            .map(|observe| (observe, s.shell.accessibility()))
                    });
                    #[cfg(feature = "testkit")]
                    if let Some((observe, tree)) = observation {
                        observe(tree);
                    }
                    Event::Taken(id, input::write(&board, &text))
                }
                Effect::Read(id) => Event::Pasted(id, input::read(&board)),
                _ => unreachable!(),
            };
            self.drive(Some(answer));
            return;
        }
        if let Some(Effect::Open(raw)) = &decision {
            let ok = open_url(raw, |url| {
                if shown {
                    return NSWorkspace::sharedWorkspace().openURL(url);
                }
                #[cfg(feature = "testkit")]
                self.ivars()
                    .borrow_mut()
                    .as_mut()
                    .unwrap()
                    .opened
                    .push(raw.clone());
                true
            });
            if !ok {
                self.drive(Some(Event::OpenFailed))
            }
            return;
        }
        if decision == Some(Effect::Beep) {
            if shown {
                NSBeep()
            }
            return;
        }
        if shown && let Some(effect) = decision {
            if let Some(w) = self.window() {
                after_close(
                    &effect,
                    || w.deminiaturize(None),
                    || w.makeKeyAndOrderFront(None),
                );
            }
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
        #[cfg(feature = "testkit")]
        {
            s.calls += 1;
        }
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
        let interval = 1000u64.div_ceil(hz as u64);
        for (i, surface) in s.surfaces.iter_mut().enumerate() {
            let id = s.shell.panels()[i].id;
            surface.show(&layer, &mut s.shell, id, s.scale, now, interval);
        }
        s.schedule(self, now);
    }
}

/// The only window and its connection. Create and drop on the main thread.
pub struct Application {
    #[cfg(feature = "testkit")]
    bar: Retained<NSMenu>,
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
        let shell = Shell::repository(
            client.clone(),
            deve_model::BranchId::MAIN,
            connection.doc,
            fonts.files(),
            language(shown),
            compare,
        )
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
            #[cfg(feature = "trace")]
            recorder: trace::Recorder::default(),
            bindings: vec![],
            #[cfg(feature = "testkit")]
            notifications: (0, 0),
            #[cfg(feature = "testkit")]
            opened: vec![],
            #[cfg(feature = "testkit")]
            before_write: None,
            board: if shown {
                NSPasteboard::generalPasteboard()
            } else {
                NSPasteboard::pasteboardWithUniqueName()
            },
            fonts,
            events: Events::new(&view),
            surfaces: std::array::from_fn(|_| Surfaces::new()),
            clock: Box::new(clock),
            shown,
            visible: false,
            scale: 1.,
            quitting: false,
            done: false,
            #[cfg(feature = "testkit")]
            calls: 0,
            worker: Some(worker),
        }));
        let id = view.ivars().borrow().as_ref().unwrap().shell.target();
        view.install(id, shown);
        window.setDelegate(Some(ProtocolObject::from_ref(&*view)));
        app.setDelegate(Some(ProtocolObject::from_ref(&*view)));
        let bar = input::menu(&view);
        if shown {
            window.setAcceptsMouseMovedEvents(true);
            // SAFETY: the main-thread observer takes one notification and is removed on drop.
            unsafe {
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
            app.setMainMenu(Some(&bar));
            window.center();
            window.makeKeyAndOrderFront(None);
            window.makeFirstResponder(Some(&view));
            view.changed();
        }
        view.drive(None);
        Ok(Self {
            #[cfg(feature = "testkit")]
            bar,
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
}

#[cfg(feature = "testkit")]
impl Application {
    /// Query a fresh URL, independent of the one used during startup.
    pub fn excluded(path: &Path) -> bool {
        let url = directory_url(path).unwrap();
        let mut value = None;
        // SAFETY: a retained object slot accepts the boolean resource value.
        unsafe {
            url.getResourceValue_forKey_error(&mut value, NSURLIsExcludedFromBackupKey)
                .unwrap();
        }
        value
            .and_then(|v| v.downcast::<NSNumber>().ok())
            .is_some_and(|v| v.boolValue())
    }

    /// Process only events delivered during menu or resize tracking.
    pub fn track(&self, duration: std::time::Duration) {
        objc2::rc::autoreleasepool(|_| {
            // SAFETY: the system mode is a static NSString.
            let mode = unsafe { NSEventTrackingRunLoopMode };
            CFRunLoop::run_in_mode(Some(mode.as_ref()), duration.as_secs_f64(), true);
        });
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
    pub fn turn(&self, duration: std::time::Duration) {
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
    /// Send a committed string directly to the text client.
    pub fn insert(&self, text: &str, replace: Option<(usize, usize)>) {
        // SAFETY: the client accepts an NSString and checks the range.
        unsafe {
            self.view.client().unwrap().insertText_replacementRange(
                &NSString::from_str(text),
                replace.map_or_else(missing, |(a, b)| NSRange::new(a, b)),
            );
        }
    }
    /// Send a text command without a key event or input context.
    pub fn command(&self, name: &str) {
        if let Ok(c) = CString::new(name) {
            // SAFETY: our client only looks up the name, never invokes it.
            unsafe {
                NSTextInputClient::doCommandBySelector(
                    &*self.view.client().unwrap(),
                    Sel::register(&c),
                );
            }
        }
    }
    /// Validate and perform a menu item in a hidden window.
    pub fn perform(&self, action: MenuAction) -> bool {
        assert!(!self.view.ivars().borrow().as_ref().unwrap().shown);
        let Some(i) = MENU.iter().position(|e| e.action == action) else {
            return false;
        };
        for n in 0..self.bar.numberOfItems() {
            let menu = self.bar.itemAtIndex(n).unwrap().submenu().unwrap();
            if let Some(item) = menu.itemWithTag(i as isize) {
                if !self.view.validateMenuItem(&item) {
                    return false;
                }
                if action == MenuAction::Quit {
                    assert_eq!(
                        self.view.applicationShouldTerminate(&self.app),
                        NSApplicationTerminateReply::TerminateLater
                    );
                } else {
                    menu.performActionForItemAtIndex(menu.indexOfItemWithTag(item.tag()));
                }
                return true;
            }
        }
        false
    }
    /// Inspect the hidden window immediately before publishing to its private board.
    pub fn before_write(&self, observe: impl FnOnce(TreeUpdate) + 'static) {
        let mut state = self.view.ivars().borrow_mut();
        let s = state.as_mut().unwrap();
        assert!(!s.shown);
        s.before_write = Some(Box::new(observe));
    }
    /// Plain text in this window's pasteboard.
    pub fn clipboard(&self) -> Option<String> {
        let board = self.view.ivars().borrow().as_ref()?.board.clone();
        input::read(&board)
    }
    /// Simulate key status without ordering in.
    pub fn front(&self, front: bool) {
        self.view.drive(Some(Event::Front(front)));
    }
    /// Caret in screen points from the text client.
    pub fn caret(&self) -> (f64, f64) {
        // SAFETY: no output range requested.
        let rect = unsafe {
            self.view
                .client()
                .unwrap()
                .firstRectForCharacterRange_actualRange(missing(), std::ptr::null_mut())
        };
        (rect.origin.x, rect.origin.y)
    }
    /// Exercise the menu directly. Never send a key to the window.
    pub fn shortcut(&self, key: &str, code: u16) -> bool {
        assert!(!self.view.ivars().borrow().as_ref().unwrap().shown);
        let key = NSString::from_str(key);
        let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,NSPoint::default(),NSEventModifierFlags::Command,0.,self.window.windowNumber(),None,&key,&key,false,code).unwrap();
        self.bar.performKeyEquivalent(&event)
    }
    /// Inject the system appearance edge without changing system preferences.
    pub fn appearance(&self, dark: bool, high: bool) {
        assert!(!self.view.ivars().borrow().as_ref().unwrap().shown);
        self.view.drive(Some(Event::Appearance(dark, high)))
    }
    /// URLs accepted by the hidden window's private launcher.
    pub fn opened(&self) -> Vec<String> {
        self.view.ivars().borrow().as_ref().unwrap().opened.clone()
    }
    /// Use the responder and local coordinates without moving a pointer.
    pub fn command_click(&self, x: f64, y: f64) {
        self.gesture(x, y, 1, NSEventModifierFlags::Command);
    }
    /// Send a mouse gesture inside the never-shown test window.
    pub fn click(&self, x: f64, y: f64, count: isize) {
        self.gesture(x, y, count, NSEventModifierFlags::empty())
    }
    fn gesture(&self, x: f64, y: f64, count: isize, flags: NSEventModifierFlags) {
        assert!(!self.view.ivars().borrow().as_ref().unwrap().shown);
        assert!(y >= 38.);
        let point = self.view.convertPoint_toView(NSPoint::new(x, y), None);
        for kind in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
            let event=NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind,point,flags,0.,self.window.windowNumber(),None,1,count,1.).unwrap();
            let before = self.activity().2;
            self.window.sendEvent(&event);
            // AppKit can ignore a mouse event in an unordered window.
            // Exercise the actual responder without ever ordering it in.
            if self.activity().2 == before {
                if kind == NSEventType::LeftMouseDown {
                    self.view.mouseDown(&event);
                } else {
                    self.view.mouseUp(&event);
                }
            }
        }
    }
    /// Exercise the window binding without invoking an input context.
    pub fn binding(&self, code: u16, command: bool, control: bool) {
        assert!(!self.view.ivars().borrow().as_ref().unwrap().shown);
        let mut flags = NSEventModifierFlags::empty();
        if command {
            flags |= NSEventModifierFlags::Command
        }
        if control {
            flags |= NSEventModifierFlags::Control
        }
        let key = NSString::from_str("");
        let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,NSPoint::default(),flags,0.,self.window.windowNumber(),None,&key,&key,false,code).unwrap();
        assert!(self.view.bound(&event))
    }
    /// Deliver a drag only to our hidden responder.
    pub fn drag_row(&self, from: f64, to: f64) {
        assert!(!self.view.ivars().borrow().as_ref().unwrap().shown);
        for (kind, y) in [
            (NSEventType::LeftMouseDown, from),
            (NSEventType::LeftMouseDragged, to),
            (NSEventType::LeftMouseUp, to),
        ] {
            let point = self.view.convertPoint_toView(NSPoint::new(42., y), None);
            let event=NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind,point,NSEventModifierFlags::empty(),0.,self.window.windowNumber(),None,1,1,1.).unwrap();
            match kind {
                NSEventType::LeftMouseDown => self.view.mouseDown(&event),
                NSEventType::LeftMouseDragged => self.view.mouseDragged(&event),
                _ => self.view.mouseUp(&event),
            }
        }
    }
    /// Count the actual window's tree and document handles.
    pub fn subscriptions(&self) -> usize {
        self.view
            .ivars()
            .borrow()
            .as_ref()
            .unwrap()
            .shell
            .subscriptions()
    }
    /// Call our responder directly. No event posting and no input context.
    pub fn key(&self) {
        assert!(!self.view.ivars().borrow().as_ref().unwrap().shown);
        assert!(self.view.inputContext().is_none());
        let key = NSString::from_str("a");
        let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,NSPoint::default(),NSEventModifierFlags::empty(),0.,self.window.windowNumber(),None,&key,&key,false,0).unwrap();
        self.view.keyDown(&event);
    }
    /// Exercise the client directly, including the empty-mark cancellation.
    pub fn mark(&self, text: &str) {
        // SAFETY: valid NSString, caret after the preedit, no replacement.
        unsafe {
            self.view
                .client()
                .unwrap()
                .setMarkedText_selectedRange_replacementRange(
                    &NSString::from_str(text),
                    NSRange::new(text.encode_utf16().count(), 0),
                    missing(),
                );
        }
    }
    /// Counts of discard and invalidation instructions without messaging AppKit.
    pub fn notifications(&self) -> (usize, usize) {
        self.view.ivars().borrow().as_ref().unwrap().notifications
    }
    /// Query the marked text through the platform client.
    pub fn marked_probe(&self) -> bool {
        // At (0, 0), window and screen coordinates would agree by accident.
        assert!(!self.view.ivars().borrow().as_ref().unwrap().shown);
        self.window.setFrameOrigin(NSPoint::new(73., 91.));
        let c = self.view.client().unwrap();
        assert!(self.view.inputContext().is_none());
        self.key();
        self.mark("中a😀be\u{301}文");
        let mut actual = missing();
        // SAFETY: the stack output slot is live throughout each call.
        let (word, rect) = unsafe {
            let word =
                c.attributedSubstringForProposedRange_actualRange(NSRange::new(3, 0), &mut actual);
            assert_eq!(actual, NSRange::new(2, 2));
            let rect = c.firstRectForCharacterRange_actualRange(NSRange::new(3, 0), &mut actual);
            (word, rect)
        };
        let local = self
            .view
            .convertRect_fromView(self.window.convertRectFromScreen(rect), None);
        let ok = c.hasMarkedText()
            && matches!(c.call(Call::Rect(Some(3..3))), deve_shell::Answer::Rect(r, _)
                if (local.origin.x - f64::from(r.x)).abs() < 0.01
                    && (local.origin.y - f64::from(r.y)).abs() < 0.01)
            && c.markedRange() == NSRange::new(0, 8)
            && c.selectedRange() == NSRange::new(8, 0)
            && actual == NSRange::new(2, 2)
            && rect.size.height > 0.
            && word.unwrap().string().to_string() == "😀";
        self.mark("");
        self.key();
        ok && !c.hasMarkedText() && c.markedRange() == missing() && c.selectedRange() == missing()
    }
    /// Snapshot of the preview half.
    pub fn preview_pixels(&self) -> Option<Vec<u8>> {
        self.view.ivars().borrow().as_ref()?.surfaces[1].sample()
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
    /// Number of main pane surfaces, deadline and application callback count.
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
        if self.view.ivars().borrow().as_ref().is_some_and(|s| s.shown) {
            // SAFETY: same observer and center as in Application::new.
            unsafe {
                NSWorkspace::sharedWorkspace()
                    .notificationCenter()
                    .removeObserver(&self.view);
            }
        }
        self.window.setDelegate(None);
        self.app.setDelegate(None);
        let worker = self.view.ivars().take().and_then(|s| s.worker);
        self.client.shutdown();
        if let Some(worker) = worker {
            let _ = worker.join();
        }
    }
}
