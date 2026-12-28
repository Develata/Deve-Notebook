//! AppKit can call us back while raising notifications. Release the state
//! borrow first and queue actions on the same wake source as host events.
use super::*;
use accesskit::{ActionHandler, ActionRequest, ActivationHandler, Node, NodeId, TreeUpdate};
use accesskit_macos::SubclassingAdapter;
use std::collections::{HashMap, VecDeque};

struct Handler(objc2::rc::Weak<View>);
impl ActivationHandler for Handler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        let view = self.0.load()?;
        let mut state = view.ivars().try_borrow_mut().ok()?;
        let s = state.as_mut()?;
        Some(s.ax.snapshot(&mut s.shell, true))
    }
}
impl ActionHandler for Handler {
    fn do_action(&mut self, request: ActionRequest) {
        if let Some(view) = self.0.load()
            && let Ok(mut state) = view.ivars().try_borrow_mut()
            && let Some(s) = state.as_mut()
        {
            enqueue(&mut s.ax.pending, request);
            s.events.waker.wake_by_ref()
        }
    }
}
fn enqueue(queue: &mut VecDeque<ActionRequest>, request: ActionRequest) {
    if queue.len() < 64 {
        queue.push_back(request);
    }
}
#[test]
fn bounded_actions_keep_arrival_order() {
    let mut queue = VecDeque::new();
    for i in 0..66 {
        enqueue(
            &mut queue,
            ActionRequest {
                target_node: NodeId(i),
                target_tree: accesskit::TreeId::ROOT,
                action: accesskit::Action::Click,
                data: None,
            },
        );
    }
    assert!(queue.into_iter().map(|r| r.target_node.0).eq(0..64));
}
pub(super) struct Access {
    adapter: Option<SubclassingAdapter>,
    previous: HashMap<NodeId, Node>,
    pub pending: VecDeque<ActionRequest>,
    #[cfg(feature = "testkit")]
    built: usize,
}
impl Access {
    pub fn new(view: &View) -> Self {
        let handler = || Handler(objc2::rc::Weak::new(view));
        // SAFETY: this main-thread NSView stays alive through detach, which
        // drops the adapter before releasing the native window.
        let adapter = unsafe {
            SubclassingAdapter::new(
                std::ptr::from_ref(view).cast_mut().cast(),
                handler(),
                handler(),
            )
        };
        Self {
            adapter: Some(adapter),
            previous: HashMap::new(),
            pending: VecDeque::new(),
            #[cfg(feature = "testkit")]
            built: 0,
        }
    }
    fn snapshot(&mut self, shell: &mut Shell, initial: bool) -> TreeUpdate {
        let mut tree = shell.accessibility();
        #[cfg(feature = "testkit")]
        {
            self.built += tree.nodes.len();
        }
        let next = tree.nodes.iter().cloned().collect();
        if !initial && !self.previous.is_empty() {
            tree.tree = None;
            tree.nodes
                .retain(|(id, node)| self.previous.get(id) != Some(node));
        }
        self.previous = next;
        tree
    }
    pub fn update(&mut self, shell: &mut Shell) -> Option<accesskit_macos::QueuedEvents> {
        let mut adapter = self.adapter.take()?;
        let events = adapter.update_if_active(|| self.snapshot(shell, false));
        self.adapter = Some(adapter);
        events
    }
}
impl View {
    pub(super) fn ax_focus(&self, front: bool) {
        let events = self
            .ivars()
            .borrow_mut()
            .as_mut()
            .and_then(|s| s.ax.adapter.as_mut()?.update_view_focus_state(front));
        if let Some(events) = events {
            events.raise()
        }
    }
}
#[cfg(feature = "testkit")]
impl Application {
    /// Force a native accessibility query on the never-shown test view.
    pub fn ax_children(&self) -> usize {
        // SAFETY: the subclass supplies this NSAccessibility selector.
        let children: Option<Retained<NSArray>> =
            unsafe { msg_send![&*self.view, accessibilityChildren] };
        children.map_or(0, |a| a.len())
    }
    /// Exercise the adapter's press selector without posting a window event.
    pub fn ax_press(&self, title: &str) -> bool {
        fn find(parent: &AnyObject, title: &str, depth: u8) -> bool {
            if depth == 0 {
                return false;
            }
            // SAFETY: the test walks only the adapter's NSAccessibility children.
            unsafe {
                let children: Option<Retained<NSArray>> = msg_send![parent, accessibilityChildren];
                children.is_some_and(|items| {
                    items.iter().take(256).any(|item| {
                        let label: Option<Retained<NSString>> =
                            msg_send![&*item, accessibilityTitle];
                        if label.is_some_and(|s| s.to_string() == title) {
                            msg_send![&*item, accessibilityPerformPress]
                        } else {
                            find(&item, title, depth - 1)
                        }
                    })
                })
            }
        }
        find(&self.view, title, 4)
    }
    /// Nodes produced for the adapter, excluding direct shell probes.
    pub fn ax_built(&self) -> usize {
        self.view.ivars().borrow().as_ref().unwrap().ax.built
    }
}
