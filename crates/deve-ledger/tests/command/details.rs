use super::harness::{frame, node};
use super::support::{World, seed, unhex};
use super::*;
use deve_ledger::store::codec::{
    self, Anchor, BaseConflict, CommandDetail, Conflict, Detail, DetailWriter, Form, Hunk,
    HunkFields, Missing, Outcome, Overlap, Page, Position, RangeReason, ReceiptOp, RequestRecord,
    Run, Section, Splice, TreePositions,
};
use deve_ledger::store::{
    CommandSettlement, DeviceSignError, FramePlan, PageAnswer, Prepared, RequestStatus, Result,
    StoreError,
};
use deve_model::code::Code;
use deve_model::request::{Command, CommandBase, EditInput, Splice as EditSplice};
use deve_model::{BranchId, IntentId, NodeId, Op, OpId, Payload};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::cell::Cell;

struct NoPlan;

impl FramePlan for NoPlan {
    fn frame_count(&self) -> usize {
        unreachable!()
    }
    fn body(&self, _: usize) -> Result<Op> {
        unreachable!()
    }
    fn sign(&mut self, _: usize, _: &[u8]) -> std::result::Result<[u8; 64], DeviceSignError> {
        unreachable!()
    }
}

fn initialized(store: &mut Store, world: &World) {
    store.deliver(&frame(world.get("g1")), CLOCK).unwrap();
}

fn numbered(n: usize) -> [u8; 32] {
    let mut id = [0; 32];
    id[..8].copy_from_slice(&(n as u64).to_be_bytes());
    id
}

fn m1_range(i: u32) -> Overlap {
    Overlap {
        splice_index: i,
        lo: i,
        hi: i + 1,
        reason: RangeReason::RunBroken,
    }
}

fn m1_missing(i: u32) -> Missing {
    Missing {
        run: Run {
            op: OpId(numbered(i as usize)),
            offset: 0,
            len: 1,
        },
        left: Anchor::Start,
        right: Anchor::End,
    }
}

fn m1_conflict(out: &mut DetailWriter<'_>, n: u32) -> Result<()> {
    out.conflict_ranges(
        NodeId(numbered(1)),
        [2, 3, 3, 4].map(|i| std::iter::once(OpId(numbered(i)))),
        u64::from(n),
        |out| {
            for i in 0..n {
                out.splice(i, 0, |_| Ok(()))?;
            }
            Ok(())
        },
        u64::from(n),
        |out| {
            for i in 0..n {
                out.hunk(
                    HunkFields {
                        range: m1_range(i),
                        splice: (i, i + 1),
                        anchors: (Anchor::Start, Anchor::End),
                    },
                    0,
                    |_| Ok(()),
                    std::iter::once(m1_missing(i)),
                    std::iter::empty(),
                )?;
            }
            Ok(())
        },
    )
}

fn m1_nodes(out: &mut DetailWriter<'_>, n: usize) -> Result<()> {
    let base = "a".repeat(250);
    let current = "b".repeat(250);
    out.tree_positions((0..n).map(|i| {
        (
            NodeId(numbered(i)),
            Some((NodeId::ROOT, base.as_str())),
            Some((NodeId::ROOT, current.as_str())),
        )
    }))
}

fn legacy_m1(n: u32, tree: bool) -> Detail {
    if tree {
        return Detail::TreePositions(
            (0..n)
                .map(|i| TreePositions {
                    node: NodeId(numbered(i as usize)),
                    base: Some(Position {
                        parent: NodeId::ROOT,
                        name: "a".repeat(250),
                    }),
                    current: Some(Position {
                        parent: NodeId::ROOT,
                        name: "b".repeat(250),
                    }),
                })
                .collect(),
        );
    }
    Detail::BaseConflict(BaseConflict {
        doc: NodeId(numbered(1)),
        base: vec![OpId(numbered(2))],
        current: vec![OpId(numbered(3))],
        text_heads: vec![OpId(numbered(3))],
        tree_heads: vec![OpId(numbered(4))],
        conflict: Conflict::Ranges {
            splices: (0..n)
                .map(|index| Splice {
                    index,
                    surviving: Vec::new(),
                })
                .collect(),
            hunks: (0..n)
                .map(|i| Hunk {
                    range: m1_range(i),
                    splice_lo: i,
                    splice_hi: i + 1,
                    left: Anchor::Start,
                    right: Anchor::End,
                    intruding: Vec::new(),
                    missing: vec![m1_missing(i)],
                    candidate_starts: Vec::new(),
                })
                .collect(),
        },
    })
}

