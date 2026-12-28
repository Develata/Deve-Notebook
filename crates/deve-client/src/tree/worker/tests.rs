use super::*;
use crate::shell::tests::complete;

#[test]
fn a_reconnect_waits_for_a_publication_in_progress() {
    let mut book = Book {
        loaded: true,
        ..Book::default()
    };
    book.pending.insert([1; 16], (None, 0));
    let commands = Commands {
        state: Arc::new(Mutex::new(book)),
        jobs: Mutex::new(None),
        stopped: watch::channel(()).1,
    };
    assert!(!commands.checking());
    commands.connected();
    assert!(commands.checking());
    let b = crate::backup::example();
    assert!(matches!(commands.first(b.key, &b.store), Due::Loading));
}

#[test]
fn status_blocks_only_for_one_pause_and_never_permits_a_send() {
    use std::time::Duration;
    crate::tree::with_given(|hub, row| {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(async {
                let ledger = hub.commands.get().unwrap();
                let next = || ledger.first(row.key, &row.store);
                assert!(matches!(next(), Due::Ready(_, Route::Send)));
                ledger.connected();
                assert!(ledger.checking());
                for ms in [100, 200, 400] {
                    assert!(matches!(next(), Due::Ready(_, Route::Status)));
                    ledger.retry_question(&row, "ResourceExhausted:Versions".into());
                    let Due::Paused(at) = next() else {
                        panic!("sent without an answer")
                    };
                    assert_eq!(at - Instant::now(), Duration::from_millis(ms));
                    assert_eq!(ledger.checking(), ms == 100);
                    tokio::time::advance(Duration::from_millis(ms)).await;
                    assert!(!ledger.checking());
                }
                assert!(matches!(next(), Due::Ready(_, Route::Status)));
                ledger.answered(row.id);
                assert!(matches!(next(), Due::Ready(_, Route::Send)));
            });
    });
}

#[test]
fn an_abandon_in_flight_at_hello_still_needs_its_question() {
    crate::tree::with_given(|hub, row| {
        let commands = hub.commands.get().unwrap();
        // Stop at the same state as a posted abandon whose disk job
        // has yet to return. Only the old connection may skip it.
        let book = &commands.state;
        book.lock()
            .unwrap()
            .slots
            .get_mut(&row.id)
            .unwrap()
            .changing = Some(Pending::Abandon);
        assert!(!commands.checking());
        commands.connected();
        assert!(commands.checking());
        {
            let mut book = book.lock().unwrap();
            let slot = book.slots.get_mut(&row.id).unwrap();
            slot.row.state = TreeState::Abandoned;
            slot.completed(&TreeState::Abandoned);
            book.index(row.id);
        }
        assert!(matches!(
            commands.first(row.key, &row.store),
            Due::Ready(_, Route::Status)
        ));
        commands.answered(row.id);
        assert!(!commands.checking());
    });
}

#[test]
fn final_questions_are_due_once_per_hello() {
    crate::tree::with_given(|hub, row| {
        let commands = hub.commands.get().unwrap();
        let next = || commands.first(row.key, &row.store);
        commands.abandon(row.id).unwrap();
        complete(commands.flush()).unwrap();
        assert!(!commands.busy());
        assert!(matches!(next(), Due::Idle));

        // No live stream contributes to busy(). The next connection
        // still owes its question, even if the handle has gone.
        commands.state.lock().unwrap().port = Weak::new();
        for _ in 0..3 {
            commands.connected();
            assert!(commands.busy());
            assert!(commands.checking());
            assert!(matches!(next(), Due::Ready(r, Route::Status) if r.id==row.id));
            commands.defer(row.id, "ClientProtocol".into());
            assert!(matches!(next(), Due::Idle));
            assert!(!commands.checking());
            assert!(!commands.busy());
        }
    });
}

#[test]
fn retained_abandonments_stay_off_the_active_queue() {
    crate::tree::with_given(|hub, row| {
        let commands = hub.commands.get().unwrap();
        commands.abandon(row.id).unwrap();
        complete(commands.flush()).unwrap();
        {
            let mut book = commands.state.lock().unwrap();
            let generation = Some(book.generation);
            for seq in 2..=1025 {
                book.insert(
                    TreeEntry {
                        seq,
                        id: u128::from(seq).to_be_bytes(),
                        state: TreeState::Abandoned,
                        ..*row.clone()
                    },
                    generation,
                );
            }
            assert_eq!(book.slots.len(), 1025);
            assert!(book.active.is_empty());
        }
        commands.connected();
        for seq in 1..=1025 {
            let Due::Ready(r, Route::Status) = commands.first(row.key, &row.store) else {
                panic!("missing question {seq}")
            };
            assert_eq!(r.seq, seq);
            commands.defer(r.id, "ClientProtocol".into());
        }
        assert!(matches!(commands.first(row.key, &row.store), Due::Idle));
        assert!(!commands.busy());
        let book = commands.state.lock().unwrap();
        assert_eq!(book.slots.len(), 1025);
        assert!(book.active.is_empty());
    });
}

#[test]
fn delayed_finals_leave_the_stream_free_after_the_first_pause() {
    use std::time::Duration;
    crate::tree::with_given(|hub, row| {
        let commands = hub.commands.get().unwrap();
        commands.abandon(row.id).unwrap();
        complete(commands.flush()).unwrap();
        commands.connected();
        // The second file arrives from inventory after the hello.
        let other = TreeEntry {
            seq: 2,
            id: [42; 16],
            state: TreeState::Abandoned,
            ..*row.clone()
        };
        commands.state.lock().unwrap().insert(other.clone(), None);
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(async {
                let next = || commands.first(row.key, &row.store);
                let retry = |id| {
                    let Due::Ready(r, Route::Status) = next() else {
                        panic!("missing final question")
                    };
                    assert_eq!(r.id, id);
                    commands.retry_question(&r, "ResourceExhausted:Versions".into());
                };
                retry(row.id);
                tokio::time::advance(Duration::from_millis(50)).await;
                retry(other.id);
                assert!(matches!(next(), Due::Paused(_)));
                tokio::time::advance(Duration::from_millis(50)).await;
                retry(row.id);
                assert!(commands.checking());
                tokio::time::advance(Duration::from_millis(50)).await;
                assert!(!commands.checking());
                retry(other.id);
                assert!(matches!(next(), Due::Paused(_)));
                commands.prompt_questions();
                assert!(!commands.checking());
                assert!(matches!(next(), Due::Ready(r, Route::Status) if r.id == row.id));
                commands.defer(row.id, "ClientProtocol".into());
                assert!(matches!(next(), Due::Ready(r, Route::Status) if r.id == other.id));
                commands.defer(other.id, "ClientProtocol".into());
                assert!(matches!(next(), Due::Idle));
                assert!(!commands.busy());
            });
    });
}

#[test]
fn a_changed_store_retires_the_final_question_without_an_answer() {
    crate::tree::with_given(|hub, row| {
        let commands = hub.commands.get().unwrap();
        commands.abandon(row.id).unwrap();
        complete(commands.flush()).unwrap();
        commands.connected();
        let next = || commands.first(row.key, &Bytes(vec![]));
        assert!(matches!(
            next(),
            Due::Ready(_, Route::End(TreeState::Unknown))
        ));
        commands.finish(row.id, TreeState::Unknown);
        assert!(matches!(next(), Due::Idle));
        complete(commands.flush()).unwrap();
        assert!(!commands.busy());
        assert!(!commands.checking());
    });
}
