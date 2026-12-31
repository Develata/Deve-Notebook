//! Monotone milliseconds for deadlines. The wall clock is used only
//! for facts which must survive a restart, such as an old file's age.
use super::*;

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
    digest: Option<crate::folder::Digest>,
    at: u64,
    observed: bool,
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

    pub fn begin_pass(&mut self) {
        for seen in self.seen.values_mut() {
            seen.observed = false;
        }
    }

    pub fn finish_pass(
        &mut self,
        live: &BTreeSet<NodeId>,
        retrying: &BTreeSet<NodeId>,
        missing: &BTreeSet<NodeId>,
    ) {
        self.typing.retain(|id, _| live.contains(id));
        // A document in backoff was deliberately skipped. Otherwise
        // quiet cannot extend across an absence or an intervening
        // scan that found the expected contents again.
        self.seen.retain(|(id, old), seen| {
            seen.observed || (retrying.contains(id) && (old.is_some() || !missing.contains(id)))
        });
    }

    pub fn quiet(
        &mut self,
        doc: NodeId,
        old: Option<Token>,
        sample: impl Into<publish::Sample>,
        now: u64,
    ) -> Duration {
        let sample = sample.into();
        let stat = sample.seen;
        let prior = Stat {
            ctime: sample.before,
            ..stat
        };
        let seen = self.seen.entry((doc, old)).or_insert(Seen {
            stat,
            digest: sample.digest,
            at: now,
            observed: true,
        });
        seen.observed = true;
        // Only the link changes made inside this observation are
        // exempt. An intervening ctime change still breaks quiet.
        if seen.stat != prior || seen.digest != sample.digest {
            seen.at = now;
        }
        seen.stat = stat;
        seen.digest = sample.digest;
        Duration::from_millis(now.saturating_sub(seen.at))
    }

    // A hash mismatch breaks quiet even within one timestamp tick.
    pub fn disturbed(&mut self, doc: NodeId, stat: Stat, now: u64) {
        self.seen.insert(
            (doc, None),
            Seen {
                stat,
                digest: None,
                at: now,
                observed: true,
            },
        );
    }

    pub fn settled(&mut self, doc: NodeId, old: Option<Token>) {
        self.seen.remove(&(doc, old));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cycle(
        plan: &mut Schedule,
        bound: &mut Bound<'_, impl Files>,
        writer: &mut impl Writer,
        now: u64,
        force: bool,
    ) {
        let store = bound.fs.location().unwrap();
        cycle::Cycle {
            bound,
            writer,
            store: &store,
            time: Clock {
                now,
                wall: Some(now),
            },
            plan,
            full: true,
            force,
            paths: &BTreeSet::new(),
        }
        .run()
        .unwrap();
    }

    #[test]
    fn a_changed_exclusion_takes_effect_even_during_retry_backoff() {
        use crate::folder::{files::faults::Faults, tests::fixture};
        for moved in [false, true] {
            let (_dir, mut writer, world) = fixture();
            let folder = Faults::new();
            let mut bound = Bound::attach(&folder, &mut writer, |_| {}).unwrap();
            let mut plan = Schedule::default();
            let root = folder.location().unwrap();
            let rules = root.join(".deveignore");
            std::fs::create_dir(root.join("one")).unwrap();
            std::fs::write(root.join("one/outside.md"), b"first save").unwrap();
            cycle(&mut plan, &mut bound, &mut writer, 1_000, true);
            let node = *plan.waiting.keys().next().unwrap();
            cycle(&mut plan, &mut bound, &mut writer, 3_000, true);
            let time = Clock {
                now: 3_000,
                wall: Some(3_000),
            };
            plan.pace.fail(node, Code::FolderIo, Some(libc::EIO), time);

            // Both scans precede the retry deadline. Only the first one
            // excludes this document, regardless of the previous fault.
            let name = if moved {
                // A rename can arrive after the periodic pass checked for
                // notifications. The new path only exists after projection.
                let tree = crate::folder::scan::Tree::load(writer.reader()).unwrap();
                let parent = tree.nodes[&node].at.parent;
                crate::folder::scan::tests::shift(
                    &mut writer,
                    &world,
                    parent,
                    NodeId::ROOT,
                    "two",
                    9102,
                );
                "two/outside.md"
            } else {
                "one/outside.md"
            };
            std::fs::write(&rules, name).unwrap();
            cycle(&mut plan, &mut bound, &mut writer, 3_001, false);
            assert!(root.join(name).is_file(), "{name}");
            assert_eq!(plan.pace.blocked[&node].code, Code::Ignored, "{name}");
            assert_eq!(plan.pace.blocked[&node].system, None, "{name}");
            std::fs::remove_file(rules).unwrap();
            cycle(&mut plan, &mut bound, &mut writer, 3_002, false);
            assert!(!plan.pace.blocked.contains_key(&node), "{name}");
        }
    }

    #[test]
    fn a_missing_file_cannot_keep_its_previous_quiet_interval() {
        use crate::folder::{files::faults::Faults, tests::fixture};
        let (_dir, mut writer, _) = fixture();
        let folder = Faults::new();
        let mut bound = Bound::attach(&folder, &mut writer, |_| {}).unwrap();
        let mut plan = Schedule::default();
        let path = Path::new("outside.md");
        let file = folder.location().unwrap().join(path);
        std::fs::write(&file, b"first save").unwrap();
        let original = folder.stat(path).unwrap();
        cycle(&mut plan, &mut bound, &mut writer, 1_000, true);
        let node = *plan.waiting.keys().next().unwrap();
        assert!(plan.pace.seen.contains_key(&(node, None)));
        std::fs::remove_file(file).unwrap();
        cycle(&mut plan, &mut bound, &mut writer, 1_500, true);
        // A coarse clock can return the very same attributes after
        // the editor puts a renamed file back in its old place.
        assert_eq!(plan.pace.quiet(node, None, original, 3_000), Duration::ZERO);
    }

    #[test]
    fn a_finished_scan_releases_the_clocks_of_departed_notes() {
        use crate::folder::{files::faults::Faults, tests::fixture};
        let (_dir, mut writer, _) = fixture();
        let folder = Faults::new();
        let mut bound = Bound::attach(&folder, &mut writer, |_| {}).unwrap();
        let mut plan = Schedule::default();
        let seen = folder.stat(Path::new("")).unwrap();
        for x in 1..=100 {
            let id = NodeId::from_u64(x);
            plan.pace.edit(id, 1_000);
            plan.pace.quiet(id, Some([7; 16]), seen, 1_000);
        }
        cycle(&mut plan, &mut bound, &mut writer, 3_000, true);
        assert!(plan.pace.typing.is_empty());
        assert!(plan.pace.seen.is_empty());
    }

    #[test]
    fn a_skipped_retry_preserves_quiet_but_a_missing_path_does_not() {
        use crate::folder::files::faults::Faults;
        let seen = Faults::new().stat(Path::new("")).unwrap();
        let id = NodeId::from_u64(1);
        let mut pace = Pace::default();
        let notes = BTreeSet::from([id]);
        let old = Some([1; 16]);
        for file in [None, old] {
            pace.quiet(id, file, seen, 0);
        }
        let empty = BTreeSet::new();
        for (missing, expected) in [(&empty, Duration::from_secs(2)), (&notes, Duration::ZERO)] {
            pace.begin_pass();
            pace.finish_pass(&notes, &notes, missing);
            assert_eq!(pace.quiet(id, None, seen, 2_000), expected);
            assert_eq!(pace.quiet(id, old, seen, 2_000), Duration::from_secs(2));
        }
        pace.begin_pass();
        pace.disturbed(id, seen, 3_000);
        pace.finish_pass(&notes, &empty, &empty);
        assert_eq!(pace.quiet(id, None, seen, 4_000), Duration::from_secs(1));
        assert_eq!(pace.quiet(id, old, seen, 4_000), Duration::ZERO);
    }

    #[test]
    fn tree_changes_wake_now_and_repeated_edits_share_one_deadline() {
        use crate::folder::tests::{admit, fixture};
        let (_dir, mut engine, w) = fixture();
        let temp = tempfile::tempdir().unwrap();
        let disk = Disk::open(temp.path()).unwrap();
        let mut run = Run {
            bound: Bound::attach(&disk, &mut engine, |_| {}).unwrap(),
            plan: Schedule {
                next: u64::MAX,
                periodic: u64::MAX,
                ..Schedule::default()
            },
        };
        let connection = engine.connect_folder(|_| false).unwrap();
        let at = |now| Clock { now, wall: None };
        assert!(!run.due(&connection, at(500)));
        admit(&mut engine, &w.get("c0").op, "D1");
        assert!(run.due(&connection, at(500)));
        assert!(run.plan.force && !run.plan.read_all);
        run.plan.force = false;
        run.plan.next = u64::MAX;
        for n in 0..3 {
            let mut op = w.get("t0").op.clone();
            op.intent = deve_model::IntentId::from_u64(3000 + n);
            admit(&mut engine, &op, "D1");
        }
        let doc = NodeId(w.id("c0").0);
        assert!(!run.due(&connection, at(1_000)));
        assert_eq!(run.plan.pace.wake, Some(3_000));
        assert!(!run.due(&connection, at(2_999)));
        assert!(run.due(&connection, at(3_000)));
        assert!(!run.plan.pace.can_publish(doc, 2_999));
        assert!(run.plan.pace.can_publish(doc, 3_000));
    }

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

    #[cfg(target_os = "macos")]
    #[test]
    fn only_the_hosts_own_change_of_ctime_is_exempt_from_quiet() {
        use crate::folder::files::faults::Faults;
        let fs = Faults::new();
        let file = fs
            .create(Path::new("page.md"), b"same", 0o600, None)
            .unwrap();
        let id = NodeId::from_u64(3);
        let old = Some([4; 16]);
        let mut pace = Pace::default();
        let mut sample = publish::Sample {
            digest: Some([5; 32]),
            held: true,
            ..file.into()
        };
        assert_eq!(pace.quiet(id, old, sample, 10), Duration::ZERO);
        sample.seen.ctime.seconds += 1;
        assert_eq!(pace.quiet(id, old, sample, 2010), Duration::from_secs(2));
        sample.before = sample.seen.ctime;
        sample.seen.ctime.seconds += 1;
        assert_eq!(pace.quiet(id, old, sample, 60010), Duration::from_secs(60));
        // A write inside the same HFS+ tick still changes the bytes.
        sample.before = sample.seen.ctime;
        sample.digest = Some([6; 32]);
        assert_eq!(pace.quiet(id, old, sample, 61010), Duration::ZERO);
        // A chmod outside the check also restarts the interval.
        sample.before.seconds += 1;
        sample.seen.ctime.seconds += 2;
        assert_eq!(pace.quiet(id, old, sample, 63010), Duration::ZERO);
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