fn pages_equal(store: &Store, key: RequestKey, record: &RequestRecord, actual: &Receipt) {
    let expected = codec::encode(record).unwrap();
    assert_eq!(actual.fingerprint, expected.fingerprint.unwrap());
    let rows = store.table_rows("requests").unwrap();
    assert_eq!(
        rows.iter()
            .find(|(k, _)| k.as_slice() == key.bytes())
            .unwrap()
            .1,
        expected.value
    );
    let chunks: Vec<_> = store
        .table_rows("request_chunks")
        .unwrap()
        .into_iter()
        .filter(|(k, _)| k.starts_with(&key.bytes()))
        .collect();
    assert_eq!(chunks.len(), expected.pages.len());
    for ((k, value), page) in chunks.iter().zip(expected.pages) {
        assert_eq!(k.as_slice(), key.chunk_key(page.section, page.number));
        assert_eq!(*value, page.value);
    }
}

fn compare_m1(n: u32, tree: bool) {
    let world = World::build();
    let (_db, mut store) = Database::create();
    initialized(&mut store, &world);
    let key = request("D1", 1);
    let digest = numbered(n as usize);
    let code = if tree {
        Code::NameExists
    } else {
        Code::BaseConflictRunBroken
    };
    let detail = CommandDetail::Stream(Box::new(move |out: &mut DetailWriter<'_>| {
        if tree {
            m1_nodes(out, n as usize)
        } else {
            m1_conflict(out, n)
        }
    }));
    let answer = store
        .settle_command(key, repo("R1"), digest, CLOCK, |_| {
            Ok(Prepared::<NoPlan>::Refused { code, detail })
        })
        .unwrap();
    let CommandSettlement::Settled {
        settlement,
        commit: None,
    } = answer
    else {
        panic!("{answer:?}")
    };
    let actual = rejected(settlement, code.name());
    assert!(actual.detail_bytes > 65_536 && actual.inline_detail.is_none());
    pages_equal(
        &store,
        key,
        &RequestRecord {
            digest,
            received: CLOCK(),
            form: Form::Command,
            outcome: Outcome::Rejected {
                code: code.name().into(),
                failing: None,
                detail: legacy_m1(n, tree),
            },
        },
        &actual,
    );
}

#[test]
fn command_streamed_m1_pages_and_hash() {
    compare_m1(256, true);
    compare_m1(1024, false);
    compare_m1(1944, true);
    compare_m1(2592, false);
}

fn hash_fixture(label: &str) -> [u8; 32] {
    Sha256::digest(format!("fixture:{label}")).into()
}

fn large_vector(inputs: &Value) -> RequestRecord {
    let n = inputs["ops"]["count"].as_u64().unwrap();
    let ops = (0..n)
        .map(|i| {
            let label = if n == 1025 {
                format!("case7/op/{:04}", i % 1024)
            } else {
                format!("caseX5/op/{i:04}")
            };
            ReceiptOp {
                id: OpId(hash_fixture(&label)),
                new: n != 1025 || i < 1024,
            }
        })
        .collect();
    let detail = if n == 1025 {
        Detail::None
    } else {
        let mut dags = vec![(deve_model::Target::Tree, true)];
        dags.extend((0..1999).map(|i| {
            (
                deve_model::Target::Doc(NodeId(hash_fixture(&format!("caseX5/doc/{i:04}")))),
                i % 2 == 0,
            )
        }));
        Detail::VisibleChanged(dags)
    };
    RequestRecord {
        digest: super::support::unhex_array(inputs["digest"].as_str().unwrap()),
        form: if n == 1025 {
            Form::SignedEntry
        } else {
            Form::Command
        },
        received: inputs["received"].as_u64(),
        outcome: Outcome::Committed { ops, detail },
    }
}

