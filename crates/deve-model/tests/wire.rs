//! Replay the independent wire examples in both directions.
use data_encoding::{BASE64, HEXLOWER};
use deve_model::{
    json::{self, Encode, Incoming, Options, Outgoing, Refusal, Scratch},
    request::{RequestForm, RequestV1, record_checksum},
    testkit::{Example, Examples, examples},
    wire::*,
};
use std::{collections::HashMap, sync::OnceLock};

fn cases() -> &'static [Example] {
    static FIXTURES: OnceLock<Examples> = OnceLock::new();
    &FIXTURES.get_or_init(examples).examples
}

fn options(e: &Example) -> Options {
    Options {
        window_min_bytes: e.data["limits"]["window_min_bytes"]
            .as_u64()
            .unwrap_or(MESSAGE_BYTES as u64) as u32,
        whole_text: e.data["diff"] == true,
    }
}
fn compact(name: &str, msg: impl Encode, want: &str) {
    assert_eq!(msg.encoded_len(), want.len(), "{name}");
    assert_eq!(msg.to_json(), want, "{name}");
}
fn refused(e: &Example, id: Option<&str>, err: Error<'_>) {
    compact(
        &e.id,
        Outgoing::Error(id, &err),
        e.reply.as_deref().unwrap_or(""),
    );
    if let Some(close) = err.code().disposition().close {
        assert_eq!(e.data["close"]["code"], close, "{}", e.id);
        assert_eq!(e.data["close"]["reason"], err.code().name(), "{}", e.id);
    }
}

#[test]
fn wire_json_examples() {
    let (mut sends, mut raw, mut ok, mut drop_count, mut refusals, mut closed) = (0, 0, 0, 0, 0, 0);
    let (mut replies, mut pushes, mut pipe) = (0, 0, 0);
    for e in cases() {
        let mut method = e.data["method"]
            .as_str()
            .map(|n| Method::from_name(n).unwrap());
        if let Some(size) = e.data["size"].as_u64() {
            assert!(size > MESSAGE_BYTES as u64);
            refused(
                e,
                None,
                Error::MessageTooLarge(ByteLimit {
                    limit: MESSAGE_BYTES as u32,
                }),
            );
            refusals += 1;
        }
        if let Some(text) = &e.send {
            let original = e.data.get("raw").is_some();
            if original {
                raw += 1;
            } else {
                sends += 1;
            }
            assert!(text.len() <= MESSAGE_BYTES);
            let parsed = if e.data["binary"] == true {
                Err(Refusal::Answer(Error::InvalidRequest(
                    InvalidRequestDetail {
                        reason: InvalidRequestReason::Binary,
                    },
                )))
            } else {
                json::parse_call(text)
            };
            match parsed {
                Err(Refusal::Answer(err)) => {
                    refused(e, None, err);
                    refusals += 1;
                }
                Err(Refusal::Close(code)) => {
                    assert!(e.reply.is_none());
                    assert_eq!(e.data["close"]["reason"], code.name());
                    assert_eq!(e.data["close"]["code"], code.disposition().close.unwrap());
                    closed += 1;
                    refusals += 1;
                }
                Ok(None) => {
                    assert!(e.reply.is_none() && e.data.get("close").is_none());
                    drop_count += 1;
                }
                Ok(Some(envelope)) => {
                    let mut scratch = Scratch::default();
                    let decoded = envelope.method(e.data["session"] != "new").and_then(|p| {
                        method = Some(p.method);
                        p.decode(options(e), &mut scratch)
                    });
                    match decoded {
                        Err(err) => {
                            refused(e, Some(&envelope.id), err);
                            refusals += 1;
                        }
                        Ok(call) => {
                            assert_eq!(method, Some(call.method()));
                            let msg = Outgoing::Call(&envelope.id, &call);
                            if original {
                                let canonical = msg.to_json();
                                let other = json::parse_call(&canonical).unwrap().unwrap();
                                let mut buffer = Scratch::default();
                                let copy = other
                                    .method(e.data["session"] != "new")
                                    .unwrap()
                                    .decode(options(e), &mut buffer)
                                    .unwrap();
                                assert_eq!(call, copy, "{}", e.id);
                            } else {
                                compact(&e.id, msg, text);
                            }
                            ok += 1;
                        }
                    }
                }
            }
        }
        if let Some(reply) = &e.reply {
            match json::incoming(reply).unwrap_or_else(|err| panic!("{}: {err:?}", e.id)) {
                Incoming::Result(r) => {
                    let answer = r
                        .decode(method.unwrap())
                        .unwrap_or_else(|err| panic!("{}: {err:?}", e.id));
                    compact(&e.id, Outgoing::Result(&r.id, &answer), reply);
                }
                Incoming::Error(id, error) => {
                    compact(&e.id, Outgoing::Error(id.as_deref(), &error), reply)
                }
                _ => panic!("{}", e.id),
            }
            replies += 1;
        }
        for p in &e.pushes {
            compact(&e.id, Outgoing::Push(&push(p)), p);
            pushes += 1;
        }
        if let Some(line) = &e.pipe {
            compact(&e.id, json::pipe(line).unwrap(), line);
            pipe += 1;
        }
    }
    assert_eq!(
        (cases().len(), sends, raw, ok, drop_count, refusals, closed),
        (608, 414, 57, 388, 1, 83, 5)
    );
    assert_eq!((replies, pushes, pipe), (576, 65, 21));
}

