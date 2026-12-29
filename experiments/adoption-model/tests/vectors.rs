//! Generate the two rules-2 bodies in docs/work/adoption-spec.md. Run this
//! test with --nocapture to print the block. No product op codec is used.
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

fn envelope(
    rules: u16,
    doc: Option<Id>,
    branch: [u8; 16],
    signer: Id,
    author: u8,
    grant: Option<Id>,
    intent: u8,
) -> Vec<u8> {
    let mut body = rules.to_be_bytes().to_vec();
    body.extend(bytes(
        "eaeef6fd567c6e27ad54d9418c2902375613c0042d02e349401936ad8f057b79",
    ));
    if let Some(doc) = doc {
        body.push(2);
        body.extend(doc);
    } else {
        body.push(0);
    }
    body.extend(branch);
    body.extend(signer);
    body.extend(actor(author));
    body.push(u8::from(grant.is_some()));
    body.extend(grant.into_iter().flatten());
    body.extend([intent; 16]);
    body
}

fn vectors() -> String {
    // B5 §F, frozen vectors.json. All new intents repeat the row letter.
    let root = bytes("8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c");
    let d1 = bytes("8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394");
    let k = bytes("ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d1");
    let g1 = bytes("60ae65669adf69cac73e2b59e3bc9230c5c2da64f6dc51b95e96ca231478f67e");
    let g2 = bytes("35d3e317a070a5691d62767f76ffab0808783295ca2bc9bfa67eb3c4c2c8ce04");
    let c0 = bytes("978ba57a1dd07380ceed222116e47541eb75b83bb1c74173c6cb9bab06cc429d");
    let t0 = bytes("0aac3d8f8b127b8b6f0cbb7f352c5aaa0e6d104a77efdf3ea7278f5b7a3eb9b4");
    let k1 = bytes("9fca2c8ec1eb3de9f3dd94e822f53458bb87a35bc5cbbd843722c43eddbe12ef");
    let main = [0; 16];
    let b = [b'B'; 16];

    let mut g = envelope(2, None, main, root, 0, None, b'G');
    set(&mut g, [g1, g2]);
    set(&mut g, []);
    g.push(0x11);
    g.extend(d1);
    count(&mut g, 1);
    g.extend(actor(b'P'));
    g.push(1);
    string(&mut g, "P");
    g.extend([1, 0]); // MAIN only
    g.extend(0x0020_u16.to_be_bytes());
    g.extend(0_u64.to_be_bytes());
    g.push(0);
    string(&mut g, "review");

    let mut i = envelope(1, Some(c0), b, k, b'A', Some(g2), b'I');
    set(&mut i, [k1]);
    set(&mut i, []);
    i.push(1);
    i.extend(3_u32.to_be_bytes());
    string(&mut i, "甲🙂乙");

    let mut d = envelope(2, Some(c0), b, d1, b'P', Some(g1), b'D');
    set(&mut d, [op_id(&i)]);
    set(&mut d, []);
    d.push(0x06);
    let mut pieces = [(k1, 0_u32, 1_u32), (op_id(&i), 1, 2)];
    pieces.sort_unstable();
    count(&mut d, pieces.len());
    for (op, from, to) in pieces {
        d.extend(op);
        d.extend(from.to_be_bytes());
        d.extend(to.to_be_bytes());
    }

    let mut r = envelope(2, None, main, d1, b'P', Some(op_id(&g)), b'R');
    set(&mut r, [op_id(&g)]);
    set(&mut r, [op_id(&d)]);
    r.push(0x13);
    r.extend(b);
    set(&mut r, [op_id(&d)]);
    set(&mut r, [c0, t0]);

    let mut out = format!("G {}\nI {}\n", hex(&op_id(&g)), hex(&op_id(&i)));
    for (name, body) in [("D", d), ("R", r)] {
        writeln!(out, "{name} {} ({} bytes)", hex(&op_id(&body)), body.len()).unwrap();
        for chunk in body.chunks(40) {
            writeln!(out, "{}", hex(chunk)).unwrap();
        }
    }
    out
}

#[test]
fn bodies_and_ids_match_the_spec() {
    let block = vectors();
    print!("{block}");
    let spec = include_str!("../../../docs/work/adoption-spec.md");
    let (_, rest) = spec.split_once("```text\nG ").unwrap();
    let (published, _) = rest.split_once("```").unwrap();
    assert_eq!(block, format!("G {published}"));
}