fn stream_canonical<'a>(detail: &'a Detail) -> CommandDetail<'a> {
    CommandDetail::Stream(Box::new(move |out: &mut DetailWriter<'_>| match detail {
        Detail::Overlaps(ranges) => out.overlaps(ranges.iter().copied()),
        Detail::BaseConflict(BaseConflict {
            doc,
            base,
            current,
            text_heads,
            tree_heads,
            conflict: Conflict::Ranges { splices, hunks },
        }) => out.conflict_ranges(
            *doc,
            [base, current, text_heads, tree_heads].map(|s| s.iter().copied()),
            splices.len() as u64,
            |out| {
                for splice in splices {
                    out.splice(splice.index, splice.surviving.len() as u64, |out| {
                        for s in &splice.surviving {
                            out.segment(s.lo, s.hi, s.runs.iter().copied())?;
                        }
                        Ok(())
                    })?;
                }
                Ok(())
            },
            hunks.len() as u64,
            |out| {
                for h in hunks {
                    out.hunk(
                        HunkFields {
                            range: h.range,
                            splice: (h.splice_lo, h.splice_hi),
                            anchors: (h.left, h.right),
                        },
                        h.intruding.len() as u64,
                        |out| {
                            for s in &h.intruding {
                                out.segment(s.lo, s.hi, s.runs.iter().copied())?;
                            }
                            Ok(())
                        },
                        h.missing.iter().copied(),
                        h.candidate_starts.iter().copied(),
                    )?;
                }
                Ok(())
            },
        ),
        Detail::TreePositions(nodes) => out.tree_positions(nodes.iter().map(|n| {
            (
                n.node,
                n.base.as_ref().map(|p| (p.parent, p.name.as_str())),
                n.current.as_ref().map(|p| (p.parent, p.name.as_str())),
            )
        })),
        Detail::SigningRefused { reason, candidates } => out.signing_refused(
            *reason,
            candidates
                .iter()
                .map(|c| (c.grant, c.expires_at, c.revocations.iter().copied())),
        ),
        detail => out.value(detail),
    }))
}

#[test]
fn command_streamed_s1_vectors_x9_and_x2() {
    let vectors: Value = serde_json::from_str(include_str!(
        "../../../../docs/research/2026-12-05-s1-record-vectors/vectors.json"
    ))
    .unwrap();
    let (_db, mut store) = Database::create();
    let mut tested = 0;
    for v in vectors["core"]
        .as_array()
        .unwrap()
        .iter()
        .chain(vectors["extra"].as_array().unwrap())
    {
        let name = v["name"].as_str().unwrap();
        let mut key = request("D1", tested);
        key.request_id[1] = 1;
        let record = if let Some(header) = v["requests"]["value"].as_str() {
            let pages: Vec<_> = v["request_chunks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| Page {
                    section: match p["section"].as_u64().unwrap() {
                        1 => Section::Ops,
                        2 => Section::Detail,
                        3 => Section::Claim,
                        _ => unreachable!(),
                    },
                    number: p["page"].as_u64().unwrap(),
                    value: unhex(p["value"].as_str().unwrap()),
                })
                .collect();
            codec::decode(&unhex(header), &pages).unwrap()
        } else {
            large_vector(&v["inputs"])
        };
        let detail = match &record.outcome {
            Outcome::Committed { detail, .. } | Outcome::Rejected { detail, .. } => detail,
            // Section 3 remains the signed-entry claim writer's job.
            Outcome::Waiting { .. } => continue,
        };
        store
            .write_test_streamed_record(key, &record, Some(&stream_canonical(detail)))
            .unwrap();
        let RequestStatus::Receipt(actual) =
            store.reader().request_status(key, record.digest).unwrap()
        else {
            panic!("{name}: receipt");
        };
        assert_eq!(
            actual.fingerprint,
            super::support::unhex_array(v["fingerprint"].as_str().unwrap()),
            "{name}"
        );
        assert_eq!(actual.detail_bytes, v["detail_len"].as_u64().unwrap());
        if name.starts_with("X9-") {
            assert_eq!(actual.detail_bytes, 699);
        }
        if name.starts_with("X2-") {
            assert_eq!(actual.detail_bytes, 34);
        }
        pages_equal(&store, key, &record, &actual);
        tested += 1;
    }
    assert_eq!(tested, 18);
}

