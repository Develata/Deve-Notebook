//! Independent record vectors. The test reads structured inputs and
//! expected bytes, never the program that generated the vectors.
#![cfg(feature = "store")]

mod common;
mod support;

use deve_ledger::store::codec::*;
use deve_model::{CharId, NodeId, OpId, SignerKey, Target};
use serde_json::Value;
use sha2::{Digest, Sha256};
use support::{unhex, unhex_array};

fn array(v: &Value) -> &[Value] {
    v.as_array().unwrap()
}
#[track_caller]
fn string(v: &Value) -> &str {
    v.as_str().unwrap()
}
#[track_caller]
fn number(v: &Value) -> u64 {
    v.as_u64().unwrap()
}
fn small(v: &Value) -> u32 {
    number(v).try_into().unwrap()
}
fn raw<const N: usize>(v: &Value) -> [u8; N] {
    unhex_array(string(v))
}
fn op(v: &Value) -> OpId {
    OpId(raw(v))
}
fn ids(v: &Value) -> Vec<OpId> {
    array(v).iter().map(op).collect()
}
fn flag(v: &Value) -> bool {
    v.as_bool().unwrap()
}

fn fixture(label: &str) -> [u8; 32] {
    Sha256::digest(format!("fixture:{label}")).into()
}

fn target(v: &Value) -> Target {
    match raw::<33>(v) {
        [0, n @ ..] if n == [0; 32] => Target::Repository,
        [1, n @ ..] if n == [0; 32] => Target::Tree,
        [2, n @ ..] => Target::Doc(NodeId(n)),
        d => panic!("unknown DAG {d:?}"),
    }
}

fn anchor(v: &Value) -> Anchor {
    match string(&v[0]) {
        "start" => Anchor::Start,
        "end" => Anchor::End,
        "char" => Anchor::Char(CharId {
            op: op(&v[1]),
            offset: small(&v[2]),
        }),
        a => panic!("unknown anchor {a}"),
    }
}

fn run(v: &Value) -> Run {
    Run {
        op: op(&v[0]),
        offset: small(&v[1]),
        len: small(&v[2]),
    }
}

fn segments(v: &Value) -> Vec<Segment> {
    array(v)
        .iter()
        .map(|s| Segment {
            lo: small(&s[0]),
            hi: small(&s[1]),
            runs: array(&s[2]).iter().map(run).collect(),
        })
        .collect()
}

fn reason(v: &Value) -> RangeReason {
    match number(v) {
        1 => RangeReason::RunBroken,
        2 => RangeReason::GapBroken,
        3 => RangeReason::AmbiguousSlide,
        other => panic!("unknown reason {other}"),
    }
}

fn hunk(v: &Value) -> Hunk {
    Hunk {
        range: Overlap {
            splice_index: small(&v["splice_index"]),
            lo: small(&v["lo"]),
            hi: small(&v["hi"]),
            reason: reason(&v["reason"]),
        },
        splice_lo: small(&v["splice_lo"]),
        splice_hi: small(&v["splice_hi"]),
        left: anchor(&v["left"]),
        right: anchor(&v["right"]),
        intruding: segments(&v["intruding_C"]),
        missing: array(&v["missing"])
            .iter()
            .map(|m| Missing {
                run: run(&m[0]),
                left: anchor(&m[1]),
                right: anchor(&m[2]),
            })
            .collect(),
        candidate_starts: array(&v["candidate_starts"]).iter().map(small).collect(),
    }
}

fn position(v: &Value) -> Option<Position> {
    (!v.is_null()).then(|| Position {
        parent: NodeId(raw(&v[0])),
        name: string(&v[1]).to_owned(),
    })
}

