//! Can the tree that VoiceOver reads be read back inside of the process, with
//! AccessKit on a view of our own and text beyond the basic plane?

use accesskit::*;
use objc2::MainThreadMarker;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSRange, NSRect, NSString};

const WINDOW: NodeId = NodeId(0);
const TEXT: NodeId = NodeId(1);
const RUN: NodeId = NodeId(2);
const BUTTON: NodeId = NodeId(3);

fn tree() -> TreeUpdate {
    let mut window = Node::new(Role::Window);
    window.set_children(vec![TEXT, BUTTON]);
    let mut document = Node::new(Role::MultilineTextInput);
    document.set_label("Notes");
    document.set_bounds(Rect::new(0.0, 0.0, 400.0, 300.0));
    document.set_children(vec![RUN]);
    let caret = TextPosition {
        node: RUN,
        character_index: 2,
    };
    document.set_text_selection(TextSelection {
        anchor: caret,
        focus: caret,
    });
    let mut run = Node::new(Role::TextRun);
    run.set_value("你好😀e\u{301}");
    run.set_character_lengths(vec![3, 3, 4, 3]);
    run.set_character_positions(vec![0.0, 16.0, 32.0, 48.0]);
    run.set_character_widths(vec![16.0, 16.0, 16.0, 8.0]);
    run.set_text_direction(TextDirection::LeftToRight);
    run.set_bounds(Rect::new(10.0, 10.0, 66.0, 30.0));
    let mut button = Node::new(Role::Button);
    button.set_label("Try now");
    button.add_action(Action::Click);
    button.set_bounds(Rect::new(300.0, 10.0, 380.0, 34.0));
    TreeUpdate {
        nodes: vec![
            (WINDOW, window),
            (TEXT, document),
            (RUN, run),
            (BUTTON, button),
        ],
        tree: Some(TreeInfo::new(WINDOW)),
        tree_id: TreeId::ROOT,
        focus: TEXT,
    }
}

struct Shell;

impl ActivationHandler for Shell {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        Some(tree())
    }
}

impl ActionHandler for Shell {
    fn do_action(&mut self, request: ActionRequest) {
        println!("  action {:?} on {:?}", request.action, request.target_node);
    }
}

pub fn run(mtm: MainThreadMarker) {
    let window = crate::input::window(mtm);
    let view = crate::input::TextView::new(mtm);
    window.setContentView(Some(&view));
    let pointer = Retained::as_ptr(&view) as *mut _;
    let mut adapter = unsafe { accesskit_macos::Adapter::new(pointer, true, Shell) };
    // In a product the view's `accessibilityChildren` calls this.
    let children = adapter.view_children(&mut Shell) as *const NSArray<AnyObject>;
    show(unsafe { &*children });
}

fn show(children: &NSArray<AnyObject>) {
    for child in children.iter() {
        unsafe {
            let role: Option<Retained<NSString>> = msg_send![&*child, accessibilityRole];
            let title: Option<Retained<NSString>> = msg_send![&*child, accessibilityTitle];
            let value: Option<Retained<AnyObject>> = msg_send![&*child, accessibilityValue];
            println!("{role:?} title {title:?} value {value:?}");
            if role_is(&child, "AXButton") {
                let pressed: bool = msg_send![&*child, accessibilityPerformPress];
                println!("  pressed {pressed}");
                continue;
            }
            if role_is(&child, "AXGroup") {
                let inner: Option<Retained<NSArray<AnyObject>>> =
                    msg_send![&*child, accessibilityChildren];
                show(&inner.expect("children"));
                continue;
            }
            let count: isize = msg_send![&*child, accessibilityNumberOfCharacters];
            let selected: NSRange = msg_send![&*child, accessibilitySelectedTextRange];
            println!(
                "  {count} UTF-16 units, selection {}+{}",
                selected.location, selected.length
            );
            for range in [NSRange::new(0, 2), NSRange::new(2, 2), NSRange::new(4, 2)] {
                let text: Option<Retained<NSString>> =
                    msg_send![&*child, accessibilityStringForRange: range];
                let frame: NSRect = msg_send![&*child, accessibilityFrameForRange: range];
                println!(
                    "  {}+{}: {text:?} x {} width {}",
                    range.location, range.length, frame.origin.x, frame.size.width
                );
            }
        }
    }
}

unsafe fn role_is(node: &AnyObject, name: &str) -> bool {
    let role: Option<Retained<NSString>> = unsafe { msg_send![node, accessibilityRole] };
    role.is_some_and(|r| r.to_string() == name)
}
