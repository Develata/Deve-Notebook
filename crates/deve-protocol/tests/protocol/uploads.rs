use super::*;

fn start_write(s: &mut S) -> u32 {
    let v = local(s, "write.begin", begin(6, 2));
    assert_eq!(v["result"]["received"], 0);
    v["result"]["upload_id"].as_u64().unwrap() as u32
}
fn put(s: &mut S, id: u32, i: u32, data: &str, n: u32) {
    assert_eq!(
        local(s, "write.part", part(id, i, data))["result"]["received"],
        n
    );
}
fn gone(s: &mut S, id: u32) {
    assert_eq!(s.deadline(), None);
    refused(s, "write.finish", upload(id), "UnknownUpload");
    next(s);
}

#[test]
fn begin_checks() {
    let mut s = fresh();
    let id = start_write(&mut s);
    for (method, v, code, detail) in [
        (
            "write.begin",
            begin(37, 0),
            "RequestTooLarge",
            json!({"limit":36}),
        ),
        (
            "write.begin",
            begin(0, 0),
            "InvalidParams",
            json!({"field":"total_bytes","rule":"Value"}),
        ),
        (
            "write.begin",
            begin(6, 1),
            "InvalidParams",
            json!({"field":"part_count","rule":"Value"}),
        ),
        (
            "write.begin",
            begin(6, 3),
            "InvalidParams",
            json!({"field":"part_count","rule":"Value"}),
        ),
        (
            "write.begin",
            begin(7, 2),
            "AssemblyLimit",
            json!({"limit":"Connection"}),
        ),
        (
            "frontier.begin",
            frontier(4, 1),
            "AssemblyLimit",
            json!({"limit":"Connection"}),
        ),
        (
            "frontier.begin",
            frontier(37, 10),
            "InvalidParams",
            json!({"field":"total_bytes","rule":"Value"}),
        ),
        (
            "frontier.begin",
            frontier(4 + (1u64 << 37), 1),
            "InvalidParams",
            json!({"field":"total_bytes","rule":"Value"}),
        ),
        (
            "frontier.begin",
            frontier(68, 0),
            "FrontierTooWide",
            json!({"limit":1}),
        ),
        (
            "frontier.begin",
            frontier(36, 8),
            "InvalidParams",
            json!({"field":"part_count","rule":"Value"}),
        ),
        (
            "frontier.finish",
            json!({"upload_id":id}),
            "UnknownUpload",
            json!({}),
        ),
        ("write.abort", upload(9), "UnknownUpload", json!({})),
    ] {
        assert_eq!(refused(&mut s, method, v, code), detail);
        assert_eq!(start_write(&mut s), id);
    }
    assert_eq!(
        local(&mut s, "write.abort", upload(id))["result"],
        json!({})
    );
    gone(&mut s, id);
    assert_eq!(
        local(&mut s, "frontier.begin", frontier(36, 9))["result"]["upload_id"],
        2
    );
    assert_eq!(
        local(&mut s, "frontier.abort", json!({"upload_id":2}))["result"],
        json!({})
    );
    assert_eq!(
        local(&mut s, "write.begin", begin(36, 9))["result"]["upload_id"],
        3
    );
}

#[test]
fn upload_numbers() {
    let a = Admission::new(HostLimits {
        last_upload: 1,
        ..limits()
    })
    .unwrap();
    let mut s = ready(&a);
    assert_eq!(start_write(&mut s), 1);
    assert_eq!(start_write(&mut s), 1);
    local(&mut s, "write.abort", upload(1));
    let mut other = ready(&a);
    local(&mut other, "write.begin", begin(36, 9));
    assert_eq!(
        refused(&mut s, "write.begin", begin(6, 2), "AssemblyLimit")["limit"],
        "Connection"
    );
    next(&mut s);
}

