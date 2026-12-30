//! Generate the connected signed examples in §2 without the product codec.
//! Run with --nocapture to print body hex, ID and detached signature.
use std::fmt::Write;

// This existing test dependency exposes untagged SHA-256.
use deve_model::request::record_checksum as sha256;

type Id = [u8; 32];

fn bytes(hex: &str) -> Id {
    assert_eq!(hex.len(), 64);
    std::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
}

fn op_id(body: &[u8]) -> Id {
    sha256(&[b"deve-notebook.op-id\0", body].concat())
}

fn hex(data: &[u8]) -> String {
    let mut out = String::with_capacity(2 * data.len());
    for byte in data {
        write!(out, "{byte:02x}").unwrap();
    }
    out
}

fn count(body: &mut Vec<u8>, len: usize) {
    body.extend(u32::try_from(len).unwrap().to_be_bytes());
}

fn string(body: &mut Vec<u8>, s: &str) {
    count(body, s.len());
    body.extend(s.as_bytes());
}

fn set<const N: usize>(body: &mut Vec<u8>, mut ids: [Id; N]) {
    count(body, N);
    ids.sort_unstable();
    for id in ids {
        body.extend(id);
    }
}

fn actor(name: u8) -> Id {
    let mut id = [0; 32];
    id[0] = name;
    id
}

#[derive(Clone, Copy)]
enum Line {
    Old([u8; 16]),
    Fork(Id),
    Fresh,
}
const MAIN: Line = Line::Old([0; 16]);
const B: Line = Line::Old([b'B'; 16]);

impl Line {
    fn write(self, body: &mut Vec<u8>) {
        match self {
            Line::Old(b) => {
                body.push(0);
                body.extend(b);
            }
            Line::Fork(i) => {
                body.push(1);
                body.extend(i);
            }
            Line::Fresh => body.push(2),
        }
    }
}

fn header(target: u8, line: Line, signer: Id, grant: Option<Id>, intent: u8) -> Vec<u8> {
    let mut body = 2_u16.to_be_bytes().to_vec();
    body.extend(bytes(
        "eaeef6fd567c6e27ad54d9418c2902375613c0042d02e349401936ad8f057b79",
    ));
    body.push(target);
    line.write(&mut body);
    body.extend(signer);
    body.extend(actor(if grant.is_some() { b'P' } else { 0 }));
    body.push(u8::from(grant.is_some()));
    body.extend(grant.into_iter().flatten());
    body.extend([intent; 16]);
    body
}

fn receipt(mut body: Vec<u8>, source: Line, head: Id) -> Vec<u8> {
    body.push(0x13);
    source.write(&mut body);
    set(&mut body, [head]);
    body
}

fn group(body: &mut Vec<u8>, doc: Option<Id>, parent: Id, n: usize) {
    if let Some(d) = doc {
        body.push(2);
        body.extend(d);
    } else {
        body.push(1);
    }
    set(body, [parent]);
    count(body, n);
}

