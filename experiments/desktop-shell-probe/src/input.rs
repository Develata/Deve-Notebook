//! Do key events made in this process reach a text client in a window that is
//! never shown? Which calls does AppKit make, with which ranges?

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_core_foundation::CFString;
use objc2_foundation::*;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;

#[derive(Default)]
pub struct Text {
    text: RefCell<Vec<u16>>,
    marked: Cell<Option<(usize, usize)>>,
    caret: Cell<usize>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Text]
    pub struct TextView;

    unsafe impl NSObjectProtocol for TextView {}

    impl TextView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self) -> bool {
            true
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            println!("  keyDown code {}", event.keyCode());
            // An input method that is chosen could open its window.
            if !source().contains("inputmethod") {
                self.interpretKeyEvents(&NSArray::from_slice(&[event]));
            }
        }

        #[unsafe(method(probeUndo:))]
        fn undo(&self, _sender: Option<&AnyObject>) {
            println!("  menu action undo");
        }
    }

    unsafe impl NSTextInputClient for TextView {
        #[unsafe(method(insertText:replacementRange:))]
        fn insert(&self, string: &AnyObject, range: NSRange) {
            let s = plain(string);
            println!("  insertText {s:?} replacement {}", show(range));
            self.put(&s, range, false);
        }

        #[unsafe(method(doCommandBySelector:))]
        fn command(&self, command: Sel) {
            println!("  doCommand {command}");
        }

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        fn mark(&self, string: &AnyObject, selected: NSRange, range: NSRange) {
            let s = plain(string);
            println!(
                "  setMarkedText {s:?} selected {} replacement {}",
                show(selected),
                show(range)
            );
            self.put(&s, range, true);
        }

        #[unsafe(method(unmarkText))]
        fn unmark(&self) {
            println!("  unmarkText");
            self.ivars().marked.set(None);
        }

        #[unsafe(method(selectedRange))]
        fn selected(&self) -> NSRange {
            NSRange::new(self.ivars().caret.get(), 0)
        }

        #[unsafe(method(markedRange))]
        fn marked(&self) -> NSRange {
            match self.ivars().marked.get() {
                Some((at, len)) => NSRange::new(at, len),
                None => NSRange::new(NSNotFound as usize, 0),
            }
        }

        #[unsafe(method(hasMarkedText))]
        fn has_marked(&self) -> bool {
            self.ivars().marked.get().is_some()
        }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        fn substring(
            &self,
            range: NSRange,
            _actual: *mut NSRange,
        ) -> Option<Retained<NSAttributedString>> {
            println!("  asked for the text of {}", show(range));
            let text = self.ivars().text.borrow();
            let end = (range.location + range.length).min(text.len());
            let part = &text[range.location.min(end)..end];
            Some(NSAttributedString::from_nsstring(&NSString::from_str(
                &String::from_utf16_lossy(part),
            )))
        }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn attributes(&self) -> Retained<NSArray<NSAttributedStringKey>> {
            NSArray::new()
        }

        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        fn rect(&self, range: NSRange, _actual: *mut NSRange) -> NSRect {
            println!("  asked for the place of {}", show(range));
            NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(1.0, 20.0))
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn index(&self, _point: NSPoint) -> usize {
            0
        }
    }
);

impl TextView {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Text::default());
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(400.0, 300.0));
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn put(&self, s: &str, range: NSRange, mark: bool) {
        let iv = self.ivars();
        let new: Vec<u16> = s.encode_utf16().collect();
        let (at, len) = match (range.location == NSNotFound as usize, iv.marked.get()) {
            (false, _) => (range.location, range.length),
            (true, Some(marked)) => marked,
            (true, None) => (iv.caret.get(), 0),
        };
        iv.text
            .borrow_mut()
            .splice(at..at + len, new.iter().copied());
        iv.marked
            .set((mark && !new.is_empty()).then_some((at, new.len())));
        iv.caret.set(at + new.len());
        println!(
            "  -> {:?} marked {:?}",
            String::from_utf16_lossy(&iv.text.borrow()),
            iv.marked.get()
        );
    }
}