fn detail(input: &Value) -> Detail {
    let v = &input["detail"];
    match number(&input["detail_tag"]) {
        0 => Detail::None,
        2 => Detail::Created(NodeId(raw(&v["node"]))),
        3 => Detail::VisibleChanged(if v["dags"].is_array() {
            array(&v["dags"])
                .iter()
                .map(|d| (target(&d[0]), flag(&d[1])))
                .collect()
        } else {
            std::iter::once((Target::Tree, true))
                .chain((0..1999).map(|i| {
                    (
                        Target::Doc(NodeId(fixture(&format!("caseX5/doc/{i:04}")))),
                        i % 2 == 0,
                    )
                }))
                .collect()
        }),
        4 => Detail::Overlaps(
            array(&v["overlaps"])
                .iter()
                .map(|r| Overlap {
                    splice_index: small(&r[0]),
                    lo: small(&r[1]),
                    hi: small(&r[2]),
                    reason: reason(&r[3]),
                })
                .collect(),
        ),
        16 => Detail::BaseConflict(BaseConflict {
            doc: NodeId(raw(&v["doc"])),
            base: ids(&v["B"]),
            current: ids(&v["C"]),
            text_heads: ids(&v["text_heads_C"]),
            tree_heads: ids(&v["tree_heads_C"]),
            conflict: match number(&v["variant"]) {
                1 => Conflict::Ranges {
                    splices: array(&v["splices"])
                        .iter()
                        .map(|s| Splice {
                            index: small(&s["splice_index"]),
                            surviving: segments(&s["surviving_C"]),
                        })
                        .collect(),
                    hunks: array(&v["hunks"]).iter().map(hunk).collect(),
                },
                2 => Conflict::MovedToTrash(NodeId(raw(&v["trash_node"]))),
                n => panic!("unknown conflict variant {n}"),
            },
        }),
        18 => Detail::TreePositions(
            array(&v["nodes"])
                .iter()
                .map(|n| TreePositions {
                    node: NodeId(raw(&n["node"])),
                    base: position(&n["B"]),
                    current: position(&n["C"]),
                })
                .collect(),
        ),
        19 => Detail::SigningRefused {
            reason: match number(&v["reason"]) {
                1 => SigningReason::Revoked,
                2 => SigningReason::LeaseExpired,
                3 => SigningReason::NoGrant,
                other => panic!("unknown signing reason {other}"),
            },
            candidates: array(&v["candidates"])
                .iter()
                .map(|c| Candidate {
                    grant: op(&c["grant"]),
                    expires_at: c["expires_at"].as_u64(),
                    revocations: ids(&c["revocations"]),
                })
                .collect(),
        },
        tag => panic!("unknown vector detail tag {tag}"),
    }
}

fn input(v: &Value) -> (RequestKey, RequestRecord) {
    let key = RequestKey {
        creating_key: SignerKey(raw(&v["creating_key"])),
        request_id: raw(&v["request_id"]),
    };
    let form = match number(&v["form"]) {
        1 => Form::Command,
        2 => Form::SignedEntry,
        n => panic!("unexpected form {n}"),
    };
    let outcome = match number(&v["state"]) {
        1 => Outcome::Committed {
            ops: if let Some(ops) = v["ops"].as_array() {
                ops.iter()
                    .map(|o| ReceiptOp {
                        id: op(&o[0]),
                        new: flag(&o[1]),
                    })
                    .collect()
            } else {
                large_ops(number(&v["ops"]["count"])).collect()
            },
            detail: detail(v),
        },
        2 => Outcome::Rejected {
            code: string(&v["code"]).to_owned(),
            failing: (!v["failing"].is_null()).then(|| Failing {
                index: small(&v["failing"][0]),
                op: v["failing"][1].as_str().map(|s| OpId(unhex_array(s))),
            }),
            detail: detail(v),
        },
        3 => Outcome::Waiting {
            ops: ids(&v["claim_ops"]),
        },
        state => panic!("unknown state {state}"),
    };
    (
        key,
        RequestRecord {
            digest: raw(&v["digest"]),
            form,
            outcome,
            received: v["received"].as_u64(),
        },
    )
}

fn large_ops(n: u64) -> impl Iterator<Item = ReceiptOp> {
    (0..n).map(move |i| {
        let label = if n == 1025 {
            format!("case7/op/{:04}", i % 1024)
        } else {
            format!("caseX5/op/{i:04}")
        };
        ReceiptOp {
            id: OpId(fixture(&label)),
            new: n != 1025 || i < 1024,
        }
    })
}