fn fixtures() -> Vec<(&'static str, Vec<u8>)> {
    let root = bytes("8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c");
    let d1 = bytes("8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394");
    let k = bytes("ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d1");
    let g1 = bytes("60ae65669adf69cac73e2b59e3bc9230c5c2da64f6dc51b95e96ca231478f67e");
    let g2 = bytes("35d3e317a070a5691d62767f76ffab0808783295ca2bc9bfa67eb3c4c2c8ce04");
    let c0 = bytes("978ba57a1dd07380ceed222116e47541eb75b83bb1c74173c6cb9bab06cc429d");
    let k1 = bytes("9fca2c8ec1eb3de9f3dd94e822f53458bb87a35bc5cbbd843722c43eddbe12ef");

    let t0 = bytes("0aac3d8f8b127b8b6f0cbb7f352c5aaa0e6d104a77efdf3ea7278f5b7a3eb9b4");
    let grant = |mut body: Vec<u8>, scope: Option<Id>, caps: u16| {
        set(&mut body, []);
        body.push(0x11);
        body.extend(d1);
        count(&mut body, 1);
        body.extend(actor(b'P'));
        body.push(1);
        string(&mut body, "P");
        if let Some(id) = scope {
            body.extend([0, 4]);
            set(&mut body, [id]);
        } else {
            body.extend([1, 3]);
        }
        body.extend(caps.to_be_bytes());
        body.extend(0_u64.to_be_bytes());
        body.push(0);
        string(&mut body, "review");
        body
    };
    let mut g = header(0, MAIN, root, None, b'G');
    set(&mut g, [g1, g2]);
    let g = grant(g, None, 0x003f);
    let owner = Some(op_id(&g));

    // The dependency and payload are both v1. Keep its original 16-byte line.
    let mut i = 1_u16.to_be_bytes().to_vec();
    i.extend(&g[2..34]);
    i.push(2);
    i.extend(c0);
    i.extend([b'B'; 16]);
    i.extend(k);
    i.extend(actor(b'A'));
    i.push(1);
    i.extend(g2);
    i.extend([b'I'; 16]);
    set(&mut i, [k1]);
    set(&mut i, []);
    i.push(1);
    count(&mut i, 3);
    string(&mut i, "甲🙂乙");

    let mut d = header(3, B, d1, Some(g1), b'D');
    set(&mut d, []);
    set(&mut d, []);
    d.push(6);
    count(&mut d, 1);
    group(&mut d, Some(c0), op_id(&i), 2);
    let mut masks = [(k1, 0, 1), (op_id(&i), 1, 2)];
    masks.sort_unstable();
    for (id, lo, hi) in masks {
        d.push(2);
        d.extend(id);
        count(&mut d, lo);
        count(&mut d, hi);
    }
    assert_eq!(d.len(), 178 + 41 + 32 + 2 * 41);
    let mut r = header(0, MAIN, d1, owner, b'R');
    set(&mut r, [op_id(&g)]);
    set(&mut r, [op_id(&d)]);
    let r = receipt(r, B, op_id(&d));

    let mut f = header(0, Line::Fresh, d1, owner, b'F');
    set(&mut f, [op_id(&r)]);
    set(&mut f, []);
    let f = receipt(f, MAIN, t0);
    let fork = Line::Fork(op_id(&f));
    let mut h = header(0, MAIN, root, None, b'H');
    set(&mut h, [op_id(&g)]);
    let h = grant(h, Some(op_id(&f)), 0x0004);

    let mut u = header(3, fork, d1, owner, b'U');
    set(&mut u, []);
    set(&mut u, [op_id(&f)]);
    u.push(6);
    count(&mut u, 2);
    for (doc, parent, intent) in [(None, c0, 6_u128), (Some(c0), t0, 7)] {
        group(&mut u, doc, parent, 1);
        u.push(0);
        u.extend(actor(b'P'));
        u.extend(intent.to_be_bytes());
    }
    assert_eq!(u.len(), 194 + 32 + 9 + 41 + 2 * 32 + 2 * 49);

    let mut c = header(3, fork, d1, owner, b'C');
    set(&mut c, []);
    set(&mut c, []);
    c.push(6);
    count(&mut c, 1);
    group(&mut c, None, op_id(&u), 1);
    c.push(1);
    count(&mut c, 1);
    c.extend(op_id(&u));
    count(&mut c, 0);
    let mut e = header(3, fork, d1, Some(op_id(&h)), b'E');
    set(&mut e, []);
    set(&mut e, [op_id(&c), op_id(&h)]);
    e.push(6);
    count(&mut e, 1);
    group(&mut e, Some(c0), op_id(&u), 1);
    e.push(1);
    count(&mut e, 1);
    e.extend(op_id(&u));
    count(&mut e, 1);

    let mut t = header(0, fork, d1, owner, b'T');
    set(&mut t, [op_id(&h), op_id(&f)]);
    set(&mut t, [op_id(&e)]);
    let t = receipt(t, MAIN, op_id(&r));
    let mut x = header(0, MAIN, d1, owner, b'X');
    set(&mut x, [op_id(&t)]);
    set(&mut x, []);
    let x = receipt(x, fork, op_id(&t));
    vec![
        ("G", g),
        ("I", i),
        ("D", d),
        ("R", r),
        ("F", f),
        ("H", h),
        ("U", u),
        ("C", c),
        ("E", e),
        ("T", t),
        ("X", x),
    ]
}
#[test]
fn bodies_and_ids_match_the_spec() {
    let published = include_str!("rules2-vectors.txt");
    let spec = include_str!("../../../docs/work/adoption-spec.md");
    let mut rows = published.lines();
    for (label, body) in fixtures() {
        let id = hex(&op_id(&body));
        let row_start = format!("| {label} | {} | {} |", body.len(), &id[..10]);
        assert!(spec.lines().any(|line| line.starts_with(&row_start)));
        let data = hex(&body);
        println!("VECTOR {label} {id} {data}");
        let mut row = rows.next().unwrap().split_whitespace();
        assert_eq!(row.next(), Some(label));
        assert_eq!(row.next(), Some(id.as_str()));
        assert_eq!(row.next(), Some(data.as_str()));
        let signature = row.next().unwrap();
        assert_eq!(signature.len(), 128);
        assert!(row.next().is_none());
        println!("SIGNATURE {label} {signature}");
    }
    assert!(rows.next().is_none());
    assert_eq!(
        hex(&sha256(published.as_bytes())),
        "7afc79170101ed4df1fd6a44fab21cd4f3dacdb5d8834df8a59ae7d2fdaf8d32"
    );
}