#[test]
fn command_streamed_second_pass_mismatch_is_atomic() {
    let world = World::build();
    let (db, mut store) = Database::create();
    initialized(&mut store, &world);
    let before = tables(&store);
    let completed = Cell::new(false);
    let detail = CommandDetail::Stream(Box::new(|out: &mut DetailWriter<'_>| {
        m1_conflict(out, if completed.replace(true) { 1025 } else { 1024 })
    }));
    let answer = store.settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |_| {
        Ok(Prepared::<NoPlan>::Refused {
            code: Code::BaseConflictRunBroken,
            detail,
        })
    });
    assert!(matches!(
        answer,
        Err(deve_ledger::store::StoreError::StoreCorrupt(
            "streamed detail changed between passes"
        ))
    ));
    store = db.restart(store);
    assert_eq!(tables(&store), before);
}

#[test]
fn command_streamed_second_pass_rejects_inexact_iterator_length() {
    struct Miscount<I>(I, isize);
    impl<I: ExactSizeIterator> Iterator for Miscount<I> {
        type Item = I::Item;

        fn next(&mut self) -> Option<Self::Item> {
            self.0.next()
        }

        fn size_hint(&self) -> (usize, Option<usize>) {
            let len = self.0.len().saturating_add_signed(self.1);
            (len, Some(len))
        }
    }
    impl<I: ExactSizeIterator> ExactSizeIterator for Miscount<I> {}

    let world = World::build();
    for offset in [-1, 1] {
        let (db, mut store) = Database::create();
        initialized(&mut store, &world);
        let before = tables(&store);
        let second_pass = Cell::new(false);
        let detail = CommandDetail::Stream(Box::new(|out: &mut DetailWriter<'_>| {
            // The same 2048 rows would produce the same byte length on both passes.
            let nodes = (0..2048).map(|i| (NodeId(numbered(i)), None, None));
            let offset = if second_pass.replace(true) { offset } else { 0 };
            out.tree_positions(Miscount(nodes, offset))
        }));
        let answer = store.settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |_| {
            Ok(Prepared::<NoPlan>::Refused {
                code: Code::BaseConflictRunBroken,
                detail,
            })
        });
        assert!(
            matches!(
                answer,
                Err(StoreError::StoreCorrupt("streamed detail count"))
            ),
            "iterator length offset {offset}: {answer:?}"
        );
        store = db.restart(store);
        assert_eq!(tables(&store), before);
    }
}

#[test]
fn command_streamed_second_pass_rejects_changed_item_total() {
    let world = World::build();
    let (db, mut store) = Database::create();
    initialized(&mut store, &world);
    let before = tables(&store);
    let second_pass = Cell::new(false);
    let detail = CommandDetail::Stream(Box::new(|out: &mut DetailWriter<'_>| {
        // Each bare node occupies 34 bytes. Trade 34 name bytes for a second node.
        if second_pass.replace(true) {
            out.tree_positions(
                [
                    (NodeId(numbered(1)), Some((NodeId::ROOT, "a")), None),
                    (NodeId(numbered(2)), None, None),
                ]
                .into_iter(),
            )
        } else {
            let name = "a".repeat(35);
            out.tree_positions(std::iter::once((
                NodeId(numbered(1)),
                Some((NodeId::ROOT, name.as_str())),
                None,
            )))
        }
    }));
    let answer = store.settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |_| {
        Ok(Prepared::<NoPlan>::Refused {
            code: Code::BaseConflictRunBroken,
            detail,
        })
    });
    assert!(matches!(
        answer,
        Err(StoreError::StoreCorrupt(
            "streamed detail changed between passes"
        ))
    ));
    store = db.restart(store);
    assert_eq!(tables(&store), before);
}

const MILLION: usize = 1_000_000;

