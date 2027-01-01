use super::*;
use crate::support::{World, actor, key, repo, seed};
use deve_ledger::{
    Descriptor, Response, State, encode, encode_frame, op_id, sign_op, store::Store,
};

thread_local! {
    pub(super) static SOURCES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

type Scalar = (char, OpId, u32, ActorId);

fn check(view: &TextView, expected: &[Scalar], start: usize, limit: usize) {
    let end = expected.len().min(start.saturating_add(limit));
    let (page, next) = document_page(view, start, limit).unwrap();
    assert_eq!(next, (end < expected.len()).then_some(end));
    for [left, right] in page.runs.array_windows() {
        assert!(left.op != right.op || left.offset + left.len != right.offset);
    }
    let mut chars = page.text.chars();
    let mut got = vec![];
    for r in page.runs {
        assert_ne!(r.len, 0);
        for offset in r.offset..r.offset + r.len {
            got.push((chars.next().unwrap(), r.op, offset, r.author));
        }
    }
    assert!(chars.next().is_none());
    assert_eq!(got, expected[start..end]);
}

#[test]
fn paging_seeks_to_the_first_source_and_preserves_scalar_ids() {
    let dir = tempfile::tempdir().unwrap();
    let w = World::build();
    let descriptor = Descriptor {
        root_key: key("R"),
        nonce: [0; 16],
    };
    let clock = || Some(0);
    let mut store = Store::create(
        dir.path(),
        &descriptor,
        repo("R1"),
        Default::default(),
        &clock,
    )
    .unwrap();
    for name in ["g1", "c0"] {
        let f = w.get(name);
        assert_eq!(
            store
                .deliver(&encode_frame(&f.body, &f.signature), &clock)
                .unwrap(),
            Response::New(State::Admitted)
        );
    }
    let doc = NodeId(w.id("c0").0);
    let mut frames = Vec::new();
    let mut parent: Option<OpId> = None;
    let mut insert = |pos, text: &str| {
        let i = frames.len();
        let mut op = w.get(if i == 0 { "t0" } else { "tX" }).op.clone();
        if let Some(id) = parent {
            op.parents = Frontier::from([id]);
        }
        op.intent = IntentId::from_u64(i as u64 + 10_000);
        op.author = actor(if i.is_multiple_of(2) { "P" } else { "E" });
        op.payload = Payload::Insert {
            pos,
            text: text.into(),
        };
        let body = encode(&op);
        let id = op_id(&body);
        frames.push(encode_frame(&body, &sign_op(&seed("D1"), &body)));
        parent = Some(id);
        (id, op.author)
    };
    let mut expected: Vec<_> = (0..257)
        .map(|pos| {
            let (id, author) = insert(pos, "同");
            ('同', id, 0, author)
        })
        .collect();
    let extra = "甲\r\ne\u{301}🦀";
    let (id, author) = insert(126, extra);
    for batch in frames.chunks(256) {
        let input = batch.iter().map(Vec::as_slice).collect::<Vec<_>>();
        let answers = store.deliver_batch(&input, &clock).unwrap();
        assert_eq!(answers.len(), input.len());
        for answer in answers {
            assert_eq!(answer, Response::New(State::Admitted));
        }
    }
    let read = |id: OpId| {
        store
            .reader()
            .text_view(doc, &[id].into(), BranchId::MAIN)
            .unwrap()
            .unwrap()
            .0
    };

    // A historical cut with one source for each scalar, including across
    // the admission batch boundary. No lookahead into the next page.
    let before = read(expected.last().unwrap().1);
    SOURCES.set(0);
    for start in (0..expected.len()).step_by(7) {
        check(&before, &expected, start, 7);
    }
    assert_eq!(SOURCES.get(), expected.len());

    let after = read(id);
    expected.splice(
        126..126,
        extra
            .chars()
            .enumerate()
            .map(|(j, c)| (c, id, j as u32, author)),
    );
    let end = expected.len();
    for start in [0, 125, 126, 127, 128, 130, 131, 132, end - 1, end] {
        for limit in [0, 1, 2, 7, usize::MAX] {
            check(&after, &expected, start, limit);
        }
    }
    assert_eq!(document_page(&after, end + 1, 1), None);
    assert_eq!(document_page(&after, usize::MAX, usize::MAX), None);
}
