use super::*;

fn bind(key: SignerKey) -> String {
    Outgoing::Call(
        "b",
        &Call::SessionBind(SessionBind {
            key,
            signature: Signature([7; 64]),
        }),
    )
    .to_json()
}
fn bound(s: &mut S) -> Value {
    let t = s.host_mut().pending.take().unwrap();
    s.bound(t, None).unwrap();
    assert!(!s.can_read());
    reply(s)
}
fn paused(s: &mut S, text: &str) {
    assert!(!s.can_read());
    assert_eq!(s.receive(0, Input::Text(text)), Err(SessionError::Paused));
}

#[test]
fn order_and_recovery() {
    let mut s = start(&Admission::new(limits()).unwrap());
    refused(&mut s, "unknown", Value::Null, "HelloRequired");
    send(&mut s, &hello());
    opened(&mut s, None);
    reply(&mut s);
    local(&mut s, "write.begin", begin(4, 1));
    for (input, id, code, reason) in [
        (Input::Binary(1024), None, "InvalidRequest", "Binary"),
        (
            Input::Text(r#"{"id":null,"id":3,}"#),
            None,
            "ParseError",
            "",
        ),
        (Input::Text("[]"), None, "InvalidRequest", "Batch"),
        (Input::Text("false"), None, "InvalidRequest", "NotObject"),
        (
            Input::Text(r#"{"id":null,"id":"x"}"#),
            None,
            "InvalidRequest",
            "Duplicate",
        ),
        (
            Input::Text(r#"{"id":"x","extra":0}"#),
            Some("x"),
            "InvalidRequest",
            "Unknown",
        ),
        (
            Input::Text(r#"{"id":"x"}"#),
            Some("x"),
            "InvalidRequest",
            "Version",
        ),
        (
            Input::Text(r#"{"id":"x","jsonrpc":"2.0"}"#),
            Some("x"),
            "InvalidRequest",
            "Method",
        ),
        (
            Input::Text(&msg("x", "hello", Value::Null)),
            Some("x"),
            "InvalidRequest",
            "HelloRepeated",
        ),
        (
            Input::Text(&msg("x", "unknown", Value::Null)),
            Some("x"),
            "MethodNotFound",
            "",
        ),
        (
            Input::Text(&msg("x", "write.finish", Value::Null)),
            Some("x"),
            "InvalidParams",
            "",
        ),
    ] {
        s.receive(0, input).unwrap();
        paused(&mut s, &hello());
        let v = reply(&mut s);
        assert_eq!(v.get("id"), Some(&json!(id)));
        let detail = error(v, code);
        if !reason.is_empty() {
            assert_eq!(detail["reason"], reason);
        }
        assert_eq!(
            local(&mut s, "write.begin", begin(4, 1))["result"]["upload_id"],
            1
        );
    }
    next(&mut s);
}

#[test]
fn size_and_id_closes() {
    for input in [
        Input::TooLarge,
        Input::Binary(1025),
        Input::Text(&"[".repeat(1025)),
    ] {
        let mut s = fresh();
        local(&mut s, "write.begin", begin(4, 1));
        s.receive(0, input).unwrap();
        assert_eq!(s.take_close(), None);
        let v = reply(&mut s);
        assert_eq!(v.get("id"), Some(&Value::Null));
        assert_eq!(error(v, "MessageTooLarge")["limit"], 1024);
        closed(&mut s, ErrorCode::MessageTooLarge);
    }
    for duplicate in [false, true] {
        let mut s = fresh();
        local(&mut s, "write.begin", begin(4, 1));
        if duplicate {
            send(&mut s, &msg("x", "repo.status", json!({})));
            let answer = answer(s.host_mut().jobs.pop().unwrap());
            assert!(s.reply(answer).is_ok());
            send(&mut s, r#"{"id":"\u0078","extra":0}"#);
            closed(&mut s, ErrorCode::DuplicateCallId);
        } else {
            send(&mut s, r#"{"id":null,"extra":0}"#);
            closed(&mut s, ErrorCode::InvalidCallId);
        }
    }
}

#[test]
fn opening_and_binding() {
    for (author, target) in [
        (Some(AUTHOR), DEVICE),
        (None, DEVICE),
        (Some(AUTHOR), OTHER),
    ] {
        let mut s = start(&Admission::new(limits()).unwrap());
        assert!(s.host_mut().pending.is_none());
        send(&mut s, &hello());
        assert_eq!(s.phase(), Phase::Opening);
        let behind = bind(target);
        paused(&mut s, &behind);
        assert!(s.take_reply().is_none());
        opened(&mut s, author);
        paused(&mut s, &behind);
        let v = reply(&mut s);
        let r = &v["result"];
        assert_eq!(v["id"], "h");
        assert_eq!(
            r["limits"].to_string(),
            serde_json::from_str::<Value>(&limits().wire.to_json())
                .unwrap()
                .to_string()
        );
        assert_eq!(r["instance"], "/w==");
        assert_eq!(r["host_key"], key(DEVICE));
        assert_eq!(r["repo"], "09".repeat(32));
        assert_eq!(r["challenge"].to_string(), context().challenge.to_json());
        assert_eq!(r["capabilities"], json!([]));
        assert_eq!(
            r.get("author").cloned(),
            author.map(|_| json!("04".repeat(32)))
        );
        send(&mut s, &behind);
        assert_eq!(s.phase(), Phase::Binding(target));
        assert_eq!(s.host_mut().switch, Some(target));
        let write = msg("w", "entry.submit", entry(target));
        paused(&mut s, &write);
        let v = bound(&mut s);
        assert_eq!(v["id"], "b");
        assert_eq!(v["result"]["key"], key(target));
        assert_eq!(
            v["result"].get("author").is_some(),
            target == DEVICE && author.is_some()
        );
        if target == DEVICE {
            assert_eq!(v["result"]["author"], r["author"]);
        }
        send(&mut s, &write);
        assert_eq!(
            s.host_mut().jobs.pop().unwrap().method(),
            Some(Method::EntrySubmit)
        );
    }
}

#[test]
fn incompatible() {
    for (params, reason) in [
        (
            json!({"version":2,"bad":true}),
            json!({"version":{"supported":[1]}}),
        ),
        (
            json!({"version":1,"client":{"name":"","version":""},"required_capabilities":["","x"],"repo":"0909090909090909090909090909090909090909090909090909090909090909","instance":"/w=="}),
            json!({"capability":{"index":0}}),
        ),
    ] {
        let mut s = start(&Admission::new(limits()).unwrap());
        send(&mut s, &msg("x", "hello", params));
        assert!(s.host_mut().pending.is_none());
        assert_eq!(s.take_close(), None);
        assert_eq!(error(reply(&mut s), "IncompatibleClient")["reason"], reason);
        closed(&mut s, ErrorCode::IncompatibleClient);
    }
}

fn hex<const N: usize>(v: &Value) -> [u8; N] {
    let s = v.as_str().unwrap();
    assert_eq!(s.len(), N * 2);
    std::array::from_fn(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
}
#[test]
fn proof_vector() {
    let vectors: Value = serde_json::from_str(include_str!(
        "../../../../docs/research/2026-12-02-s2-vectors/vectors.json"
    ))
    .unwrap();
    let v = &vectors["sessions"]["S1"];
    let message: [u8; 99] = hex(&v["message"]);
    let key = SignerKey(hex(&v["key"]));
    let signature = Signature(hex(&v["signature"]));
    for verdict in [false, true] {
        let ctx = Context {
            repo: RepoId(message[3..35].try_into().unwrap()),
            challenge: Bytes32(hex(&v["challenge"])),
            ..context()
        };
        let mut s = Session::new(
            Admission::new(limits()).unwrap().reserve().unwrap(),
            ctx,
            Fake {
                verdict,
                ..Fake::default()
            },
        )
        .unwrap();
        send(&mut s, &hello());
        opened(&mut s, Some(AUTHOR));
        reply(&mut s);
        local(&mut s, "frontier.begin", frontier(4, 1));
        send(
            &mut s,
            &Outgoing::Call(
                "b",
                &Call::SessionBind(SessionBind {
                    key,
                    signature: signature.clone(),
                }),
            )
            .to_json(),
        );
        assert_eq!(
            s.host_mut().proof.take(),
            Some((key, message, signature.clone()))
        );
        if verdict {
            assert_eq!(s.host_mut().switch, Some(key));
            assert!(bound(&mut s)["result"].get("author").is_none());
            assert_eq!(s.deadline(), Some(10));
            next(&mut s);
        } else {
            assert!(s.host_mut().switch.is_none());
            assert_eq!(s.take_close(), None);
            error(reply(&mut s), "BadSessionProof");
            closed(&mut s, ErrorCode::BadSessionProof);
        }
    }
}

fn forbidden(s: &mut S, reason: &str) {
    send(s, &bind(ROOT));
    assert_eq!(error(reply(s), "BindNotAllowed")["reason"], reason);
    assert!(s.host_mut().proof.is_none());
    next(s);
}
#[test]
fn bind_marks() {
    let mut s = fresh();
    forbidden(&mut s, "RootKey");
    forbidden(&mut s, "AlreadySent");
    let mut s = fresh();
    refused(&mut s, "session.bind", json!({}), "InvalidParams");
    forbidden(&mut s, "AlreadySent");
    for method in ["entry.submit", "write.begin", "write.finish", "redo.ops"] {
        let mut s = fresh();
        refused(&mut s, method, json!({}), "InvalidParams");
        forbidden(&mut s, "AfterWrite");
        forbidden(&mut s, "AlreadySent");
    }
    let mut s = fresh();
    send(
        &mut s,
        r#"{"method":"entry.submit","jsonrpc":"2.0","params":{}}"#,
    );
    assert!(s.take_reply().is_none() && s.host_mut().jobs.is_empty());
    send(&mut s, r#"{"id":"q","method":"write.begin"}"#);
    error(reply(&mut s), "InvalidRequest");
    refused(&mut s, "write.abort", upload(1), "UnknownUpload");
    refused(&mut s, "write.part", part(1, 0, ""), "UnknownUpload");
    local(&mut s, "frontier.begin", frontier(4, 1));
    send(&mut s, &bind(DEVICE));
    bound(&mut s);
    assert_eq!(s.deadline(), Some(10));
    next(&mut s);
}

#[test]
fn whole_text_follows_host_limits() {
    let mut edit = wrapper();
    edit["repo"] = json!("09".repeat(32));
    edit["author"] = json!("04".repeat(32));
    edit["method_version"] = json!(1);
    edit["doc"] = key(OTHER);
    edit["branch"] = json!("00".repeat(16));
    edit["base"] = json!([]);
    edit["intent"] = json!("01".repeat(16));
    edit["merge"] = json!(false);
    edit["input"] = json!({"whole":"hello"});
    let text = msg("w", "doc.edit", edit);
    for whole_text in [false, true] {
        let admission = Admission::new(HostLimits {
            whole_text,
            ..limits()
        })
        .unwrap();
        let mut s = ready(&admission);
        send(&mut s, &text);
        if whole_text {
            assert!(s.take_reply().is_none(), "expected doc.edit dispatch");
            let ticket = s.host_mut().jobs.pop().unwrap();
            assert_eq!(ticket.id(), "w");
            assert_eq!(ticket.method().unwrap().name(), "doc.edit");
        } else {
            assert!(s.host_mut().jobs.is_empty());
            assert_eq!(
                error(reply(&mut s), "InvalidParams"),
                json!({"field":"input.whole","rule":"Unsupported"})
            );
        }
    }
}

#[test]
fn creating_keys() {
    let mut s = fresh();
    let mut f = frontier(36, 9);
    f["digest"] = json!("11".repeat(32));
    let open = local(&mut s, "frontier.begin", f)["result"]["upload_id"].clone();
    // One head: the count 1, then four bytes of it.
    let first = json!({"upload_id":open,"index":0,"data":"AAAAAQ=="});
    assert_eq!(
        local(&mut s, "frontier.part", first)["result"]["received"],
        1
    );
    let mut cmd = wrapper();
    cmd["creating_key"] = key(OTHER);
    for (name, value) in [
        ("repo", key(OTHER)),
        ("author", key(OTHER)),
        ("method_version", json!(1)),
        ("name", json!("main")),
        ("intent", json!("00".repeat(16))),
        ("to", json!("00".repeat(16))),
    ] {
        cmd[name] = value;
    }
    refused(&mut s, "branch.alias.put", cmd.clone(), "AliasReserved");
    next(&mut s);
    cmd["name"] = json!("ok");
    let mut edit = cmd.clone();
    edit.as_object_mut().unwrap().remove("name");
    edit.as_object_mut().unwrap().remove("to");
    edit["branch"] = json!("01".repeat(16));
    edit["base"] = json!([]);
    edit["doc"] = key(OTHER);
    edit["merge"] = json!(false);
    edit["input"] = json!({"splices":[{"pos":2,"len":1,"text":""},{"pos":1,"len":1,"text":""}]});
    refused(&mut s, "doc.edit", edit, "SplicesOutOfOrder");
    next(&mut s);
    let mut b = begin(100, 0);
    b["creating_key"] = key(OTHER);
    for (method, v) in [
        ("branch.alias.put", cmd.clone()),
        ("entry.submit", entry(OTHER)),
        ("write.begin", b),
    ] {
        assert_eq!(
            refused(&mut s, method, v, "CreatingKeyMismatch")["session_key"],
            key(DEVICE)
        );
        assert_eq!(s.deadline(), Some(10));
        next(&mut s);
    }
    cmd["creating_key"] = key(DEVICE);
    send(&mut s, &msg("w", "branch.alias.put", cmd));
    assert!(matches!(
        s.host_mut().jobs.pop().unwrap().method(),
        Some(Method::Command(_))
    ));
    // The refusals left the open Frontier whole: the part sent before them is
    // still held, the rest follow in order, and the host gets the bytes and the
    // digest that were sent.
    for index in 1..9 {
        let args = json!({"upload_id":open,"index":index,"data":"YWJjZA=="});
        assert_eq!(
            local(&mut s, "frontier.part", args)["result"]["received"],
            index + 1
        );
    }
    send(
        &mut s,
        &msg("f", "frontier.finish", json!({"upload_id":open})),
    );
    let payload = s.host_mut().payloads.pop().unwrap();
    assert_eq!(payload.identity(), Identity::Frontier([0x11; 32]));
    let mut bytes = vec![0, 0, 0, 1];
    bytes.extend(b"abcd".repeat(8));
    assert_eq!(payload.bytes(), bytes);
    assert_eq!(
        s.host_mut().jobs.pop().unwrap().method(),
        Some(Method::FrontierFinish)
    );
}

fn answer(t: Ticket) -> Answer {
    t.answer(Err(&Error::NotInitialized(Empty {})))
        .ok()
        .unwrap()
}

#[test]
fn slots_and_ids() {
    let mut s = fresh();
    for id in ["a", "b"] {
        send(&mut s, &msg(id, "repo.status", json!({})));
    }
    let a = answer(s.host_mut().jobs.remove(0));
    let b = answer(s.host_mut().jobs.pop().unwrap());
    assert!(s.reply(a).is_ok());
    let b = s.reply(b).err().unwrap();
    assert!(s.can_read());
    send(&mut s, "[");
    paused(&mut s, &hello());
    assert_eq!(s.host_mut().free, 0);
    assert_eq!(reply(&mut s)["id"], "a");
    assert_eq!(s.host_mut().free, 1);
    error(reply(&mut s), "ParseError");
    assert!(s.reply(b).is_ok());
    send(&mut s, &msg("a", "repo.status", json!({})));
    assert_eq!(s.host_mut().jobs.pop().unwrap().id(), "a");
    assert_eq!(reply(&mut s)["id"], "b");
    assert_eq!(s.host_mut().free, 2);
}

#[test]
fn in_flight() {
    let x = msg("x", "repo.status", json!({}));
    let y = msg("y", "repo.status", json!({}));
    for (calls, call_bytes) in [(2, 4096), (8, 1024 + x.len() as u64)] {
        let mut s = ready(
            &Admission::new(HostLimits {
                calls,
                call_bytes,
                ..limits()
            })
            .unwrap(),
        );
        send(&mut s, &x);
        assert!(s.can_read());
        send(&mut s, &y);
        paused(&mut s, &hello());
        let t = s.host_mut().jobs.pop().unwrap();
        assert!(s.reply(answer(t)).is_ok());
        paused(&mut s, &hello());
        reply(&mut s);
        assert!(s.can_read());
        send(&mut s, &y);
        paused(&mut s, &hello());
        drop(s.host_mut().jobs.pop().unwrap());
        assert!(s.can_read());
    }
}
#[test]
fn decode_charge() {
    use deve_protocol::limits::DECODE_PEAK_BYTES;
    assert_eq!(DECODE_PEAK_BYTES, 9 << 20); // deve-model's json_memory_bounds
    // Its worst modelled peak, 8,404,992, plus the 64 KiB it must keep free.
    const { assert!(DECODE_PEAK_BYTES >= 8_404_992 + (64 << 10)) };
    let cost = HostLimits::default().reservation_bytes();
    let admission = |connection_bytes| {
        Admission::new(HostLimits {
            connection_bytes,
            ..HostLimits::default()
        })
    };
    assert!(admission(DECODE_PEAK_BYTES - 1).is_err());
    assert!(admission(DECODE_PEAK_BYTES).unwrap().reserve().is_none());
    for n in [1, 3] {
        let exact = DECODE_PEAK_BYTES + n * cost;
        for (bytes, expected) in [(exact, n), (exact - 1, n - 1)] {
            let a = admission(bytes).unwrap();
            let held: Vec<_> = std::iter::from_fn(|| a.reserve()).collect();
            assert_eq!(held.len() as u64, expected, "budget={bytes}");
        }
    }
}

/// The records quote the default reservation and what it comes to; this keeps
/// them as computed.
#[test]
fn the_documented_reservation_is_the_computed_one() {
    fn grouped(n: u64) -> String {
        let digits = n.to_string();
        let mut out = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(c);
        }
        out
    }
    let limits = HostLimits::default();
    let (host, cost) = (limits.host_bytes(), limits.reservation_bytes());
    let mib = |n: u64| (host + n * cost) as f64 / f64::from(1 << 20);
    let part9 = include_str!("../../../../docs/work/2-p6-9.md");
    for quoted in [
        format!("A connection reserves {} bytes", grouped(cost)),
        format!(
            "is {} + n × {}: {:.1} MiB for 8, {:.1} MiB for 12.",
            grouped(host),
            grouped(cost),
            mib(8),
            mib(12)
        ),
        format!("{:.1} MiB at 12", mib(12)),
    ] {
        assert!(part9.contains(&quoted), "{quoted}");
    }
    let quoted = format!("{} bytes a connection by default", grouped(cost));
    assert!(
        include_str!("../../../../docs/work/2-p6.md").contains(&quoted),
        "{quoted}"
    );
}

#[test]
fn reservations() {
    let cost = limits().reservation_bytes();
    for (connections, bytes) in [(1, 3 * cost), (3, 2 * cost - 1)] {
        let a = Admission::new(HostLimits {
            connections,
            connection_bytes: deve_protocol::limits::DECODE_PEAK_BYTES + bytes,
            ..limits()
        })
        .unwrap();
        let mut s = ready(&a);
        for id in ["a", "b"] {
            send(&mut s, &msg(id, "entry.submit", entry(DEVICE)));
        }
        let jobs = std::mem::take(&mut s.host_mut().jobs);
        drop(s);
        assert!(a.reserve().is_none());
        let mut jobs = jobs;
        jobs.pop();
        assert!(a.reserve().is_none());
        std::thread::spawn(move || drop(jobs)).join().unwrap();
        let permit = a.reserve().unwrap();
        let codec = permit.codec_guard();
        drop(permit);
        assert!(a.reserve().is_none());
        drop(codec);
        assert!(a.reserve().is_some());
    }
}

#[test]
fn suspended_success_refused() {
    for binding in [false, true] {
        let mut s = if binding {
            fresh()
        } else {
            start(&Admission::new(limits()).unwrap())
        };
        let input = if binding { bind(OTHER) } else { hello() };
        send(&mut s, &input);
        let t = s.host_mut().pending.take().unwrap();
        let success = Reply::SessionBind(SessionBindResult {
            key: OTHER,
            author: None,
        });
        let a = t.answer(Ok(&success)).ok().unwrap();
        assert!(s.reply(a).is_err());
        assert!(!s.can_read());
        assert!(s.take_reply().is_none());
    }
}