fn edit_digest(world: &World, refusal: bool, n: usize) -> [u8; 32] {
    let t0 = world.get("t0");
    let request = RequestV1::command(
        repo("R1"),
        t0.op.author,
        Command::DocEdit {
            doc: node(world, "c0"),
            base: CommandBase {
                branch: BranchId::MAIN,
                base: [t0.id].into_iter().collect(),
                intent: IntentId::from_u64(4040),
            },
            merge: false,
            input: EditInput::Splices(
                (0..n)
                    .map(|i| EditSplice {
                        pos: if refusal { i as u32 } else { 0 },
                        len: u32::from(refusal),
                        text: if refusal { "🙂" } else { "a" },
                    })
                    .collect(),
            ),
        },
    )
    .unwrap();
    let mut size = 0;
    request.emit(|bytes| size += bytes.len());
    assert!(size < 16 * 1024 * 1024);
    if n == MILLION {
        assert!(size > if refusal { 16_000_000 } else { 13_000_000 });
    }
    request.digest()
}

#[test]
#[ignore = "million-splice refusal with paged evidence"]
fn command_million_splice_refusal_pages() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    initialized(&mut store, &world);
    let key = request("D1", 1);
    let digest = edit_digest(&world, true, MILLION);
    let detail = CommandDetail::Stream(Box::new(|writer: &mut DetailWriter<'_>| {
        m1_conflict(writer, MILLION as u32)
    }));
    let CommandSettlement::Settled {
        settlement,
        commit: None,
    } = store
        .settle_command(key, repo("R1"), digest, CLOCK, |_| {
            Ok(Prepared::<NoPlan>::Refused {
                code: Code::BaseConflictRunBroken,
                detail,
            })
        })
        .unwrap()
    else {
        panic!("expected receipt")
    };
    let receipt = rejected(settlement, Code::BaseConflictRunBroken.name());
    assert_eq!(receipt.detail_bytes, 209 + (101 * MILLION) as u64);
    assert_eq!(receipt.op_count, 0);
    assert_eq!(
        store.table_rows("request_chunks").unwrap().len(),
        receipt.detail_bytes.div_ceil(65_536) as usize
    );
    assert_pages(
        &store,
        &receipt,
        Section::Detail,
        receipt.detail_bytes,
        65_536,
        |_, _| {},
    );
}

struct Inserts {
    initial: OpId,
    template: Op,
    signing: SigningKey,
    previous: Cell<OpId>,
    count: usize,
}

impl FramePlan for Inserts {
    fn frame_count(&self) -> usize {
        self.count
    }
    fn body(&self, index: usize) -> Result<Op> {
        let mut op = self.template.clone();
        op.parents = [if index == 0 {
            self.initial
        } else {
            self.previous.get()
        }]
        .into_iter()
        .collect();
        self.previous
            .set(deve_ledger::op_id(&deve_ledger::encode(&op)));
        Ok(op)
    }
    fn sign(&mut self, _: usize, body: &[u8]) -> std::result::Result<[u8; 64], DeviceSignError> {
        let signed = [deve_ledger::TAG_OP_SIG, body].concat();
        Ok(self.signing.sign(&signed).to_bytes())
    }
}

#[test]
#[ignore = "one million signed first admissions and section 1 pages"]
fn command_million_same_point_inserts_commit_pages() {
    check_inserts(MILLION);
}

#[test]
fn command_ops_page_boundary_and_order() {
    check_inserts(1025);
}

// No typed S1 detail encodes to one byte. Build a page-level fixture only,
// retaining the version byte and binding the shortened payload to a fresh proof.
fn write_one_byte_detail(store: &mut Store, key: RequestKey, record: &RequestRecord) {
    let mut encoded = codec::encode(record).unwrap();
    let page = encoded.pages.last_mut().unwrap();
    assert_eq!(page.section, Section::Detail);
    page.value.truncate(2);
    // The terminal header ends in detail_bytes, fingerprint, and absent received.
    assert_eq!(record.received, None);
    let proof = encoded.value.len() - 32 - 1;
    encoded.value[proof - 8..proof].copy_from_slice(&1u64.to_be_bytes());
    let fingerprint = codec::receipt_fingerprint(&encoded.value[..proof], &encoded.pages).unwrap();
    encoded.value[proof..proof + 32].copy_from_slice(&fingerprint);
    store
        .test_edit_raw_row("requests", &key.bytes(), Some(&encoded.value))
        .unwrap();
    for page in encoded.pages {
        let chunk = key.chunk_key(page.section, page.number);
        store
            .test_edit_raw_row("request_chunks", &chunk, Some(&page.value))
            .unwrap();
    }
}

