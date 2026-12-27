//! One retained client per opening. An obsolete context only has its old ID.
use super::*;
use deve_shell::{Answer, Call, TargetId};
use objc2::{AnyThread, rc::Weak};
use std::ops::Range;

pub(super) struct Owner {
    view: Weak<View>,
    id: TargetId,
}
pub(super) struct Binding {
    // Fields drop in declaration order. The context does not retain its client.
    context: Option<Retained<NSTextInputContext>>,
    pub client: Retained<TextClient>,
}
impl Binding {
    pub fn new(view: &View, id: TargetId) -> Self {
        let obj = TextClient::alloc(view.mtm()).set_ivars(Owner {
            view: Weak::new(view),
            id,
        });
        // SAFETY: NSObject designated initializer, all ivars set above.
        Self {
            client: unsafe { msg_send![super(obj), init] },
            context: None,
        }
    }
    pub fn id(&self) -> TargetId {
        self.client.ivars().id
    }
}

fn range(r: NSRange) -> Range<usize> {
    r.location..r.location.saturating_add(r.length)
}
fn optional(r: NSRange) -> Option<Range<usize>> {
    (r.location != NSNotFound as usize).then(|| range(r))
}
fn native(r: Range<usize>) -> NSRange {
    NSRange::new(r.start, r.len())
}
fn output(ptr: *mut NSRange, r: Option<Range<usize>>) {
    if !ptr.is_null() {
        // SAFETY: NSTextInputClient supplies a writable NSRange out parameter or nil.
        unsafe {
            ptr.write(r.map_or_else(missing, native));
        }
    }
}

define_class!(
    // SAFETY: main-thread NSObject, weak link back to the view.
    #[unsafe(super(NSObject))]
    #[thread_kind=MainThreadOnly]
    #[ivars=Owner]
    pub(super) struct TextClient;
    // SAFETY: inherited NSObject implementation.
    unsafe impl NSObjectProtocol for TextClient {}
    // SAFETY: each selector uses the protocol ABI and copies its arguments.
    unsafe impl NSTextInputClient for TextClient {
        #[unsafe(method(insertText:replacementRange:))]
        fn insert(&self, s: &AnyObject, r: NSRange) {
            if let Some(t) = plain(s) {
                self.call(Call::Insert(t, optional(r)));
            }
        }
        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        fn mark(&self, s: &AnyObject, sel: NSRange, r: NSRange) {
            if let Some(t) = plain(s) {
                self.call(Call::Mark(t, range(sel), optional(r)));
            }
        }
        #[unsafe(method(doCommandBySelector:))]
        fn command(&self, sel: Sel) {
            if let Ok(name) = sel.name().to_str() {
                self.call(Call::Command(name.into()));
            }
        }
        #[unsafe(method(unmarkText))]
        fn unmark(&self) {
            self.call(Call::Unmark);
        }
        #[unsafe(method(selectedRange))]
        fn selected(&self) -> NSRange {
            self.ask_range(Call::Selected)
        }
        #[unsafe(method(markedRange))]
        fn marked(&self) -> NSRange {
            self.ask_range(Call::Marked)
        }
        #[unsafe(method(hasMarkedText))]
        fn has_marked(&self) -> bool {
            self.call(Call::HasMark) == Answer::Flag(true)
        }
        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        fn substring(&self, r: NSRange, out: *mut NSRange) -> Option<Retained<NSAttributedString>> {
            if let Answer::Text(text, actual) = self.call(Call::Text(range(r))) {
                output(out, Some(actual));
                Some(NSAttributedString::initWithString(
                    NSAttributedString::alloc(),
                    &NSString::from_str(&text),
                ))
            } else {
                output(out, None);
                None
            }
        }
        #[unsafe(method_id(validAttributesForMarkedText))]
        fn attributes(&self) -> Retained<NSArray<NSAttributedStringKey>> {
            self.call(Call::Attributes);
            NSArray::new()
        }
        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        fn rect(&self, asked: NSRange, out: *mut NSRange) -> NSRect {
            if let Answer::Rect(r, actual) = self.call(Call::Rect(optional(asked)))
                && let Some(view) = self.ivars().view.load()
                && let Some(w) = view.window()
            {
                output(out, actual);
                let rect = NSRect::new(
                    NSPoint::new(r.x.into(), r.y.into()),
                    NSSize::new(r.width.into(), r.height.into()),
                );
                return w.convertRectToScreen(view.convertRect_toView(rect, None));
            }
            output(out, None);
            NSRect::default()
        }
        #[unsafe(method(characterIndexForPoint:))]
        fn index(&self, p: NSPoint) -> usize {
            if let Some(view) = self.ivars().view.load()
                && let Some(w) = view.window()
            {
                let p = view.convertPoint_fromView(w.convertPointFromScreen(p), None);
                if let Answer::Index(i) = self.call(Call::At(p.x as f32, p.y as f32)) {
                    return i;
                }
            }
            NSNotFound as usize
        }
    }
);