#[test]
fn wire_command_digests() {
    let (mut commands, mut mismatches) = (0, 0);
    let mut scratch = Scratch::default();
    for e in cases() {
        let Some(text) = &e.send else { continue };
        let Ok(Some(env)) = json::parse_call(text) else {
            continue;
        };
        let Ok(p) = env.method(e.data["session"] != "new") else {
            continue;
        };
        let Ok(Call::Command(c)) = p.decode(options(e), &mut scratch) else {
            continue;
        };
        let request = RequestV1 {
            repo: c.repo,
            form: RequestForm::Command(c.command),
        };
        let bad = e.data["reply"]["error"]["message"] == "DigestMismatch";
        assert_eq!(request.digest() != c.digest, bad, "{}", e.id);
        if bad {
            assert_eq!(
                HEXLOWER.encode(&request.digest()),
                e.data["reply"]["error"]["data"]["detail"]["computed"]
            );
            mismatches += 1;
        }
        let bytes = request.encode();
        let mut frames = vec![];
        assert_eq!(
            decode_assembled(&bytes, options(e).whole_text, &mut frames).unwrap(),
            request
        );
        commands += 1;
    }
    assert_eq!((commands, mismatches), (60, 1));
}

#[test]
fn wire_assembled_bytes() {
    let mut refused_count = 0;
    let mut legal = 0;
    for e in cases()
        .iter()
        .filter(|e| e.id.starts_with("bytes.") && e.data["send"]["method"] == "write.finish")
    {
        let part = cases()
            .iter()
            .find(|p| p.id == e.data["before"][1])
            .unwrap();
        let bytes = BASE64
            .decode(
                part.data["send"]["params"]["data"]
                    .as_str()
                    .unwrap()
                    .as_bytes(),
            )
            .unwrap();
        let mut frames = vec![];
        match decode_assembled(&bytes, false, &mut frames) {
            Err(err) => {
                refused(e, e.data["send"]["id"].as_str(), err);
                refused_count += 1;
            }
            Ok(request) => {
                assert_eq!(e.id, "bytes.digest");
                assert_eq!(request.encode(), bytes);
                assert_eq!(
                    HEXLOWER.encode(&request.digest()),
                    e.data["reply"]["error"]["data"]["detail"]["computed"]
                );
                legal += 1;
            }
        }
    }
    assert_eq!((refused_count, legal), (20, 1));
    let frames: &[&[u8]] = &[b"", b"bad", b"bad"];
    let bytes = RequestV1::signed_entry(deve_model::RepoId([1; 32]), frames)
        .unwrap()
        .encode();
    let mut slices = vec![];
    assert_eq!(
        decode_assembled(&bytes, false, &mut slices)
            .unwrap()
            .encode(),
        bytes
    );
    assert_eq!(slices, frames);
    for end in 0..bytes.len() {
        assert!(decode_assembled(&bytes[..end], false, &mut slices).is_err());
    }
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(matches!(
        decode_assembled(&extra, false, &mut vec![]),
        Err(Error::InvalidParams(InvalidParamsDetail {
            rule: ParamRule::Trailing,
            ..
        }))
    ));
}

fn push(s: &str) -> Push<'_> {
    let Incoming::Push(p) = json::incoming(s).unwrap() else {
        panic!("expected push")
    };
    p
}