// Vectors 7 and X5 omit the long hex strings. Build the expected raw pages
// directly from the published fixture rules, and use the frozen hashes.
fn expected_large(v: &Value, key: RequestKey, record: &RequestRecord) -> (Vec<u8>, Vec<Vec<u8>>) {
    let n = number(&v["inputs"]["ops"]["count"]);
    let mut pages = Vec::new();
    let ops: Vec<_> = large_ops(n)
        .flat_map(|op| op.id.0.into_iter().chain([u8::from(op.new)]))
        .collect();
    for page in ops.chunks(33 * 1024) {
        pages.push([&[1][..], page].concat());
    }
    let mut detail = Vec::new();
    if n == 2000 {
        detail.extend_from_slice(&2000u64.to_be_bytes());
        detail.push(1);
        detail.extend([0; 32]);
        detail.push(1);
        let mut docs: Vec<_> = (0..1999)
            .map(|i| (fixture(&format!("caseX5/doc/{i:04}")), i % 2 == 0))
            .collect();
        docs.sort_unstable();
        for (id, changed) in docs {
            detail.push(2);
            detail.extend(id);
            detail.push(u8::from(changed));
        }
        for page in detail.chunks(65_536) {
            pages.push([&[1][..], page].concat());
        }
    }
    let mut value = vec![1];
    value.extend(record.digest);
    value.extend([record.form as u8, 1]);
    value.extend(n.to_be_bytes());
    let tag = if n == 2000 { 3u16 } else { 0 };
    value.extend(tag.to_be_bytes());
    value.extend((detail.len() as u64).to_be_bytes());
    value.extend(raw::<32>(&v["fingerprint"]));
    value.push(1);
    value.extend(record.received.unwrap().to_be_bytes());
    assert_eq!(key.bytes(), raw::<48>(&v["requests"]["key"]));
    (value, pages)
}

fn assert_bytes(name: &str, got: &[u8], want: &[u8]) {
    assert_eq!(got.len(), want.len(), "{name} length");
    if let Some(i) = got.iter().zip(want).position(|(g, w)| g != w) {
        panic!(
            "{name}: first difference at byte {i}, actual {:02x}, expected {:02x}",
            got[i], want[i]
        );
    }
}

#[test]
fn signing_detail_reads_each_vector_reason() {
    for (reason, expected) in [
        (1, SigningReason::Revoked),
        (2, SigningReason::LeaseExpired),
        (3, SigningReason::NoGrant),
    ] {
        let input = serde_json::json!({
            "detail_tag": 19,
            "detail": {"reason": reason, "candidates": []}
        });
        assert_eq!(
            detail(&input),
            Detail::SigningRefused {
                reason: expected,
                candidates: Vec::new()
            }
        );
    }
}

#[test]
fn frozen_records_and_pages_match() {
    let path = "../../docs/research/2026-12-05-s1-record-vectors/vectors.json";
    let vectors: Value = serde_json::from_str(
        &std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
            .unwrap(),
    )
    .unwrap();
    let mut count = 0;
    for v in array(&vectors["core"])
        .iter()
        .chain(array(&vectors["extra"]))
    {
        let name = string(&v["name"]);
        let (key, record) = input(&v["inputs"]);
        let encoded = encode(&record).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(key.bytes(), raw::<48>(&v["requests"]["key"]), "{name}");
        assert_eq!(
            encoded.fingerprint,
            v["fingerprint"].as_str().map(unhex_array),
            "{name}"
        );
        let (expected, pages) = if v["requests"]["value"].is_null() {
            expected_large(v, key, &record)
        } else {
            (
                unhex(string(&v["requests"]["value"])),
                array(&v["request_chunks"])
                    .iter()
                    .map(|p| unhex(string(&p["value"])))
                    .collect(),
            )
        };
        assert_bytes(name, &encoded.value, &expected);
        assert_eq!(encoded.pages.len(), pages.len(), "{name}");
        for ((page, expected), info) in encoded
            .pages
            .iter()
            .zip(pages)
            .zip(array(&v["request_chunks"]))
        {
            assert_eq!(
                key.chunk_key(page.section, page.number),
                raw::<57>(&info["key"]),
                "{name}"
            );
            assert_bytes(name, &page.value, &expected);
        }
        if let Some(seen) = v["rejected_seen"].as_array() {
            for row in seen {
                let key_bytes = raw::<64>(&row["key"]);
                assert_eq!(
                    key.rejected_seen_key(OpId(key_bytes[32..].try_into().unwrap())),
                    key_bytes,
                    "{name}"
                );
                assert_eq!(
                    key.rejected_seen_value(),
                    raw::<17>(&row["value"]),
                    "{name}"
                );
            }
        }
        let restored =
            decode(&encoded.value, &encoded.pages).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(encode(&restored).unwrap(), encoded, "{name}");
        if let Outcome::Rejected {
            detail: Detail::BaseConflict(conflict),
            ..
        } = restored.outcome
        {
            check_bound(
                name,
                &conflict,
                &v["base_conflict_size"],
                number(&v["detail_len"]),
            );
        }
        count += 1;
    }
    assert_eq!(count, 19);
    println!(
        "all {count} records, page values and keys, rejected_seen rows and receipt fingerprints matched"
    );
}