#[test]
fn exact_body_limit_and_first_refused_key() {
    const MAX: usize = 1 << 20;
    // One document, one parent, no extra evidence. Address the
    // controls in earlier decisions by increasing event ID.
    let mut body = header(3, MAIN, [1; 32], Some([2; 32]), b'L');
    set(&mut body, []);
    set(&mut body, []);
    body.push(6);
    count(&mut body, 1);
    let doc = Some([3; 32]);
    let parent = [4; 32];
    let prefix = body.clone();
    group(&mut body, doc, parent, 1);
    assert_eq!(body.len(), 251);
    assert_eq!(body.len() + 49 * 21384 + 5 + 36 * 14, MAX);
    body.push(1);
    let count_at = body.len();
    count(&mut body, 29120);
    for i in 0..29120 {
        body.extend([5; 28]);
        count(&mut body, i);
        count(&mut body, 0);
    }
    assert_eq!(body.len(), MAX);
    body[count_at..count_at + 4].copy_from_slice(&29121_u32.to_be_bytes());
    body.extend([5; 28]);
    count(&mut body, 29120);
    count(&mut body, 0);
    assert!(body.len() > MAX);
    let undo = |out: &mut Vec<u8>, intent: u128| {
        out.push(0);
        out.extend(actor(b'P'));
        out.extend(intent.to_be_bytes());
    };
    for (target, limit) in [(doc, 21394), (None, 21395)] {
        let mut keys = prefix.clone();
        group(&mut keys, target, parent, limit);
        let at = keys.len() - 4;
        for i in 0..limit {
            undo(&mut keys, i as u128);
        }
        assert!(keys.len() <= MAX);
        keys[at..at + 4].copy_from_slice(&(limit as u32 + 1).to_be_bytes());
        undo(&mut keys, limit as u128);
        assert!(keys.len() > MAX);
    }
    let mut docs = prefix;
    let at = docs.len() - 4;
    for n in 1..=8594_u32 {
        let mut id = [0; 32];
        id[28..].copy_from_slice(&n.to_be_bytes());
        docs[at..at + 4].copy_from_slice(&n.to_be_bytes());
        group(&mut docs, Some(id), parent, 1);
        undo(&mut docs, 0);
        assert_eq!(docs.len() <= MAX, n <= 8593);
    }
}