#[test]
fn command_request_detail_page_matches_masked_request_page() {
    let (_db, mut store) = Database::create();
    let reader = store.reader();
    for (n, len) in (1..).zip([0usize, 1, 65_535, 65_536, 65_537, 131_072, 131_073]) {
        let key = request("D1", n);
        let digest = [n; 32];
        let detail = match len {
            0 => Detail::None,
            1 => Detail::Created(NodeId::from_u64(1)),
            // Count and one position with a variable-length name.
            _ => Detail::TreePositions(vec![TreePositions {
                node: NodeId::from_u64(1),
                base: Some(Position {
                    parent: NodeId::ROOT,
                    name: "x".repeat(len - 8 - 70),
                }),
                current: None,
            }]),
        };
        let ops = (0..2049)
            .map(|i| ReceiptOp {
                id: OpId(numbered(i)),
                new: true,
            })
            .collect();
        let record = RequestRecord {
            digest,
            form: Form::Command,
            outcome: Outcome::Committed { ops, detail },
            received: None,
        };
        if len == 1 {
            write_one_byte_detail(&mut store, key, &record);
        } else {
            store.write_test_record(key, &record).unwrap();
        }
        let RequestStatus::Receipt(r) = reader.request_status(key, digest).unwrap() else {
            panic!("missing receipt")
        };
        assert_eq!(r.detail_bytes, len as u64);
        assert_eq!(r.inline_detail.is_some(), len <= 65_536);
        for section in [Section::Ops, Section::Detail, Section::Claim] {
            for number in 0..=3 {
                let raw = reader
                    .request_page(key, digest, r.fingerprint, section, number)
                    .unwrap();
                let expected = match section {
                    Section::Ops if number == 0 => PageAnswer::NoSuchPage,
                    Section::Detail if len <= 65_536 => PageAnswer::NoSuchPage,
                    _ => raw,
                };
                assert_eq!(
                    reader
                        .request_detail_page(key, digest, r.fingerprint, section, number)
                        .unwrap(),
                    expected,
                    "len = {len}, {section:?} page {number}"
                );
            }
        }
    }
}

#[test]
fn command_request_detail_page_detects_corrupt_inline_chunks() {
    use deve_ledger::store::Reader;

    let key = request("D1", 1);
    let record = RequestRecord {
        digest: [1; 32],
        form: Form::Command,
        outcome: Outcome::Committed {
            ops: vec![ReceiptOp {
                id: OpId(numbered(1)),
                new: true,
            }],
            detail: Detail::Created(NodeId::from_u64(1)),
        },
        received: None,
    };
    let encoded = codec::encode(&record).unwrap();
    let fingerprint = encoded.fingerprint.unwrap();
    for section in [Section::Ops, Section::Detail] {
        let mut damaged = encoded
            .pages
            .iter()
            .find(|p| p.section == section && p.number == 0)
            .unwrap()
            .value
            .clone();
        damaged[0] = 0xff; // Invalid chunk version, with the payload and length intact.
        for read in [Reader::request_page, Reader::request_detail_page] {
            // A corruption error stops all readers of this store.
            let (_db, mut store) = Database::create();
            store.write_test_record(key, &record).unwrap();
            store
                .test_edit_raw_row("request_chunks", &key.chunk_key(section, 0), Some(&damaged))
                .unwrap();
            let result = read(&store.reader(), key, record.digest, fingerprint, section, 0);
            assert!(
                matches!(result, Err(StoreError::StoreCorrupt(..))),
                "{section:?} page 0: {result:?}"
            );
        }
    }
}