fn check_bound(name: &str, c: &BaseConflict, expected: &Value, actual: u64) {
    let frontiers = 32
        + [&c.base, &c.current, &c.text_heads, &c.tree_heads]
            .iter()
            .map(|ids| 8 + 32 * ids.len() as u64)
            .sum::<u64>();
    let (bound, total) = match &c.conflict {
        Conflict::MovedToTrash(_) => (frontiers + 33, frontiers + 33),
        Conflict::Ranges { splices, hunks } => {
            let k = splices.len() as u64;
            let count_chars = |s: &[Segment]| s.iter().map(|s| u64::from(s.hi - s.lo)).sum::<u64>();
            let missing = hunks.iter().map(|h| h.missing.len() as u64).sum::<u64>();
            let t = splices
                .iter()
                .map(|s| {
                    let h = hunks
                        .iter()
                        .find(|h| h.range.splice_index == s.index)
                        .unwrap();
                    u64::from(h.splice_hi - h.splice_lo)
                })
                .sum::<u64>();
            let intruding = hunks.iter().map(|h| count_chars(&h.intruding)).sum::<u64>();
            let surviving = splices
                .iter()
                .map(|s| count_chars(&s.surviving))
                .sum::<u64>();
            let slide = hunks
                .iter()
                .filter(|h| h.range.reason == RangeReason::AmbiguousSlide)
                .map(|h| u64::from(h.range.hi - h.range.lo))
                .sum::<u64>();
            let starts = hunks
                .iter()
                .map(|h| h.candidate_starts.len() as u64)
                .sum::<u64>();
            (
                frontiers
                    + 17
                    + 12 * k
                    + 119 * hunks.len() as u64
                    + 114 * missing
                    + 56 * (intruding + surviving)
                    + 4 * starts,
                frontiers
                    + 17
                    + 12 * k
                    + 119 * (2 * t + 2 * k)
                    + 114 * (3 * t + 2 * k + slide)
                    + 56 * (t + intruding)
                    + 4 * (slide + k),
            )
        }
    };
    assert_eq!(actual, number(&expected["actual"]), "{name}");
    assert_eq!(bound, number(&expected["per_element_bound"]), "{name}");
    assert_eq!(total, number(&expected["total_bound"]), "{name}");
    assert!(
        actual <= bound && bound <= total,
        "{name}: {actual} <= {bound} <= {total}"
    );
}

#[test]
fn exact_page_boundaries_and_bad_fingerprint() {
    for n in [1023, 1024, 1025] {
        let record = RequestRecord {
            digest: [8; 32],
            form: Form::SignedEntry,
            received: None,
            outcome: Outcome::Committed {
                detail: Detail::None,
                ops: (0..n)
                    .map(|i| ReceiptOp {
                        id: OpId::from_u64(i),
                        new: true,
                    })
                    .collect(),
            },
        };
        let encoded = encode(&record).unwrap();
        assert_eq!(encoded.pages.len(), (n as usize).div_ceil(1024));
        assert_eq!(decode(&encoded.value, &encoded.pages).unwrap(), record);
        let mut changed = encoded.pages;
        changed[0].value[1] ^= 1;
        assert!(decode(&encoded.value, &changed).is_err());
    }
    for len in [65_535, 65_536, 65_537] {
        // seq(8) + node(32) + Some(1) + parent(32) + len(4) + None(1)
        let record = RequestRecord {
            digest: [0; 32],
            form: Form::Command,
            received: Some(5),
            outcome: Outcome::Rejected {
                code: "NodeChanged:name".into(),
                failing: None,
                detail: Detail::TreePositions(vec![TreePositions {
                    node: NodeId([3; 32]),
                    current: None,
                    base: Some(Position {
                        parent: NodeId::ROOT,
                        name: "x".repeat(len - 78),
                    }),
                }]),
            },
        };
        let encoded = encode(&record).unwrap();
        assert_eq!(encoded.pages.len(), len.div_ceil(65_536));
        assert_eq!(encoded.pages[0].value.len(), 1 + len.min(65_536));
        assert_eq!(decode(&encoded.value, &encoded.pages).unwrap(), record);
        let mut retimed = record.clone();
        retimed.received = None;
        assert_eq!(encode(&retimed).unwrap().fingerprint, encoded.fingerprint);
    }
    for detail in [
        Detail::AlreadyAchieved,
        Detail::BaseNotRepresentable {
            dag: Target::Tree,
            exact_parent_count: 500,
            required_bytes: 400,
            limit: 300,
        },
    ] {
        let (tag, bytes) = encode_detail(&detail).unwrap();
        assert_eq!(decode_detail(tag, &bytes).unwrap(), detail);
    }
}
