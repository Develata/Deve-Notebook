use super::*;

#[test]
fn mixed_versions_do_not_hide_a_supported_successor() {
    let w = World::build();
    let (_da, mut a) = create(Options {
        simulated: &[2, 3],
        ..Default::default()
    });
    let (_db, mut b) = create(Options {
        simulated: &[3],
        ..Default::default()
    });
    put(&mut a, &w, &["g1", "c0", "t0"]);
    let start = capture(&a, 8);
    let sink = capture(&b, 8);
    let done = send(start.plan(&sink).unwrap(), &mut b);
    let mut child = w.get("tX").op.clone();
    child.parents = [w.id("n5")].into();
    child.rules = 3;
    let (id, frame) = wire(&child);
    let n5 = w.get("n5");
    let parent = encode_frame(&n5.body, &n5.signature);
    assert_eq!(
        a.deliver_batch(&[&parent, &frame], &|| None).unwrap(),
        [
            Response::New(State::Admitted),
            Response::New(State::Admitted)
        ]
    );
    let ca = capture(&a, 8);
    let cb = capture(&b, 8);
    assert_eq!(ca.position.number, done.position().number + 1);
    let live = done.follow().unwrap().unwrap();
    assert_eq!(live.totals().0, 1);
    // Discovery may also offer a common ancestor outside K.
    for plan in [&ca.plan(&cb).unwrap(), &live] {
        assert_eq!(plan.skipped(), &BTreeSet::from([2]));
        assert_eq!(plan.pages().last().unwrap().slots.last().unwrap().id, id);
        assert_eq!(plan.position(), ca.position);
    }
    assert!(send(live, &mut b).states.parked);
}

#[test]
fn deferred_row_restarts_at_its_first_admission() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, mut b) = create(Default::default());
    let start = capture(&a, 2);
    let sink = capture(&b, 2);
    let done = send(start.plan(&sink).unwrap(), &mut b);
    drop((start, sink));
    put(&mut a, &w, &["g1"]);
    let boundary = capture(&a, 2).position;
    put(&mut a, &w, &["c0", "t0"]);
    let first = done.follow().unwrap().unwrap();
    assert_eq!(first.position(), boundary);
    assert_eq!(first.totals().0, 1);
    let middle = send(first, &mut b);
    assert_eq!(middle.head_gap, None);
    let second = middle.follow().unwrap().unwrap();
    assert_eq!(second.totals().0, 2);
    let end = send(second, &mut b);
    assert_eq!(end.position(), capture(&a, 2).position);
    assert!(end.follow().unwrap().is_none());
    equal(&a, &b);
    a.close().unwrap();
    let reopened = open(&_da, &[]);
    assert_eq!(capture(&reopened, 2).position, end.position());
    assert!(matches!(
        end.follow(),
        Err(Error::Store(StoreError::StoreStopped))
    ));
}

#[test]
fn equal_counts_do_not_hide_different_ids() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, mut b) = create(Default::default());
    let mut missing = None;
    for (store, offset) in [(&mut a, 0), (&mut b, 1)] {
        store.set_shadow_oracle(false);
        put(store, &w, &["g1", "c0", "t0"]);
        let frames = (0..256)
            .map(|i| {
                let mut op = w.get("tX").op.clone();
                op.intent = IntentId::from_u64(10_000 + offset + i);
                wire(&op)
            })
            .collect::<Vec<_>>();
        missing.get_or_insert(frames[0].0);
        let batch = frames.iter().map(|(_, f)| f.as_slice()).collect::<Vec<_>>();
        assert_eq!(
            store.deliver_batch(&batch, &|| None).unwrap(),
            vec![Response::New(State::Admitted); 256]
        );
    }
    let ca = capture(&a, 256);
    let cb = capture(&b, 256);
    assert_eq!(ca.heads.len(), 258);
    assert_eq!(cb.heads.len(), 258);
    let result = ca.compare(&cb).unwrap();
    assert_eq!(result.sent_heads, 256);
    assert_eq!(
        result
            .residual
            .iter()
            .map(|pair| pair.1)
            .collect::<Vec<_>>(),
        [missing.unwrap()]
    );
}

#[test]
fn capture_budget_never_returns_partial_covers() {
    let w = World::build();
    let (_dir, mut s) = create(Default::default());
    put(&mut s, &w, &["g1", "g2", "c0", "t0", "tX"]);
    let all = capture(&s, 256);
    let mut outcomes = [false; 2];
    for scratch in (4096..=12288).step_by(128) {
        match Cut::capture(
            &s.reader(),
            Limits {
                scratch,
                ..Default::default()
            },
        ) {
            Err(Error::Limit) => outcomes[0] = true,
            Ok(cut) => {
                assert_eq!(cut.covers, all.covers);
                assert_eq!(cut.heads, all.heads);
                outcomes[1] = true;
            }
            Err(e) => panic!("{e}"),
        }
    }
    assert_eq!(outcomes, [true; 2]);
}

#[test]
fn residual_budget_never_returns_a_partial_history() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, b) = create(Default::default());
    let ids = chain(&mut a, &w, 6, 0);
    let receiver = capture(&b, 256);
    let mut outcomes = [false; 2];
    for scratch in (9216..=32768).step_by(256) {
        let source = Cut::capture(
            &a.reader(),
            Limits {
                scratch,
                ..Default::default()
            },
        )
        .unwrap();
        match source.compare(&receiver) {
            Err(Error::Limit) => outcomes[0] = true,
            Ok(result) => {
                assert_eq!(
                    result
                        .residual
                        .iter()
                        .map(|pair| pair.1)
                        .collect::<Vec<_>>(),
                    ids
                );
                outcomes[1] = true;
            }
            Err(e) => panic!("{e}"),
        }
    }
    assert_eq!(outcomes, [true; 2]);
}
