use super::*;
pub(super) fn menu(view: &View) -> Retained<NSMenu> {
    let mtm = view.mtm();
    let bar = NSMenu::new(mtm);
    let mut menu = NSMenu::new(mtm);
    let mut last = "";
    let lang = view.ivars().borrow().as_ref().unwrap().shell.language();
    for (i, entry) in MENU.iter().enumerate() {
        let (group, title) = (entry.group, entry.title);
        let chord = entry.equivalent();
        let key = chord
            .chars()
            .last()
            // AppKit infers Shift from the case of a letter. A lower-case
            // equivalent for ⇧⌘W can consume the unshifted tab shortcut.
            .map(|k| {
                if chord.contains('⇧') {
                    k
                } else {
                    k.to_ascii_lowercase()
                }
                .to_string()
            })
            .unwrap_or_default();
        let (group, title) = (group(lang), title(lang));
        if group != last {
            menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(group));
            let item = NSMenuItem::new(mtm);
            item.setTitle(&NSString::from_str(group));
            item.setSubmenu(Some(&menu));
            bar.addItem(&item);
            last = group;
        }
        // SAFETY: the action takes one NSMenuItem sender. The application
        // owns the target view throughout the menu's lifetime.
        unsafe {
            let item = menu.addItemWithTitle_action_keyEquivalent(
                &NSString::from_str(title),
                Some(sel!(deveAction:)),
                &NSString::from_str(&key),
            );
            let mut mask = NSEventModifierFlags::empty();
            for (symbol, flag) in [
                ('⌃', NSEventModifierFlags::Control),
                ('⌥', NSEventModifierFlags::Option),
                ('⇧', NSEventModifierFlags::Shift),
                ('⌘', NSEventModifierFlags::Command),
            ] {
                if chord.contains(symbol) {
                    mask |= flag
                }
            }
            item.setKeyEquivalentModifierMask(mask);
            item.setTarget(Some(view));
            item.setTag(i as isize);
        }
    }
    bar
}

// UTF8String may be null for unpaired surrogates from another app.
fn text(s: &NSString) -> String {
    let mut units = vec![0; s.length()];
    if !units.is_empty() {
        // SAFETY: the buffer holds exactly the requested number of UTF-16 units.
        unsafe {
            s.getCharacters_range(NonNull::from(&mut units[0]), NSRange::new(0, units.len()));
        }
    }
    String::from_utf16_lossy(&units)
}

pub(super) fn plain(s: &AnyObject) -> Option<String> {
    if let Some(a) = s.downcast_ref::<NSAttributedString>() {
        Some(text(&a.string()))
    } else {
        s.downcast_ref::<NSString>().map(text)
    }
}

#[test]
fn broken_surrogate_is_replaced() {
    use objc2::AnyThread;
    let mut units = [0x61, 0xd83d, 0x62, 0, 0xd83d, 0xde00];
    // SAFETY: the array covers the entire range and is copied by NSString.
    let s = unsafe {
        NSString::initWithCharacters_length(
            NSString::alloc(),
            NonNull::from(&mut units[0]),
            units.len(),
        )
    };
    assert_eq!(plain(&s).as_deref(), Some("a�b\0😀"));
}

pub(super) fn missing() -> NSRange {
    NSRange::new(NSNotFound as usize, 0)
}

pub(super) fn write(board: &NSPasteboard, text: &str) -> bool {
    board.clearContents();
    // SAFETY: immutable AppKit string type constant.
    board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString })
}
pub(super) fn read(board: &NSPasteboard) -> Option<String> {
    // SAFETY: immutable AppKit string type constant.
    board
        .stringForType(unsafe { NSPasteboardTypeString })
        .as_deref()
        .map(text)
}