#[test]
fn command_request_detail_page_checks_proof_before_masking() {
    use PageAnswer::{ReceiptChanged, RequestConflict, Unknown, Waiting};

    let (_db, mut store) = Database::create();
    let reader = store.reader();
    let world = World::build();
    let g = frame(world.get("g1"));
    let t = frame(world.get("t0"));
    let r = committed(entry(&mut store, request("R", 1), &[&g]));
    let waiting = request("D1", 2);
    assert!(matches!(
        entry(&mut store, waiting, &[&t]),
        Settlement::Waiting { .. }
    ));
    for (key, digest, expected) in [
        (request("D1", 1), r.digest, Unknown),
        (waiting, r.digest, RequestConflict),
        (waiting, digest(&[&t]), Waiting),
        (r.key, [0; 32], RequestConflict),
        (r.key, r.digest, ReceiptChanged),
    ] {
        for section in [Section::Ops, Section::Detail, Section::Claim] {
            for number in 0..=3 {
                let raw = reader
                    .request_page(key, digest, [0; 32], section, number)
                    .unwrap();
                assert_eq!(raw, expected);
                assert_eq!(
                    reader
                        .request_detail_page(key, digest, [0; 32], section, number)
                        .unwrap(),
                    raw
                );
            }
        }
    }
}

fn check_inserts(count: usize) {
    let world = World::build();
    let (_db, mut store) = Database::create();
    if count == MILLION {
        // The testkit's shadow oracle walks the entire chain per op. The
        // small page-boundary test still compares indexed and walking answers.
        store.set_shadow_oracle(false);
    }
    let [g, c, t] = ["g1", "c0", "t0"].map(|name| frame(world.get(name)));
    store.deliver_batch(&[&g, &c, &t], CLOCK).unwrap();
    let key = request("D1", 1);
    let digest = edit_digest(&world, false, count);
    let t0 = world.get("t0");
    let mut template = t0.op.clone();
    template.auth_deps = Default::default();
    template.intent = IntentId::from_u64(4040);
    template.payload = Payload::Insert {
        pos: 0,
        text: "a".into(),
    };
    let plan = Inserts {
        initial: t0.id,
        template,
        signing: SigningKey::from_bytes(&seed("D1")),
        previous: Cell::new(t0.id),
        count,
    };
    let answer = store
        .settle_command(key, repo("R1"), digest, CLOCK, |_| {
            Ok(Prepared::Plan {
                plan,
                detail: Detail::None.into(),
            })
        })
        .unwrap();
    let CommandSettlement::Settled {
        settlement,
        commit: Some(info),
    } = answer
    else {
        panic!("{answer:?}")
    };
    let receipt = committed(settlement);
    assert_eq!(receipt.op_count, count as u64);
    assert_eq!(info.admissions.len(), count);
    assert_pages(
        &store,
        &receipt,
        Section::Ops,
        count as u64,
        1024,
        |p, bytes| {
            for (j, entry) in bytes.chunks_exact(33).enumerate() {
                assert_eq!(entry[..32], info.admissions[p as usize * 1024 + j].id.0);
                assert_eq!(entry[32], 1);
            }
        },
    );
    drop(info);
    assert_eq!(
        store
            .text(&node(&world, "c0"))
            .unwrap()
            .unwrap()
            .chars()
            .count(),
        count + 2
    );
}

fn assert_pages(
    store: &Store,
    receipt: &Receipt,
    section: Section,
    count: u64,
    capacity: u64,
    mut examine: impl FnMut(u64, &[u8]),
) {
    let reader = store.reader();
    let pages = count.div_ceil(capacity);
    for p in 0..pages {
        let PageAnswer::Page(bytes) = reader
            .request_page(receipt.key, receipt.digest, receipt.fingerprint, section, p)
            .unwrap()
        else {
            panic!("missing page {p}")
        };
        let width = if section == Section::Ops { 33 } else { 1 };
        assert_eq!(
            bytes.len() as u64,
            (count - p * capacity).min(capacity) * width
        );
        examine(p, &bytes);
    }
    assert_eq!(
        reader
            .request_page(
                receipt.key,
                receipt.digest,
                receipt.fingerprint,
                section,
                pages
            )
            .unwrap(),
        PageAnswer::NoSuchPage
    );
}