fn plain(string: &AnyObject) -> String {
    if let Some(s) = string.downcast_ref::<NSAttributedString>() {
        s.string().to_string()
    } else {
        string
            .downcast_ref::<NSString>()
            .expect("a string")
            .to_string()
    }
}

fn show(r: NSRange) -> String {
    if r.location == NSNotFound as usize {
        "none".into()
    } else {
        format!("{}+{}", r.location, r.length)
    }
}

pub fn window(mtm: MainThreadMarker) -> Retained<NSWindow> {
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(400.0, 300.0));
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            frame,
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            true,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn TISCopyCurrentKeyboardInputSource() -> *const c_void;
    fn TISGetInputSourceProperty(source: *const c_void, key: *const c_void) -> *const CFString;
    static kTISPropertyInputSourceID: *const c_void;
}

/// The keyboard that is chosen now. Only read, never changed.
fn source() -> String {
    unsafe {
        let source = TISCopyCurrentKeyboardInputSource();
        (*TISGetInputSourceProperty(source, kTISPropertyInputSourceID)).to_string()
    }
}

fn key(
    window: &NSWindow,
    chars: &str,
    plain: &str,
    flags: NSEventModifierFlags,
    code: u16,
) -> Retained<NSEvent> {
    NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::new(0.0, 0.0),
        flags,
        0.0,
        window.windowNumber(),
        None,
        &NSString::from_str(chars),
        &NSString::from_str(plain),
        false,
        code,
    )
    .expect("a key event")
}

pub fn run(mtm: MainThreadMarker) {
    let (window, view) = (window(mtm), TextView::new(mtm));
    window.setContentView(Some(&view));
    println!(
        "first responder {}, visible {}, key {}",
        window.makeFirstResponder(Some(&view)),
        window.isVisible(),
        window.isKeyWindow()
    );

    println!("protocol calls, as an input method makes them:");
    let client: &ProtocolObject<dyn NSTextInputClient> = ProtocolObject::from_ref(&*view);
    let none = NSRange::new(NSNotFound as usize, 0);
    let string = NSString::from_str;
    unsafe {
        let end = NSRange::new(6, 0);
        client.setMarkedText_selectedRange_replacementRange(&string("ni hao"), end, none);
        client.insertText_replacementRange(&string("你好😀"), none);
        client.insertText_replacementRange(&string("您"), NSRange::new(0, 1));
    }

    let source = source();
    if source.contains("inputmethod") {
        println!("an input method is chosen: what AppKit makes of a key is NOT TESTED");
    }
    println!("keys:");
    let no = NSEventModifierFlags::empty();
    let option = NSEventModifierFlags::Option;
    for (what, event) in [
        ("a", key(&window, "a", "a", no, 0)),
        ("left", key(&window, "\u{f702}", "\u{f702}", no, 123)),
        ("option-e, a dead key", key(&window, "", "e", option, 14)),
        ("e", key(&window, "e", "e", no, 14)),
        ("return", key(&window, "\r", "\r", no, 36)),
    ] {
        println!("key {what}");
        window.sendEvent(&event);
    }

    println!("key command-z");
    let app = NSApplication::sharedApplication(mtm);
    let bar = NSMenu::new(mtm);
    let item = NSMenuItem::new(mtm);
    let menu = NSMenu::new(mtm);
    let undo = unsafe {
        menu.addItemWithTitle_action_keyEquivalent(
            &string("Undo"),
            Some(sel!(probeUndo:)),
            &string("z"),
        )
    };
    unsafe { undo.setTarget(Some(&view)) };
    item.setSubmenu(Some(&menu));
    bar.addItem(&item);
    app.setMainMenu(Some(&bar));
    let event = key(&window, "z", "z", NSEventModifierFlags::Command, 6);
    println!("  taken by the menu: {}", bar.performKeyEquivalent(&event));
}