#[test]
fn identity_change() {
    let mut s = fresh();
    for (method, field) in [
        ("write.part", "creating_key"),
        ("write.abort", "request_id"),
        ("write.finish", "digest"),
    ] {
        let id = start_write(&mut s);
        let mut v = if method == "write.part" {
            part(id, 9, "?")
        } else {
            upload(id)
        };
        v[field] = json!("1".repeat(v[field].as_str().unwrap().len()));
        refused(&mut s, method, v, "AssemblyBroken:IdentityChanged");
        gone(&mut s, id);
    }
}

#[test]
fn part_checks() {
    let mut wide = limits();
    wide.wire.message_bytes = MESSAGE_BYTES as u32;
    let mut large = ready(&Admission::new(wide).unwrap());
    let id = start_write(&mut large);
    // An entire decoded chunk has already overflowed this part's place.
    let late = format!("{}Zh==", "YWJj".repeat(1024));
    refused(
        &mut large,
        "write.part",
        part(id, 0, &late),
        "AssemblyBroken:InvalidBase64",
    );
    gone(&mut large, id);

    let mut s = fresh();
    for (index, data, code) in [
        (2, "?", "Gap"),
        (0, "YWJjZGU=Zh==", "InvalidBase64"),
        (0, "YWJjZGVmZh==", "InvalidBase64"),
        (0, "YWJjZGU=", "PartTooLarge"),
        (1, "YWJj", "PartTooLarge"),
        (0, "YWJjZA==", "PartChanged"),
        (0, "YQ==", "PartChanged"),
        (0, "YXo=", "PartChanged"),
    ] {
        let id = start_write(&mut s);
        put(&mut s, id, 0, "YWI=", 1);
        refused(
            &mut s,
            "write.part",
            part(id, index, data),
            &format!("AssemblyBroken:{code}"),
        );
        gone(&mut s, id);
    }
    let id = start_write(&mut s);
    refused(&mut s, "write.part", part(id, 1, "?"), "AssemblyBroken:Gap");
    gone(&mut s, id);
    let id = start_write(&mut s);
    let mut invalid = part(id, 0, "");
    invalid["data"] = Value::Null;
    refused(&mut s, "write.part", invalid, "InvalidParams");
    assert_eq!(start_write(&mut s), id);
    send(
        &mut s,
        &msg("q", "write.part", part(id, 0, "marker")).replace("marker", r#"\ud800"#),
    );
    error(reply(&mut s), "AssemblyBroken:InvalidBase64");
    gone(&mut s, id);
}

#[test]
fn short_or_missing() {
    let mut s = fresh();
    for parts in [
        vec![],
        vec!["YWJjZA=="],
        vec!["", "ZQ=="],
        vec!["YQ==", "ZWY="],
        vec!["YWJjZA==", ""],
    ] {
        let id = start_write(&mut s);
        for (i, p) in parts.iter().enumerate() {
            put(&mut s, id, i as u32, p, i as u32 + 1);
            put(&mut s, id, i as u32, p, i as u32 + 1);
        }
        refused(
            &mut s,
            "write.finish",
            upload(id),
            "AssemblyBroken:Incomplete",
        );
        gone(&mut s, id);
        assert!(s.host_mut().payloads.is_empty());
    }
}

#[test]
fn progress_and_handoff() {
    let mut full = ready(&Admission::new(HostLimits::default()).unwrap());
    let n = 256 << 10;
    let data = format!("{}ZA==", "YWJj".repeat(n / 3));
    let v = local(&mut full, "write.begin", begin(n as u64, 1));
    assert_eq!(v["result"]["upload_id"], 1);
    put(&mut full, 1, 0, &data, 1);
    put(&mut full, 1, 0, &data, 1);
    send(&mut full, &msg("f", "write.finish", upload(1)));
    let bytes = full.host_mut().payloads.pop().unwrap();
    assert_eq!(
        bytes.bytes(),
        format!("{}d", "abc".repeat(n / 3)).as_bytes()
    );

    let mut s = fresh();
    let id = start_write(&mut s);
    put(&mut s, id, 0, "YWJjZA==", 1);
    assert_eq!(
        local(&mut s, "write.begin", begin(6, 2))["result"],
        json!({"received":1,"upload_id":id})
    );
    put(&mut s, id, 1, "ZWY=", 2);
    put(&mut s, id, 0, "YWJjZA==", 2);
    send(&mut s, &msg("f", "write.finish", upload(id)));
    let payload = s.host_mut().payloads.pop().unwrap();
    assert_eq!(
        payload.identity(),
        Identity::Write {
            creating_key: DEVICE,
            request_id: [0; 16],
            digest: [0; 32]
        }
    );
    assert_eq!(payload.bytes(), b"abcdef");
    assert_eq!(
        s.host_mut().jobs.pop().unwrap().method(),
        Some(Method::WriteFinish)
    );
    gone(&mut s, id);
    let id = local(&mut s, "frontier.begin", frontier(4, 1))["result"]["upload_id"].clone();
    let args = json!({"upload_id":id,"index":0,"data":"YWJjZA=="});
    assert_eq!(
        local(&mut s, "frontier.part", args)["result"]["received"],
        1
    );
    send(
        &mut s,
        &msg("f", "frontier.finish", json!({"upload_id":id})),
    );
    let payload = s.host_mut().payloads.pop().unwrap();
    assert_eq!(payload.identity(), Identity::Frontier([0; 32]));
    assert_eq!(payload.bytes(), b"abcd");
    assert_eq!(
        s.host_mut().jobs.pop().unwrap().method(),
        Some(Method::FrontierFinish)
    );
    refused(
        &mut s,
        "frontier.finish",
        json!({"upload_id":id}),
        "UnknownUpload",
    );
    next(&mut s);
}

#[test]
fn deadline() {
    let a = Admission::new(limits()).unwrap();
    let mut s = ready(&a);
    for timer in [false, true] {
        let id = start_write(&mut s);
        assert_eq!(a.available_payload(), 34);
        for (m, v) in [
            ("write.part", part(id, 0, "YWJjZA==")),
            ("write.begin", begin(6, 2)),
            ("write.part", part(id, 0, "YWJjZA==")),
        ] {
            s.receive(9, Input::Text(&msg("q", m, v))).unwrap();
            assert_eq!(reply(&mut s)["result"]["received"], 1);
            assert_eq!(s.deadline(), Some(10));
        }
        if timer {
            s.expire(10);
            assert_eq!(a.available_payload(), 40);
        }
        s.receive(
            10,
            Input::Text(&msg("q", "write.part", part(id, 1, "ZWY="))),
        )
        .unwrap();
        error(reply(&mut s), "UnknownUpload");
        assert_eq!(a.available_payload(), 40);
        gone(&mut s, id);
    }
}

#[test]
fn payload_budget() {
    let mut l = limits();
    l.wire.assemblies_bytes = 6;
    let a = Admission::new(l).unwrap();
    let mut s = ready(&a);
    let mut other = ready(&a);
    let id = start_write(&mut s);
    assert_eq!(a.available_payload(), 0);
    assert_eq!(
        refused(
            &mut other,
            "frontier.begin",
            frontier(4, 1),
            "AssemblyLimit"
        )["limit"],
        "Host"
    );
    next(&mut other);
    put(&mut s, id, 0, "YWJjZA==", 1);
    put(&mut s, id, 1, "ZWY=", 2);
    send(&mut s, &msg("f", "write.finish", upload(id)));
    let payload = s.host_mut().payloads.pop().unwrap();
    drop(s);
    assert_eq!(a.available_payload(), 0);
    assert_eq!(
        refused(&mut other, "write.begin", begin(6, 2), "AssemblyLimit")["limit"],
        "Host"
    );
    std::thread::spawn(move || drop(payload)).join().unwrap();
    assert_eq!(start_write(&mut other), 1);
    other.disconnect();
    assert_eq!(a.available_payload(), 6);
}
