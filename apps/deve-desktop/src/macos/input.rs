use super::*;
use deve_shell::{Command, Direction::*, Motion::*, Unit};

pub(super) fn selector(name: &str) -> Option<Command> {
    use Command::*;
    let name = name.strip_suffix(':')?;
    let extend = name.ends_with("AndModifySelection");
    let base = name.strip_suffix("AndModifySelection").unwrap_or(name);
    Some(match base {
        "moveLeft" => Move(Left, extend),
        "moveRight" => Move(Right, extend),
        "moveBackward" => Move(Previous, extend),
        "moveForward" => Move(Next, extend),
        "moveUp" => Move(Up, extend),
        "moveDown" => Move(Down, extend),
        "moveWordLeft" | "moveWordBackward" => Move(Word(Back), extend),
        "moveWordRight" | "moveWordForward" => Move(Word(Forward), extend),
        "moveToBeginningOfLine"
        | "moveToLeftEndOfLine"
        | "moveToBeginningOfParagraph"
        | "moveParagraphBackward" => Move(LineStart, extend),
        "moveToEndOfLine"
        | "moveToRightEndOfLine"
        | "moveToEndOfParagraph"
        | "moveParagraphForward" => Move(LineEnd, extend),
        "moveToBeginningOfDocument" => Edge(Back, extend),
        "moveToEndOfDocument" => Edge(Forward, extend),
        "pageUp" | "scrollPageUp" => Page(Back),
        "pageDown" | "scrollPageDown" => Page(Forward),
        _ if extend => return None,
        "insertNewline" | "insertNewlineIgnoringFieldEditor" | "insertLineBreak" => Enter,
        "deleteBackward" | "deleteBackwardByDecomposingPreviousCharacter" => {
            Delete(Unit::Cluster, Back)
        }
        "deleteForward" => Delete(Unit::Cluster, Forward),
        "deleteWordBackward" => Delete(Unit::Word, Back),
        "deleteWordForward" => Delete(Unit::Word, Forward),
        "deleteToBeginningOfLine" | "deleteToBeginningOfParagraph" => Delete(Unit::Line, Back),
        "deleteToEndOfLine" | "deleteToEndOfParagraph" => Delete(Unit::Line, Forward),
        "selectAll" => SelectAll,
        "copy" => Copy,
        "cut" => Cut,
        "paste" => Paste,
        "undo" => Undo,
        "redo" => Redo,
        _ => return None,
    })
}

pub(super) fn menu(view: &View) -> Retained<NSMenu> {
    let mtm = view.mtm();
    let bar = NSMenu::new(mtm);
    let mut menu = NSMenu::new(mtm);
    let mut last = "";
    for (i, &(group, title, key, _)) in MENU.iter().enumerate() {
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
                &NSString::from_str(key),
            );
            item.setTarget(Some(view));
            item.setTag(i as isize);
        }
    }
    bar
}

pub(super) fn plain(s: &AnyObject) -> Option<String> {
    if let Some(a) = s.downcast_ref::<NSAttributedString>() {
        Some(a.string().to_string())
    } else {
        s.downcast_ref::<NSString>().map(ToString::to_string)
    }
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
        .map(|s| s.to_string())
}
