//! Notifications are hints. Losing a hint requests a scan. A failed
//! watcher cannot slow a write on the engine thread.
use deve_core::folder::Run;
use notify::{Config, Event, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

const CAPACITY: usize = 256;

// Bound paths, not batches of paths. A watcher can put a whole
// subtree into one event. Never block its callback on a slow scan.
fn enqueue(
    event: notify::Result<Event>,
    send: &mpsc::SyncSender<PathBuf>,
    overflow: &AtomicBool,
    failed: &AtomicBool,
) {
    match event {
        Err(_) => failed.store(true, Ordering::Release),
        Ok(e) if e.need_rescan() || e.paths.is_empty() || e.paths.len() > CAPACITY => {
            overflow.store(true, Ordering::Release);
        }
        Ok(e) => {
            for path in e.paths {
                if send.try_send(path).is_err() {
                    overflow.store(true, Ordering::Release);
                    break;
                }
            }
        }
    }
}

pub(super) struct Watch {
    _watcher: RecommendedWatcher,
    events: mpsc::Receiver<PathBuf>,
    overflow: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
}

impl Watch {
    pub fn start(path: &Path) -> notify::Result<Self> {
        let (send, events) = mpsc::sync_channel(CAPACITY);
        let overflow = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let rescan = overflow.clone();
        let stopped = failed.clone();
        let owner = super::super::log::owner();
        let mut watcher = RecommendedWatcher::new(
            move |event| {
                let run = || enqueue(event, &send, &rescan, &stopped);
                match &owner {
                    Some(p) => super::super::log::OWNER.sync_scope(p.clone(), run),
                    None => run(),
                }
            },
            config(),
        )?;
        watcher.watch(path, RecursiveMode::Recursive)?;
        Ok(Self {
            _watcher: watcher,
            events,
            overflow,
            failed,
        })
    }
    pub fn drain(&self, run: &mut Run<'_>) -> bool {
        let failed = self.failed.load(Ordering::Acquire);
        Self::rescan(run, failed, &self.overflow);
        for path in self.events.try_iter().take(CAPACITY) {
            run.hint(&path);
        }
        !failed
    }

    fn rescan(run: &mut Run<'_>, failed: bool, overflow: &AtomicBool) {
        if failed || overflow.swap(false, Ordering::AcqRel) {
            run.request(false);
        }
    }

    #[cfg(feature = "testkit")]
    pub(super) fn lost_batch(run: &mut Run<'_>) {
        let overflow = AtomicBool::new(false);
        let (send, _events) = mpsc::sync_channel(CAPACITY);
        enqueue(
            Ok(Event::new(notify::EventKind::Any).set_flag(notify::event::Flag::Rescan)),
            &send,
            &overflow,
            &AtomicBool::new(false),
        );
        Self::rescan(run, false, &overflow);
    }
}
fn config() -> Config {
    Config::default()
        .with_follow_symlinks(false)
        .with_event_kinds(EventKindMask::CORE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_queue_or_a_lost_batch_forces_one_scan_and_an_error_stops_the_watch() {
        let (send, events) = mpsc::sync_channel(CAPACITY);
        let full = AtomicBool::new(false);
        let failed = AtomicBool::new(false);
        let send_event = |e| enqueue(e, &send, &full, &failed);
        let batch = |n| {
            let mut event = Event::new(notify::EventKind::Any);
            event.paths = vec![PathBuf::from("item"); n];
            Ok(event)
        };
        send_event(batch(CAPACITY - 1));
        assert!(!full.load(Ordering::Acquire));
        send_event(batch(2));
        assert!(full.swap(false, Ordering::AcqRel));
        assert_eq!(events.try_iter().count(), CAPACITY);
        send_event(batch(CAPACITY + 1));
        assert!(full.swap(false, Ordering::AcqRel));
        assert!(events.try_recv().is_err());
        send_event(batch(0));
        assert!(full.swap(false, Ordering::AcqRel));
        send_event(Ok(Event::new(notify::EventKind::Any)
            .add_path("item".into())
            .set_flag(notify::event::Flag::Rescan)));
        assert!(full.swap(false, Ordering::AcqRel));
        assert!(!failed.load(Ordering::Acquire));
        send_event(Err(notify::Error::generic("out of watches")));
        assert!(failed.load(Ordering::Acquire));
    }

    #[test]
    fn the_directory_walk_does_not_wake_itself_or_descend_through_links() {
        let config = super::config();
        assert!(!config.follow_symlinks());
        assert_eq!(config.event_kinds(), super::EventKindMask::CORE);
    }
}
