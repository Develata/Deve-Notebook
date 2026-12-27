use super::*;
use crate::{Files, backup::example, client, files::tests::Scratch, shell::tests::complete};

fn check(test: impl FnOnce(&mut Stream)) {
    let tmp = Scratch::new();
    let b = example();
    let (c, d) = client(b.repo, b.store, Files::open(&tmp.0).unwrap()).unwrap();
    let mut window = c.open(b.address, false).unwrap();
    let port = d.hub.live().pop().unwrap();
    let mut s = Stream::new(port);
    s.subscription = Some(3);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(&mut s)));
    complete(window.close(Vec::new())).unwrap();
    complete(d.records.stop()).unwrap();
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}

fn notice() -> HostEvent {
    HostEvent::Unknown {
        edit: EditId(1),
        code: "HostKeyChanged".into(),
    }
}

#[test]
fn the_terminal_message_itself_can_cross_the_limit() {
    check(|s| {
        s.port.push(Message::new(notice(), None, (8 << 20) - 1024));
        assert!(!s.port.full());
        s.terminal = Some(notice());
        s.update();
        assert!(s.port.full());
        assert_eq!(s.closing, Some(3));
    })
}

#[test]
fn a_blocked_window_cannot_rearm_a_spent_timer() {
    check(|s| {
        s.port.push(Message::new(notice(), None, 8 << 20));
        let due = Instant::now();
        s.retry = Some(due);
        // Until the next inspection, even a timer that just expired
        // must wake the scheduler. After it, only the shell can help.
        assert_eq!(s.until(), Some(due));
        s.update();
        assert_eq!(s.until(), None);
    })
}
