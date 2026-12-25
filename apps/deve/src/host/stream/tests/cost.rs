//! P6 part 9, item 17. Drive a real run and its session synchronously so that
//! the page vector and the queue, including the handoff, have one counter.
use super::*;
use crate::host::test_probe::{Capture, Count, count, ready};
use deve_core::CommandAnswer;
use deve_ledger::store::{
    CommandSettlement, ReceiptState, Settlement, ViewUpdateFault, with_view_update_fault,
};
use deve_model::request::{EditInput, Splice};
use deve_protocol::{
    limits::HostLimits,
    server::{Input, Session},
};

struct Fixture {
    engine: Engine,
    reads: Reads,
    binding: Binding,
}

impl Fixture {
    fn new(repo: RepoId, engine: Engine) -> Self {
        let generation = engine.delivery_position().generation;
        Self {
            engine,
            reads: Reads::new(ReadLimits::default()).unwrap(),
            binding: Binding {
                instance_hash: ID,
                repo,
                generation,
            },
        }
    }

    fn streams(&mut self) -> Streams<'_> {
        Streams {
            engine: &mut self.engine,
            reads: &mut self.reads,
            binding: &self.binding,
            snapshot_bytes: HostLimits::default().wire.snapshot_bytes,
            units: ReadLimits::default().units.view,
            log: None,
        }
    }
}

fn resume(
    streams: &mut Streams<'_>,
    at: DeliveryPosition,
    scope: StreamScope,
    pushes: u32,
) -> (Session<Capture>, Count) {
    let limits = HostLimits {
        run_pushes: pushes,
        ..Default::default()
    };
    let branch = BranchId::MAIN;
    let version = streams
        .engine
        .stream_resume(branch, core_scope(scope), at)
        .unwrap()
        .unwrap();
    let call = StreamResume {
        branch,
        scope: match scope {
            StreamScope::Tree => wire::Scope::Tree,
            StreamScope::Doc(doc) => wire::Scope::Doc(doc),
        },
        cursor: streams.binding.cursor(branch, scope, at, digest(&version)),
        frontier_fingerprint: digest(&version),
        window_bytes: limits.window_max_bytes,
    };
    let resumed = streams.resume(&call).unwrap().unwrap();
    let text = Outgoing::Call("r", &Call::StreamResume(call)).to_json();
    count(|| {
        let mut session = ready(limits);
        session.receive(1, Input::Text(&text)).unwrap();
        let ticket = session.host_mut().ticket.take().unwrap();
        session.resumed(ticket, Ok(resumed)).unwrap();
        session.take_reply().unwrap();
        session
    })
}

fn bookkeeping(pushes: u32) -> usize {
    let mut limits = HostLimits {
        run_pushes: pushes,
        ..Default::default()
    };
    let total = limits.reservation_bytes();
    // Subtract the other reservations. No zero-length run is admitted.
    limits.run_pushes = 0;
    let bytes = total - limits.reservation_bytes();
    assert_eq!(bytes, 512 * u64::from(pushes));
    bytes as usize
}

fn payload(pages: &[Page]) -> usize {
    pages
        .iter()
        .map(|page| {
            let Page::Push { text, .. } = page else {
                panic!("{page:?}")
            };
            assert_eq!(text.len(), text.capacity());
            text.len()
        })
        .sum()
}

