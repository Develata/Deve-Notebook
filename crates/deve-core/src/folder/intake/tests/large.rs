//! One insertion per line. The normal case stays small. The three
//! release readings in docs/work/3.md exercise exactly the same job.
use super::*;
use crate::{At, Scope, allocations, folder::tests::configured};
use sha2::{Digest, Sha256};
use std::{num::NonZeroUsize, time::Instant};

struct Turn<'a> {
    engine: &'a mut Engine,
    signed: u64,
}

impl Writer for Turn<'_> {
    fn reader(&self) -> &store::Reader {
        &self.engine.reader
    }

    fn run<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&mut Engine) -> store::Result<T> + Send + 'static,
    ) -> store::Result<T> {
        // Verifying the binding asks for the public key in a separate
        // turn. Only the actual intake signs any operations.
        crate::take_hook_counts();
        let io = self.engine.store.storage_io();
        let live = allocations::start_peak();
        let before = allocations::snapshot();
        let start = Instant::now();
        let result = work(self.engine);
        let held = start.elapsed();
        let after = allocations::snapshot();
        let hooks = crate::take_hook_counts();
        if hooks.signatures == 0 {
            return result;
        }
        assert_eq!(self.signed, 0);
        assert_eq!(hooks.verifications, hooks.signatures);
        self.signed = hooks.signatures;
        let end = self.engine.store.storage_io();
        eprintln!(
            "held={held:?} calls={} allocated={} peak_extra={} writes={} written={} reads={}",
            after.allocations - before.allocations,
            after.bytes - before.bytes,
            after.peak - live,
            end.writes - io.writes,
            end.written_bytes - io.written_bytes,
            end.reads - io.reads,
        );
        result
    }
}

#[test]
fn one_save_many_places() {
    let n = std::env::var("DEVE_SAVE_OPS").map_or(32, |s| s.parse::<usize>().unwrap());
    assert!((1..=Limits::default().ops).contains(&n));
    let dir = tempfile::tempdir().unwrap();
    // The host's default view and judging replica budgets.
    let mut e = configured(
        &dir,
        store::Options {
            replica_budget: 96 << 20,
            ..Default::default()
        },
        72 << 20,
    );
    let w = World::build();
    // Full past walks compare the index with its oracle only in tests.
    // Here they would measure a second, quadratic algorithm.
    e.store.set_shadow_oracle(false);
    admit(&mut e, &w.get("g1").op, "R");
    let fs = files();
    let mut active = start(&mut e, &w, &fs, &"x\n".repeat(n));
    let scope = Scope::Document(doc(&w));
    let _stream = e.subscribe(BranchId::MAIN, scope).unwrap();
    e.view_get(BranchId::MAIN, &At::Tip, scope, None, NonZeroUsize::MAX)
        .unwrap();
    assert!(e.test_cache_state(BranchId::MAIN, scope).unwrap().2);
    let _folder = e.connect_folder(|_| false).unwrap();
    let before = e.reader.live_tip(&[]).unwrap().position;
    let draft = "x\r\n".repeat(n);
    let saved = write_file(&fs, &w, &draft, 3);
    // Fix the intent so that the complete sequence of frames is reproducible.
    fs.draws.borrow_mut().push([0x5d; 16]);
    let mut writer = Turn {
        engine: &mut e,
        signed: 0,
    };
    let taken = active
        .take_save(&mut writer, dir.path(), &saved, Limits::default())
        .unwrap();
    assert!(matches!(taken, Taken::Edited), "{taken:?}");
    assert_eq!(writer.signed, n as u64);
    assert_eq!(
        e.reader.live_tip(&[]).unwrap().position.number,
        before.number + 1
    );
    let frontier = heads(&e, &w);
    assert_eq!(frontier.len(), 1);
    let last = *frontier.iter().next().unwrap();
    let seq = e
        .reader
        .at_cut(|cut| cut.sync_sequence(Target::Doc(doc(&w)), last))
        .unwrap();
    assert_eq!(seq, n as u64); // the original insertion was at zero
    assert_eq!(main(&e, &w), draft);

    let mut digest = Sha256::new();
    e.reader
        .visit_export(|line| {
            if let store::ExportLine::Op { frame, .. } = line {
                digest.update(frame);
            }
            Ok(())
        })
        .unwrap();
    eprintln!("ops={n} signed frames={:x}", digest.finalize());
    e.close().unwrap();
}