#[test]
fn wire_staged_charge() {
    let mut checked = 0;
    for e in cases() {
        let mut charges = HashMap::new();
        let prior = e.data["before"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|name| cases().iter().find(|c| c.id == *name).unwrap());
        for item in prior.chain([e]) {
            for message in &item.pushes {
                let p = push(message);
                match &p {
                    Push::SnapshotBegin(b) => {
                        charges.insert(b.subscription, p.staged_bytes());
                    }
                    Push::SnapshotPart(part) => {
                        *charges.get_mut(&part.subscription).unwrap() += p.staged_bytes()
                    }
                    Push::SnapshotEnd(end) => {
                        assert_eq!(
                            charges.remove(&end.subscription).unwrap() + p.staged_bytes(),
                            end.bytes,
                            "{}",
                            item.id
                        );
                        if e.id == item.id {
                            checked += 1;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    assert_eq!(checked, 16);
    let version = Version {
        count: 65,
        fingerprint: [0; 32],
        frontier_ref: [1; 16],
        heads: None,
    };
    let mut end = CommitEnd {
        subscription: 1,
        message: 1,
        parts: 0,
        cursor: Bytes(vec![]),
        version,
    };
    assert_eq!(Push::CommitEnd(end.clone()).staged_bytes(), 1024 + 65 * 32);
    end.parts = 2;
    assert_eq!(Push::CommitEnd(end).staged_bytes(), 65 * 32);
    let pos = Placement {
        parent: deve_model::NodeId::ROOT,
        name: "é".into(),
    };
    let change = TreeChange {
        id: deve_model::NodeId::from_u64(1),
        kind: deve_model::NodeKind::Doc,
        before: Some(pos.clone()),
        after: Some(pos),
    };
    let mut part = StreamPart {
        subscription: 1,
        message: 2,
        part: 0,
        content: ChangeContent::Tree(vec![change]),
    };
    assert_eq!(
        Push::StreamPart(part.clone()).staged_bytes(),
        1024 + 128 + 152 + 4
    );
    part.part = 1;
    part.content = ChangeContent::Text(vec![
        TextChange::Delete(DeletePayload { pos: 0, len: 1 }),
        TextChange::Insert(InsertChange {
            pos: 1,
            op: deve_model::OpId::from_u64(2),
            offset: 0,
            len: 1,
            author: deve_model::ActorId::ROOT,
            text: "🙂".into(),
        }),
    ]);
    assert_eq!(Push::StreamPart(part).staged_bytes(), 128 + 2 * 104 + 4);
}

#[test]
fn wire_revocation_pages() {
    // Independent check.py filled() output, before base64.
    for (i, expected) in [
        "623d47d289cbbf2a41ef746a2cf6d6125697a2b96c787183073f72aae7fb023f",
        "a8707c3fb793bd9c824b074b482db9c3f68329e7daf342b2325b760b36250c5c",
    ]
    .into_iter()
    .enumerate()
    {
        let e = cases()
            .iter()
            .find(|e| e.id == format!("request.detail.detail-{i}"))
            .unwrap();
        let bytes = BASE64
            .decode(
                e.data["reply"]["result"]["content"]["detail"]
                    .as_str()
                    .unwrap()
                    .as_bytes(),
            )
            .unwrap();
        assert_eq!(HEXLOWER.encode(&record_checksum(&bytes)), expected);
    }
}

#[test]
fn wire_method_and_error_tables() {
    let doc = include_str!("../../../docs/work/2-p6-wire.md");
    let methods: Vec<_> = doc
        .lines()
        .filter_map(|line| line.strip_prefix("### Method `"))
        .map(|s| {
            let name = s.strip_suffix('`').unwrap();
            let method = Method::from_name(name).unwrap();
            assert_eq!(method.name(), name);
            method
        })
        .collect();
    assert_eq!(methods.len(), 42);
    assert_eq!(
        methods
            .iter()
            .filter(|m| matches!(m, Method::Command(_)))
            .count(),
        12
    );
    assert_eq!(methods.iter().filter(|m| m.class().is_write()).count(), 15);
    assert_eq!(
        methods
            .iter()
            .filter(|m| m.class() == Class::Settling)
            .count(),
        14
    );
    assert_eq!(
        methods.iter().filter(|m| m.class() == Class::Bind).count(),
        1
    );

    let mut closes = std::collections::BTreeMap::new();
    for row in doc
        .split_once("| Close code | Reason | When |")
        .unwrap()
        .1
        .lines()
        .skip(2)
        .take_while(|s| s.starts_with('|'))
    {
        let mut cells = row.split('|').skip(1).map(str::trim);
        let number: u16 = cells.next().unwrap().parse().unwrap();
        let reasons = cells.next().unwrap();
        if reasons == "empty" {
            continue;
        }
        for name in reasons.split(", ") {
            assert!(closes.insert(name.trim_matches('`'), number).is_none());
        }
    }
    let rows = doc
        .split_once("| Code | Carried as |")
        .unwrap()
        .1
        .lines()
        .skip(2)
        .take_while(|s| s.starts_with("| `"));
    let mut count = 0;
    for row in rows {
        let cells: Vec<_> = row.split('|').map(str::trim).collect();
        let name = cells[1].trim_matches('`');
        let code = ErrorCode::from_name(name).unwrap();
        assert_eq!(code.name(), name);
        let d = code.disposition();
        assert_eq!(d.number, cells[3].parse().ok(), "{name}");
        assert_eq!(d.reset, cells[2].contains("reset"), "{name}");
        assert_eq!(d.close, closes.remove(name), "{name}");
        assert_eq!(d.close.is_some(), cells[2].contains("close"), "{name}");
        assert_eq!(
            d.connection == Connection::Closed,
            cells[6] == "closed",
            "{name}"
        );
        let assembly = match cells[7] {
            "same" => Assembly::Same,
            "gone" => Assembly::Gone,
            s if s.contains("write.finish") => Assembly::WriteFinish,
            s if s.contains("finish") => Assembly::Finish,
            _ => panic!("{name}"),
        };
        assert_eq!(d.assembly, assembly, "{name}");
        count += 1;
    }
    assert_eq!(count, 61);
    assert!(closes.is_empty());
}
