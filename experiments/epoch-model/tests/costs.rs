//! Byte arithmetic on paper layouts. No allocator or timing measurements.
#[test]
fn counted_text_rows() {
    // One direct edge, one byte of inserted text. All fields except
    // those named here are common (ops header, indexes, requests).
    let key = 33 + 8;
    let old = key + 1 + 4 + 141 + 32 + 32 + 32 + 8 + 1 + 64;
    let remote = key + 1 + 32 + 32;
    let columns = remote + 32 + 32 + 32 + 16 + 8 + 32 + 8 + 1;
    assert_eq!((old, remote, columns), (356, 106, 267));
    for (n, offsite, local) in [
        (166296, 41574000, 14800344),
        (160700, 40175000, 14302300),
        (33500, 8375000, 2981500),
    ] {
        assert_eq!((old - remote) * n, offsite);
        assert_eq!((old - columns) * n, local);
        println!("{n} eligible old rows: C0 saves {offsite}, C2 saves {local} bytes");
    }
    // One single-byte omission can cost more than it saves.
    let saving = |scalars: i32, omitted_bytes: i32| omitted_bytes - 4 - (scalars + 7) / 8;
    assert_eq!(saving(1, 1), -4);
    assert_eq!(saving(80, 80), 66);
}
