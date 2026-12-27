//! Monotone milliseconds for deadlines. The wall clock is used only
//! for facts which must survive a restart, such as an old file's age.
use super::*;
use std::collections::btree_map::Entry;

const QUIET: u64 = 2_000;
const MAX_DELAY: u64 = 30_000;
pub(super) const SCAN: u64 = 300_000;
pub(super) const POLL: u64 = 30_000;

struct Changed {
    since: u64,
    latest: u64,
}
struct Seen {
    stat: Stat,
    at: u64,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Blocked {
    pub since: Option<u64>,
    pub missing: bool,
    pub code: Code,
    pub system: Option<i32>,
    delay: u64,
    next: u64,
}

#[derive(Default)]
pub(super) struct Pace {
    typing: BTreeMap<NodeId, Changed>,
    seen: BTreeMap<(NodeId, Option<Token>), Seen>,
    pub blocked: BTreeMap<NodeId, Blocked>,
    pub wake: Option<u64>,
}

impl Pace {
    pub fn wait(&mut self, until: u64) {
        self.wake = Some(self.wake.map_or(until, |n| n.min(until)));
    }

    pub fn edit(&mut self, doc: NodeId, now: u64) {
        self.typing
            .entry(doc)
            .or_insert(Changed {
                since: now,
                latest: now,
            })
            .latest = now;
        self.wait(now.saturating_add(QUIET));
    }

    pub fn can_publish(&mut self, doc: NodeId, now: u64) -> bool {
        if let Some(typing) = self.typing.get(&doc) {
            let deadline = typing
                .since
                .saturating_add(MAX_DELAY)
                .min(typing.latest.saturating_add(QUIET));
            if now < deadline {
                self.wait(deadline);
                return false;
            }
        }
        true
    }

    pub fn retry(&mut self, doc: NodeId, now: u64, force: bool) -> bool {
        if !force
            && let Some(fault) = self.blocked.get(&doc)
            && now < fault.next
        {
            self.wait(fault.next);
            return false;
        }
        true
    }

    pub fn fail(
        &mut self,
        doc: NodeId,
        code: Code,
        system: Option<i32>,
        time: Clock,
    ) -> &mut Blocked {
        let last = self
            .blocked
            .get(&doc)
            .filter(|b| b.code == code && b.system == system);
        let delay = last.map_or(1000, |b| (2 * b.delay).min(SCAN));
        let next = time.now.saturating_add(delay);
        self.blocked.insert(
            doc,
            Blocked {
                since: last.and_then(|b| b.since).or(time.wall),
                missing: false,
                code,
                system,
                delay,
                next,
            },
        );
        self.wait(next);
        self.blocked.get_mut(&doc).unwrap()
    }

    pub fn done(&mut self, doc: NodeId) {
        self.typing.remove(&doc);
        self.blocked.remove(&doc);
    }

    pub fn quiet(&mut self, doc: NodeId, old: Option<Token>, stat: Stat, now: u64) -> Duration {
        let seen = match self.seen.entry((doc, old)) {
            Entry::Vacant(new) => new.insert(Seen { stat, at: now }),
            Entry::Occupied(entry) => entry.into_mut(),
        };
        if seen.stat != stat {
            *seen = Seen { stat, at: now };
        }
        Duration::from_millis(now.saturating_sub(seen.at))
    }

    // A hash mismatch breaks quiet even within one timestamp tick.
    pub fn disturbed(&mut self, doc: NodeId, stat: Stat, now: u64) {
        self.seen.insert((doc, None), Seen { stat, at: now });
    }

    pub fn settled(&mut self, doc: NodeId, old: Option<Token>) {
        self.seen.remove(&(doc, old));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_continuous_edit_cannot_postpone_publication_past_thirty_seconds() {
        let mut clock = Pace::default();
        let id = NodeId::from_u64(1);
        for n in 0..30 {
            let now = n * 1000;
            clock.edit(id, now);
            assert!(!clock.can_publish(id, now + 999));
        }
        assert!(clock.can_publish(id, 30_000));
        clock.done(id);
        clock.edit(id, 31_000);
        assert!(!clock.can_publish(id, 32_999));
        assert!(clock.can_publish(id, 33_000));
    }

    #[test]
    fn a_hash_change_inside_one_tick_restarts_the_quiet_interval() {
        use crate::folder::files::{Files, faults::Faults};
        let fs = Faults::new();
        let stat = fs.create(Path::new("a.md"), b"test", 0o600, None).unwrap();
        let node = NodeId::from_u64(1);
        let mut pace = Pace::default();
        assert_eq!(pace.quiet(node, None, stat, 0), Duration::ZERO);
        pace.disturbed(node, stat, 1_500);
        assert_eq!(
            pace.quiet(node, None, stat, 2_000),
            Duration::from_millis(500)
        );
        assert_eq!(pace.quiet(node, None, stat, 3_500), Duration::from_secs(2));
    }

    #[test]
    fn exponential_backoff_has_a_cap_and_the_watcher_wakes_only_its_document() {
        let mut clock = Pace::default();
        let id = NodeId::from_u64(1);
        let other = NodeId::from_u64(2);
        let at = |now| Clock {
            now,
            wall: Some(now),
        };
        let mut n = 0;
        for seconds in [1, 2, 4, 8, 16, 32, 64, 128, 256, 300, 300] {
            clock.fail(id, Code::FolderIo, Some(5), at(n));
            clock.fail(other, Code::PathBlocked, None, at(n));
            n += seconds * 1000;
            assert!(!clock.retry(id, n - 1, false));
            assert!(clock.retry(id, n - 1, true));
            assert!(!clock.retry(other, n - 1, false));
            assert!(clock.retry(id, n, false));
            assert_eq!(clock.blocked[&id].since, Some(0));
        }
        clock.done(id);
        clock.fail(id, Code::FolderIo, Some(5), at(n));
        assert!(!clock.retry(id, n + 999, false));
        assert!(clock.retry(id, n + 1_000, false));
        assert_eq!(clock.blocked[&id].since, Some(n));
    }
}
