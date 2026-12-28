//! Only one local directory URL. Re-read on drop in case the board changed.
use super::*;
use std::path::PathBuf;

pub(super) fn folder(url: &NSURL) -> Option<PathBuf> {
    if !url.isFileURL()
        || url
            .host()
            .is_some_and(|s| !s.is_empty() && s.to_string() != "localhost")
    {
        return None;
    }
    url.to_file_path().filter(|p| p.is_dir())
}
impl View {
    pub(super) fn folder_from(&self, sender: &AnyObject) -> Option<PathBuf> {
        // SAFETY: AppKit supplies NSDraggingInfo to all three selectors.
        // The hidden harness implements these same two selectors.
        let (mask, board): (NSDragOperation, Retained<NSPasteboard>) = unsafe {
            (
                msg_send![sender, draggingSourceOperationMask],
                msg_send![sender, draggingPasteboard],
            )
        };
        if !mask.contains(NSDragOperation::Copy) {
            return None;
        }
        let items = board.pasteboardItems()?;
        if items.len() != 1 {
            return None;
        }
        // SAFETY: immutable AppKit constant.
        let raw = items
            .firstObject()?
            .stringForType(unsafe { NSPasteboardTypeFileURL })?;
        folder(&*NSURL::URLWithString(&raw)?)
    }
    pub(super) fn drag_operation(&self, sender: &AnyObject) -> NSDragOperation {
        if self.folder_from(sender).is_some() {
            NSDragOperation::Copy
        } else {
            NSDragOperation::None
        }
    }
}

#[cfg(feature = "testkit")]
define_class!(
    // SAFETY: main-thread sender for the destination's direct method calls.
    #[unsafe(super(NSObject))]
    #[thread_kind=MainThreadOnly]
    #[ivars=Retained<NSPasteboard>]
    struct Drag;
    impl Drag{
        #[unsafe(method_id(draggingPasteboard))]
        fn board(&self)->Retained<NSPasteboard>{self.ivars().clone()}
        #[unsafe(method(draggingSourceOperationMask))]
        fn mask(&self)->NSDragOperation{NSDragOperation::Copy}
    }
);
#[cfg(feature = "testkit")]
impl Application {
    /// Deliver a Finder open request directly, without Launch Services.
    pub fn finder_path(&self, path: &Path) {
        let url = NSURL::from_file_path(path).unwrap();
        let urls = NSArray::from_slice(&[&*url]);
        // SAFETY: our application delegate, main thread, with a typed NSURL array.
        unsafe {
            let _: () = msg_send![&*self.view,application:&*self.app,openURLs:&*urls];
        }
    }
    /// Enter, hover and drop, using a private pasteboard without a dragging session.
    pub fn drop_path(&self, path: &Path) -> [bool; 3] {
        self.drop_paths(&[path])
    }
    /// Deliver all URLs in one private dragging pasteboard.
    pub fn drop_paths(&self, paths: &[&Path]) -> [bool; 3] {
        let board = NSPasteboard::pasteboardWithUniqueName();
        let urls = paths
            .iter()
            .map(|path| NSURL::from_file_path(path).unwrap())
            .collect::<Vec<_>>();
        let items: Vec<&ProtocolObject<dyn NSPasteboardWriting>> = urls
            .iter()
            .map(|url| ProtocolObject::from_ref(&**url))
            .collect();
        assert!(board.writeObjects(&NSArray::from_slice(&items)));
        assert_eq!(board.pasteboardItems().unwrap().len(), paths.len());
        let drag = Drag::alloc(MainThreadMarker::new().unwrap()).set_ivars(board);
        // SAFETY: inherited NSObject initialization.
        let drag: Retained<Drag> = unsafe { msg_send![super(drag), init] };
        // SAFETY: direct calls of our three destination selectors on the main thread.
        let (enter, hover, perform): (NSDragOperation, NSDragOperation, bool) = unsafe {
            (
                msg_send![&*self.view,draggingEntered:&*drag],
                msg_send![&*self.view,draggingUpdated:&*drag],
                msg_send![&*self.view,performDragOperation:&*drag],
            )
        };
        [
            enter != NSDragOperation::None,
            hover != NSDragOperation::None,
            perform,
        ]
    }
}