impl TextClient {
    fn ask_range(&self, c: Call) -> NSRange {
        match self.call(c) {
            Answer::Range(r) => native(r),
            _ => missing(),
        }
    }
    pub fn call(&self, c: Call) -> Answer {
        self.dispatch(c, None)
    }
    pub(super) fn dispatch(&self, c: Call, _key: Option<(u16, bool)>) -> Answer {
        let Some(view) = self.ivars().view.load() else {
            return Answer::None;
        };
        let change = matches!(
            c,
            Call::Insert(..) | Call::Mark(..) | Call::Unmark | Call::Command(_) | Call::Key
        );
        #[cfg(feature = "trace")]
        let (quit, scripted);
        let answer = {
            let mut state = view.ivars().borrow_mut();
            let Some(s) = state.as_mut() else {
                return Answer::None;
            };
            #[cfg(feature = "trace")]
            s.recorder.call(&s.shell, self.ivars().id, &c, _key);
            let result = s.shell.input((s.clock)(), self.ivars().id, c);
            #[cfg(feature = "trace")]
            {
                s.recorder.reply(&s.shell, &result);
                let act = s.recorder.pending.take();
                scripted = act.is_some();
                quit = act.as_deref() == Some("quit");
                if !quit && let Some(act) = act {
                    s.shell.probe_act(&act);
                    s.recorder.action(&s.shell, &act);
                }
            }
            result
        };
        #[cfg(feature = "trace")]
        if quit {
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }
        #[cfg(feature = "trace")]
        if scripted {
            view.drive(None);
            return answer;
        }
        if change {
            view.drive_input();
        }
        answer
    }
}

impl View {
    pub(super) fn client(&self) -> Option<Retained<TextClient>> {
        let state = self.ivars().borrow();
        let s = state.as_ref()?;
        let id = s.shell.target();
        Some(s.bindings.iter().find(|b| b.id() == id)?.client.clone())
    }
    pub(super) fn context(&self, id: TargetId) -> Option<Retained<NSTextInputContext>> {
        let state = self.ivars().borrow();
        state
            .as_ref()?
            .bindings
            .iter()
            .find(|b| b.id() == id)?
            .context
            .clone()
    }
    pub(super) fn install(&self, id: TargetId, shown: bool) {
        let binding = Binding::new(self, id);
        let client = binding.client.clone();
        self.ivars()
            .borrow_mut()
            .as_mut()
            .unwrap()
            .bindings
            .push(binding);
        if shown {
            let context = NSTextInputContext::initWithClient(
                NSTextInputContext::alloc(self.mtm()),
                ProtocolObject::from_ref(&*client),
            );
            self.ivars()
                .borrow_mut()
                .as_mut()
                .unwrap()
                .bindings
                .iter_mut()
                .find(|b| b.id() == id)
                .unwrap()
                .context = Some(context);
        }
    }
}