#[test]
fn runs_release_their_pages_on_close_and_failure() {
    let (_dir, repo, at, engine) = grants(17);
    let mut fixture = Fixture::new(repo, engine);
    let mut streams = fixture.streams();
    for n in [1, 2, 3, 16, 17] {
        for fail in [false, true] {
            let (mut session, start) = resume(&mut streams, at, StreamScope::Tree, n);
            let pull = session.host_mut().pull.take().unwrap();
            assert_eq!(pull.pushes, n);
            // Warm the registry and measure the pages in isolation on drop.
            let first = streams.run(&pull).unwrap();
            let (_, freed) = count(|| drop(first));
            let (pages, build) = count(|| streams.run(&pull).unwrap());
            assert_eq!(pages.len(), n as usize);
            let bytes = payload(&pages);
            let slots = pages.capacity() * size_of::<Page>();
            let owned = bytes + slots;
            assert_eq!(freed.net, -(owned as isize));
            assert_eq!(build.net, owned as isize);
            assert!(build.peak >= owned);
            let (_, handoff) = count(|| session.pages(pull.subscription, pages));
            let queued = owned.checked_add_signed(handoff.net).unwrap();
            let peak = owned + handoff.peak;
            assert!(queued >= bytes && peak >= queued);
            let (_, release) = count(|| {
                if fail {
                    session.fail();
                } else {
                    let call = Call::StreamClose(StreamClose {
                        subscription: pull.subscription,
                    });
                    let close = Outgoing::Call("c", &call).to_json();
                    session.receive(2, Input::Text(&close)).unwrap();
                    let reply = session.take_reply().unwrap();
                    assert!(reply.contains(r#""result""#), "{reply}");
                }
            });
            let remaining = queued.checked_add_signed(release.net).unwrap();
            assert!(session.take_push().is_none());
            let (_, end) = count(|| drop(session));
            eprintln!(
                "run={n} fail={fail} payload={bytes} vector={slots} build={build:?} handoff_peak={peak} queued={queued} remaining={remaining} session={} drop={}",
                start.net, end.net
            );
            assert_eq!(start.net + remaining as isize + end.net, 0);
            assert!(remaining <= queued - bytes, "{release:?}");
            assert!(
                peak - bytes <= bookkeeping(n),
                "run={n} handoff={}",
                peak - bytes
            );
        }
    }
}

#[test]
fn a_store_error_drops_the_unfinished_run() {
    let (dir, repo, at, mut engine) = grants(9);
    document(&dir, repo, &mut engine, &[]);
    let mut fixture = Fixture::new(repo, engine);
    let mut streams = fixture.streams();
    let (mut session, _) = resume(&mut streams, at, StreamScope::Tree, 16);
    let pull = session.host_mut().pull.take().unwrap();
    // Nine grants leave the tree alone. Only the creation updates a view.
    let prefix = streams.run(&Pull { pushes: 9, ..pull }).unwrap();
    assert_eq!(prefix.len(), 9);
    let bytes = payload(&prefix);
    let (_, freed) = count(|| drop(prefix));
    let (result, failed) =
        with_view_update_fault(1, ViewUpdateFault::Corrupt, || count(|| streams.run(&pull)));
    eprintln!(
        "failed run after 9 pushes payload={bytes} drop={} failed={failed:?}",
        freed.net
    );
    assert!(
        matches!(
            result,
            Err(StoreError::StoreCorrupt("view update test fault"))
        ),
        "{result:?}"
    );
    assert!(failed.peak >= (-freed.net) as usize);
    assert_eq!(failed.net, 0);
}

// A creation and one commit per edit. Resume just after the creation.
fn document(
    dir: &tempfile::TempDir,
    repo: RepoId,
    engine: &mut Engine,
    edits: &[&str],
) -> (NodeId, DeliveryPosition) {
    let host = DeviceKey::open(&dir.path().join("keys"))
        .unwrap()
        .public_key();
    let session = engine.open_session(host).unwrap();
    let mut doc = NodeId::ROOT;
    let mut heads = Frontier::root();
    let mut pos = 0;
    let mut before = engine.delivery_position();
    for i in 0..=edits.len() {
        let id = 20 + i as u8;
        let base = CommandBase {
            branch: BranchId::MAIN,
            intent: IntentId([id; 16]),
            base: heads,
        };
        let cmd = if i == 0 {
            Command::DocCreate {
                parent: NodeId::ROOT,
                name: "stream",
                base,
            }
        } else {
            let text = edits[i - 1];
            let input = EditInput::Splices(vec![Splice { pos, len: 0, text }]);
            pos += text.chars().count() as u32;
            Command::DocEdit {
                doc,
                base,
                input,
                merge: false,
            }
        };
        let request = RequestV1::command(repo, grant::AUTHOR, cmd.clone()).unwrap();
        let answer = engine.command(&session, [id; 16], &request).unwrap();
        let CommandAnswer::Settled(CommandSettlement::Settled {
            settlement: Settlement::Receipt(r),
            ..
        }) = answer
        else {
            panic!("{answer:?}");
        };
        assert_eq!(r.state, ReceiptState::Committed);
        assert_eq!(r.inline_ops.len() as u64, r.op_count);
        if i == 0 {
            doc = NodeId(r.inline_ops[0].id.0);
            before = engine.delivery_position();
        }
        heads = engine
            .next_base(&cmd, r.inline_ops.iter().map(|op| op.id))
            .unwrap()
            .unwrap();
    }
    (doc, before)
}

// The second insertion takes just over a message after JSON escaping. Its
// first page fits on its own, but cannot fit beside the previous commit.end.
#[test]
fn crossing_content_is_rebuilt_and_its_view_loads_are_counted() {
    let (dir, repo, _, mut engine) = grants(1);
    let insert = "\u{1}".repeat(MESSAGE_BYTES / 6 + 100);
    let (doc, at) = document(&dir, repo, &mut engine, &["x", &insert]);
    let tip = engine.delivery_position().number;
    assert_eq!(tip, at.number + 2);
    engine.close().unwrap();

    let read = |budget, pushes| {
        let store = Store::open(dir.path(), repo, Options::default(), &|| Some(1)).unwrap();
        let device = DeviceKey::open(&dir.path().join("keys")).unwrap();
        let engine = Engine::new(
            store,
            dir.path(),
            budget,
            Box::new(device),
            Box::new(|| Some(1)),
        )
        .unwrap();
        let mut fixture = Fixture::new(repo, engine);
        let mut streams = fixture.streams();
        let (mut session, _) = resume(&mut streams, at, StreamScope::Doc(doc), pushes);
        let start = streams.engine.view_loads();
        let mut sent = Vec::new();
        let mut retry = None;
        let mut content = String::new();
        let (mut turns, mut crossings, mut ends) = (0, 0, 0);
        // The whole history fits the four-MiB window without an ack. Only the
        // message limit can refuse a page here.
        loop {
            let pull = session.host_mut().pull.take().unwrap();
            turns += 1;
            assert!(turns <= 6);
            let before = streams.engine.view_loads();
            let (pages, build) = count(|| streams.run(&pull).unwrap());
            let loads = streams.engine.view_loads() - before;
            let done = matches!(pages.last(), Some(Page::Tip(n)) if *n == tip);
            let parts = &pages[..pages.len() - usize::from(done)];
            let offered = payload(parts);
            let owned = offered + pages.capacity() * size_of::<Page>();
            if let Some(expected) = retry.take() {
                assert!(matches!(&parts[0], Page::Push {text, ..} if *text == expected));
            }
            if offered > MESSAGE_BYTES {
                assert_eq!(pull.bytes, MESSAGE_BYTES);
                let Page::Push { text, .. } = parts.last().unwrap() else {
                    unreachable!()
                };
                assert!((MESSAGE_BYTES - 6..=MESSAGE_BYTES).contains(&text.len()));
                retry = Some(text.clone());
                crossings += 1;
            }
            let (_, handoff) = count(|| session.pages(pull.subscription, pages));
            let queued = owned.checked_add_signed(handoff.net).unwrap();
            let mut taken = 0;
            while let Some(text) = session.take_push() {
                taken += text.len();
                let Ok(deve_model::json::Incoming::Push(mut push)) =
                    deve_model::json::incoming(&text)
                else {
                    panic!("invalid push");
                };
                match &mut push {
                    Push::StreamPart(part) => {
                        let ChangeContent::Text(changes) = &part.content else {
                            unreachable!()
                        };
                        for change in changes {
                            let TextChange::Insert(change) = change else {
                                unreachable!()
                            };
                            assert_eq!(change.pos as usize, content.len());
                            assert_eq!(change.author, grant::AUTHOR);
                            content.push_str(&change.text);
                        }
                    }
                    Push::CommitEnd(end) => {
                        // A fresh registry issues a fresh handle on reopen.
                        end.version.frontier_ref = [0; 16];
                        ends += 1;
                    }
                    _ => panic!("unexpected {}", push.name()),
                }
                sent.push(Outgoing::Push(&push).to_json());
            }
            let peak = owned + handoff.peak;
            let reserved = bookkeeping(pushes);
            assert!(peak >= queued && peak - offered <= reserved);
            eprintln!(
                "budget={budget} run={pushes} turn={turns} loads={loads} offered={offered} owned={owned} build={build:?} handoff_peak={peak} queued={queued} sent={taken}"
            );
            assert_eq!(taken + retry.as_ref().map_or(0, String::len), offered);
            assert!(taken <= MESSAGE_BYTES);
            assert!((taken..=taken + reserved).contains(&queued));
            if done {
                break;
            }
        }
        assert!(retry.is_none());
        let loads = streams.engine.view_loads() - start;
        eprintln!(
            "budget={budget} run={pushes} turns={turns} crossings={crossings} view_loads={loads}"
        );
        assert_eq!(crossings, usize::from(pushes > 1));
        assert_eq!(ends, 2);
        assert_eq!(sent.len(), 5);
        assert!(content.strip_prefix('x') == Some(insert.as_str()));
        fixture.engine.close().unwrap();
        (sent, loads)
    };
    // With no view kept, each of three content parts loads one, as does the
    // refused part. With room, all use the first load. These are fixture counts.
    for (budget, expected) in [(0, (3, 4)), (8 << 20, (1, 1))] {
        let (single, single_loads) = read(budget, 1);
        for pushes in [2, 3, 16, 17] {
            let (run, run_loads) = read(budget, pushes);
            assert!(single == run, "budget={budget} pushes={pushes}");
            assert_eq!((single_loads, run_loads), expected);
        }
    }
}
