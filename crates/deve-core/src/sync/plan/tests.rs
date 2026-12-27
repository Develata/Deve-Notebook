use super::*;
use crate::support::World;
use crate::sync::tests::{capture, create, put};

#[test]
fn inclusive_hint_limits() {
    let w = World::build();
    let (_dir, mut s) = create(Default::default());
    put(&mut s, &w, &["tX", "n3"]);
    for (bitmap, exceptions) in [(3, 2), (3, 1), (2, 2)] {
        let cut = Cut::capture(
            &s.reader(),
            Limits {
                bitmap,
                exceptions,
                ..Default::default()
            },
        )
        .unwrap();
        let hint = cut
            .hint(&Frontier::root(), &mut Budget::new(64 << 20))
            .unwrap();
        if bitmap == 2 {
            assert!(cut.pending.is_none() && hint.is_none());
        } else {
            let bloom = hint.unwrap();
            assert_eq!(bloom.bits.len(), 3);
            assert_eq!(bloom.exceptions.is_some(), exceptions == 2);
            assert!(bloom.contains(w.id("tX")) && bloom.contains(w.id("n3")));
        }
    }
}

#[test]
fn inclusive_page_bytes() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, b) = create(Default::default());
    put(&mut a, &w, &["g1", "c0"]);
    let total = capture(&a, 2).plan(&capture(&b, 2)).unwrap().totals().1 as usize;
    for (bytes, pages) in [(total - 1, 2), (total, 1)] {
        let limits = Limits {
            bytes,
            ..Default::default()
        };
        let ca = Cut::capture(&a.reader(), limits).unwrap();
        let cb = Cut::capture(&b.reader(), limits).unwrap();
        assert_eq!(ca.plan(&cb).unwrap().pages.len(), pages);
    }
}

#[test]
fn map_sizes_salt_and_fallback() {
    assert_eq!(
        positions([0; 16], OpId([0; 32]), 10).collect::<Vec<_>>(),
        [63, 53, 44, 75, 30, 40, 71]
    );
    let w = World::build();
    let (_dir, mut s) = create(Default::default());
    let zero = capture(&s, 2);
    let empty = zero
        .hint(&Frontier::root(), &mut Budget::new(64 << 20))
        .unwrap()
        .unwrap();
    assert!(empty.bits.is_empty() && !empty.contains(w.id("g1")));
    put(&mut s, &w, &["g1", "tX", "n3"]);
    let cut = capture(&s, 2);
    let bloom = cut
        .hint(&Frontier::root(), &mut Budget::new(64 << 20))
        .unwrap()
        .unwrap();
    assert_ne!(
        bloom.salt,
        cut.hint(&Frontier::root(), &mut Budget::new(64 << 20))
            .unwrap()
            .unwrap()
            .salt
    );
    assert_eq!(bloom.bits.len(), 4);
    assert_eq!(bloom.exceptions.unwrap().len(), 2);
    for n in ["g1", "tX", "n3"] {
        assert!(bloom.contains(w.id(n)));
    }
    let mut limits = Limits {
        exceptions: 1,
        bitmap: 4,
        ..Default::default()
    };
    for bytes in [4, 3, 1] {
        limits.bitmap = bytes;
        let c = Cut::capture(&s.reader(), limits).unwrap();
        let hint = c
            .hint(&Frontier::root(), &mut Budget::new(64 << 20))
            .unwrap();
        if bytes == 4 {
            assert!(hint.unwrap().exceptions.is_none());
        } else {
            assert!(hint.is_none());
        }
    }
}

#[test]
fn marks_cross_listed_and_filtered_vertices() {
    let [a, b, c, d] = [1, 2, 3, 4].map(OpId::from_u64);
    for exceptions in [Some([b].as_slice()), None] {
        let mut marked = BTreeSet::new();
        for (id, parent, expected) in [
            (a, None, Mode::Direct),
            (b, Some(a), Mode::Exact),
            (c, Some(b), Mode::Direct),
            (d, Some(c), Mode::Direct),
        ] {
            let mode = choose(Some(id != a), exceptions, &mut marked, id, parent.iter());
            assert_eq!(
                mode,
                if id != a && exceptions.is_none() {
                    Mode::Exact
                } else {
                    expected
                }
            );
        }
    }
}

#[test]
fn byte_and_slot_bounds_charge_even_echoes() {
    let w = World::build();
    let (_dir, mut s) = create(Default::default());
    let (_other, mut r) = create(Default::default());
    put(&mut s, &w, &["g1", "c0", "t0", "tX", "g7"]);
    let receiver = capture(&r, 2);
    let initial = capture(&s, 2);
    let p = initial.plan(&receiver).unwrap();
    assert_eq!(p.pages.len(), 3);
    assert_eq!(p.totals().0, 5);
    let biggest = p
        .pages
        .iter()
        .flat_map(|p| &p.slots)
        .map(|s| s.bytes)
        .max()
        .unwrap();
    let bound = |store: &store::Store, bytes| {
        Cut::capture(
            &store.reader(),
            Limits {
                bytes,
                ..Default::default()
            },
        )
        .unwrap()
    };
    assert!(matches!(
        bound(&s, biggest - 1).plan(&bound(&r, biggest - 1)),
        Err(Error::Limit)
    ));
    let source = bound(&s, biggest);
    let receiver = bound(&r, biggest);
    let exact = source
        .ordered(
            &receiver,
            source.compare(&receiver).unwrap(),
            Some(&[]),
            |_| Some(true),
        )
        .unwrap();
    assert_eq!(exact.totals(), p.totals());
    assert!(exact.pages.len() > 1);
    assert_eq!(exact.requests(0).unwrap()[0].id, w.id("g1"));
    put(&mut r, &w, &["g1", "c0", "t0", "tX", "g7"]);
    for (i, page) in exact.pages.iter().enumerate() {
        assert!(page.bytes <= biggest && !page.slots.is_empty());
        assert!(exact.requests(i).unwrap().is_empty());
    }
    assert_eq!(source.plan(&bound(&r, biggest)).unwrap().totals(), (0, 0));
}
