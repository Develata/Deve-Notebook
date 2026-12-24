//! For tests only, behind `testkit`: the steps of a command on its files. A test stops or
//! kills the command there, or changes something under it. No product build has them.

use std::cell::RefCell;

type Observer = Box<dyn Fn(&str)>;

thread_local! {
    static OBSERVER: RefCell<Option<Observer>> = const { RefCell::new(None) };
}

/// Run `observer` at every step that this thread takes from now on.
#[doc(hidden)]
pub fn observe(observer: impl Fn(&str) + 'static) {
    OBSERVER.set(Some(Box::new(observer)));
}

pub(crate) fn reached(step: &str) {
    OBSERVER.with_borrow(|observer| {
        if let Some(observer) = observer {
            observer(step);
        }
    });
}
