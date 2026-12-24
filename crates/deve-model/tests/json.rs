//! Faults and limits outside the example table.
use deve_model::{
    json::{self, Encode, Incoming, Options, Refusal, Scratch},
    request::{Command, EditInput},
    wire::*,
};
use std::borrow::Cow;

fn call<'a>(s: &'a str, scratch: &'a mut Scratch) -> Result<Call<'a>, Error<'static>> {
    json::parse_call(s)
        .unwrap()
        .unwrap()
        .method(true)?
        .decode(Options::default(), scratch)
}
fn invalid(s: &str, field: &str, rule: ParamRule) {
    assert_eq!(
        call(s, &mut Scratch::default()).unwrap_err(),
        Error::InvalidParams(InvalidParamsDetail {
            field: field.to_owned().into(),
            rule
        })
    );
}

#[test]
fn json_order_and_syntax() {
    for invalid in [
        r#"{"id":"a","id":"a","x":"\u000G"}"#,
        r#"{"bad":[0,]}"#,
        r#"{"bad":01}"#,
        r#"{"id":null,"bad":"\xFF"}"#,
        "{\"a\":\"\n\"}",
        r#"{"id":"a"} {}"#,
    ] {
        assert!(
            matches!(
                json::parse_call(invalid),
                Err(Refusal::Answer(Error::ParseError(_)))
            ),
            "{invalid}"
        );
    }
    assert!(matches!(
        json::parse_call(r#"{"\ud800":1,"\uD800":2}"#),
        Err(Refusal::Answer(Error::InvalidRequest(
            InvalidRequestDetail {
                reason: InvalidRequestReason::Duplicate
            }
        )))
    ));
    assert!(
        json::parse_call(r#"{"\ud800":1,"\uD801":2}"#)
            .unwrap()
            .is_none()
    );
    let deep = format!("{}0{}", "[".repeat(127), "]".repeat(127));
    assert!(matches!(
        json::parse_call(&deep),
        Err(Refusal::Answer(Error::InvalidRequest(_)))
    ));
    assert!(matches!(
        json::parse_call(&format!("[{deep}]")),
        Err(Refusal::Answer(Error::ParseError(_)))
    ));
    let allowed = "A.z:0_-1".repeat(16);
    let s =
        format!(r#"{{"id":"{allowed}","jsonrpc":"2.0","method":"write.finish","params":null}}"#);
    let env = json::parse_call(&s).unwrap().unwrap();
    assert!(matches!(env.id, Cow::Borrowed(_)));
    let pending = env.method(true).unwrap();
    assert_eq!(pending.method.class(), Class::Settling);
    assert!(pending.method.class().is_write());
    invalid(&s, "params", ParamRule::Null);
    for (m, class) in [
        (Method::SessionBind, Class::Bind),
        (Method::WriteBegin, Class::Write),
        (Method::EntrySubmit, Class::Settling),
        (Method::WritePart, Class::Ordinary),
        (Method::WriteAbort, Class::Ordinary),
    ] {
        assert_eq!(m.class(), class);
    }
    for number in ["1e400".to_owned(), "9".repeat(400), "-0".into()] {
        invalid(
            &format!(
                r#"{{"jsonrpc":"2.0","id":"a","method":"stream.close","params":{{"subscription":{number}}}}}"#
            ),
            "subscription",
            ParamRule::Integer,
        );
    }
    let branch = "0".repeat(32);
    let id = "1".repeat(64);
    let s = format!(
        r#"{{"jsonrpc":"2.0","id":"a","method":"view.get","params":{{"branch":"{branch}","at":{{"frontier":["{id}","{id}","X"]}}}}}}"#
    );
    invalid(&s, "at.frontier[2]", ParamRule::Hex);
    invalid(
        &s.replace("\"X\"", &format!("\"{id}\"")),
        "at.frontier[1]",
        ParamRule::Order,
    );
}

#[test]
fn json_member_order() {
    use std::fmt::Write;
    let env = json::parse_call(r#"{"\u0069\u0064":"a"}"#)
        .unwrap()
        .unwrap();
    assert_eq!(env.id, "a");
    let mut extra = String::new();
    for i in 0..5000 {
        write!(extra, r#""x{i}":0,"#).unwrap();
    }
    let call = |fields: &str| {
        format!(r#"{{"jsonrpc":"2.0","id":"a","method":"stream.close","params":{{{fields}}}}}"#)
    };
    for fields in [
        r#""\u0073\u0075\u0062\u0073\u0063\u0072\u0069\u0070\u0074\u0069\u006f\u006e":false"#
            .into(),
        format!(r#"{extra}"subscripti\u006fn":false"#),
        format!(r#""subscription":false,{extra}"x0":1"#),
    ] {
        invalid(&call(&fields), "subscription", ParamRule::Type);
    }
    for fields in [
        format!(r#""subscription":false,{extra}"subscripti\u006fn":1"#),
        format!(r#"{extra}"subscription":1,"subscription":false"#),
    ] {
        invalid(&call(&fields), "subscription", ParamRule::Duplicate);
    }
    invalid(
        &call(&format!(r#"{extra}"\u00780":1,"subscription":1"#)),
        "params",
        ParamRule::Unknown,
    );
    for (first, last) in [
        ("other", r#"\u006fther"#),
        ("id", r#"\u0069d"#),
        (r#"\ud800"#, r#"\uD800"#),
        ("🙂", r#"\ud83d\ude42"#),
    ] {
        let s = format!(r#"{{"{first}":1,{extra}"{last}":2}}"#);
        assert!(matches!(
            json::parse_call(&s),
            Err(Refusal::Answer(Error::InvalidRequest(
                InvalidRequestDetail {
                    reason: InvalidRequestReason::Duplicate
                }
            )))
        ));
    }
}

#[test]
fn json_base64_and_frames() {
    let make = |v: &str| {
        format!(
            r#"{{"jsonrpc":"2.0","id":"a","method":"entry.submit","params":{{"creating_key":"{k}","request_id":"{r}","digest":"{k}","repo":"{k}","frames":["","{v}","Zg=="]}}}}"#,
            k = "0".repeat(64),
            r = "0".repeat(32)
        )
    };
    for s in [
        "Zg==Zg==", "Zm8=Zg==", "AA=A", "Zh==", "Zg", "====", "Zg== ",
    ] {
        invalid(&make(s), "frames[1]", ParamRule::Base64);
    }
    let text = make("Zm8=");
    let mut scratch = Scratch::default();
    let Call::EntrySubmit(entry) = call(&text, &mut scratch).unwrap() else {
        panic!()
    };
    let frames: Vec<_> = entry.frames.iter().collect();
    assert_eq!(frames, [b"".as_slice(), b"fo", b"f"]);
    assert_eq!(frames[1].as_ptr_range().end, frames[2].as_ptr());
    let p = r#"{"jsonrpc":"2.0","id":"a","method":"frontier.part","params":{"upload_id":1,"index":0,"data":"\ud800A\udfff"}}"#;
    let Call::FrontierPart(part) = call(p, &mut scratch).unwrap() else {
        panic!()
    };
    assert_eq!(part.data.as_bytes(), b"\xed\xa0\x80A\xed\xbf\xbf");
    assert_eq!(part.data.to_json(), r#""\ud800A\udfff""#);
}

#[test]
fn json_full_escaped_splices() {
    let mut message = format!(
        r#"{{"jsonrpc":"2.0","id":"a","method":"doc.edit","params":{{"creating_key":"{k}","request_id":"{r}","digest":"{k}","repo":"{k}","method_version":1,"author":"{k}","doc":"{k}","branch":"{r}","base":[],"intent":"{r}","merge":false,"input":{{"splices":["#,
        k = "0".repeat(64),
        r = "0".repeat(32)
    );
    let item = r#"{"pos":0,"len":0,"text":"\n"}"#;
    let end = "]}}}";
    let count = (MESSAGE_BYTES - message.len() - end.len()) / (item.len() + 1);
    assert!(count > 60_000);
    for i in 0..count {
        if i > 0 {
            message.push(',');
        }
        message.push_str(item);
    }
    message.push_str(end);
    message.extend(std::iter::repeat_n(' ', MESSAGE_BYTES - message.len()));
    assert_eq!(message.len(), MESSAGE_BYTES);
    let mut scratch = Scratch::default();
    let Call::Command(c) = call(&message, &mut scratch).unwrap() else {
        panic!()
    };
    let Command::DocEdit {
        input: EditInput::Splices(splices),
        ..
    } = c.command.command()
    else {
        panic!()
    };
    assert_eq!(splices.len(), count);
    assert!(splices.iter().all(|s| s.text == "\n"));
    assert!(
        splices
            .windows(2)
            .all(|w| w[0].text.as_bytes().as_ptr_range().end == w[1].text.as_ptr())
    );
    let prefix = message.split_once(item).unwrap().0;
    let short = format!("{prefix}{item},{item},{item}{end}");
    let mixed = short.replacen(r#""\n""#, r#""plain""#, 1).replacen(
        r#""\n""#,
        r#""é\uD83D\uDE42\u0000""#,
        1,
    );
    let Call::Command(c) = call(&mixed, &mut scratch).unwrap() else {
        panic!()
    };
    let Command::DocEdit {
        input: EditInput::Splices(v),
        ..
    } = c.command.command()
    else {
        panic!()
    };
    assert_eq!([v[0].text, v[1].text, v[2].text], ["plain", "é🙂\0", "\n"]);
    let bad = message.replacen(r#""\n""#, r#""\ud800""#, 1);
    invalid(&bad, "input.splices[0].text", ParamRule::Surrogate);
}

/// The splices of an edit apart from their message, as a file has them.
#[test]
fn json_splices_alone() {
    let mut scratch = Scratch::default();
    let text = " [{\"pos\":1,\"len\":2,\"text\":\"a\\n\"},{\"text\":\"b\",\"len\":0,\"pos\":9}]\n";
    // Twice: what the first left in the scratch is none of the second's.
    for _ in 0..2 {
        let EditInput::Splices(v) = json::splices(text, &mut scratch).unwrap().unwrap() else {
            panic!("splices");
        };
        let v: Vec<_> = v.iter().map(|s| (s.pos, s.len, s.text)).collect();
        assert_eq!(v, [(1, 2, "a\n"), (9, 0, "b")]);
    }
    for (text, found) in [("[]", Some(true)), ("", None), ("[", None), ("[] []", None)] {
        let read = json::splices(text, &mut scratch);
        assert_eq!(read.map(|read| read.is_ok()), found, "{text}");
    }
    for (text, field, rule) in [
        ("{}", "splices", ParamRule::Type),
        ("[1]", "[0]", ParamRule::Type),
        (r#"[{"pos":0,"len":0}]"#, "[0].text", ParamRule::Missing),
        (
            r#"[{"pos":-1,"len":0,"text":""}]"#,
            "[0].pos",
            ParamRule::Integer,
        ),
    ] {
        let error = json::splices(text, &mut scratch).unwrap().unwrap_err();
        let expected = InvalidParamsDetail {
            field: field.into(),
            rule,
        };
        assert_eq!(error, Error::InvalidParams(expected), "{text}");
    }
    // The rule of the whole array too: the second starts inside the first.
    let text =
        r#"[{"pos":0,"len":1,"text":""},{"pos":2,"len":2,"text":""},{"pos":3,"len":0,"text":"a"}]"#;
    let error = json::splices(text, &mut scratch).unwrap().unwrap_err();
    assert_eq!(error, Error::SplicesOutOfOrder(SpliceIndex { index: 2 }));
}

#[test]
fn json_client_strict() {
    for (code, rule) in [
        ("null", ParamRule::Null),
        (r#""-32602""#, ParamRule::Type),
        ("1e400", ParamRule::Integer),
    ] {
        let s = format!(r#"{{"jsonrpc":"2.0","id":"a","error":{{"code":{code}}}}}"#);
        assert_eq!(
            json::incoming(&s).unwrap_err(),
            Error::InvalidParams(InvalidParamsDetail {
                field: "error.code".into(),
                rule
            })
        );
    }
    for s in [
        r#"{"jsonrpc":"2.0","id":"a","result":{},"extra":1}"#,
        r#"{"jsonrpc":"2.0","id":null,"result":{}}"#,
        r#"{"jsonrpc":"2.0","id":"a","result":null}"#,
        r#"{"jsonrpc":"2.0","id":"a","result":{},"result":{}}"#,
        r#"{"jsonrpc":"2.0","id":"a","error":{"code":-32602,"message":"MethodNotFound","data":{"code":"MethodNotFound","detail":{}}}}"#,
        r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"ParseError","data":{"code":"AliasReserved","detail":{}}}}"#,
        r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"ParseError","data":{"code":"ParseError","detail":{"x":0}}}}"#,
        r#"{"jsonrpc":"2.0","method":"stream.reset","params":{"subscription":1,"message":"1","code":"StoreIo","detail":{}}}"#,
        r#"{"jsonrpc":"2.0","method":"stream.reset","params":{"subscription":1,"message":"1","code":"SnapshotTooLarge","detail":{}}}"#,
        r#"{"jsonrpc":"2.0","method":"snapshot.part","params":{"subscription":1,"message":"1","part":0,"content":{"tree":[],"tree":[]}}}"#,
    ] {
        assert!(json::incoming(s).is_err(), "{s}");
    }
    for result in [
        r#"{"outcome":{"receipt":null}}"#,
        r#"{"outcome":"waiting","extra":false}"#,
        r#"{"outcome":"other"}"#,
        r#"{"outcome":"waiting","out\u0063ome":"waiting"}"#,
    ] {
        let msg = format!(r#"{{"jsonrpc":"2.0","id":"a","result":{result}}}"#);
        let Incoming::Result(r) = json::incoming(&msg).unwrap() else {
            panic!()
        };
        assert!(r.decode(Method::RequestStatus).is_err());
    }
    assert!(json::pipe(r#"{"event":{"failed":{"code":"EndpointRefused","detail":{}}}}"#).is_err());
    assert!(json::pipe(r#"{"event":{"failed":{"code":"StoreStopped","detail":{}}}}"#).is_err());
}

#[test]
fn json_field_bounds() {
    use Kind::*;
    use Side::*;
    use serde_json::Value;

    #[derive(Clone, Copy)]
    enum Side {
        Send,
        Reply,
        Failure,
        Push,
    }
    enum Kind {
        Ids,
        Rows,
        Text,
        Number,
    }

    fn decode(s: &str, side: Side, method: Method) -> Result<(), Error<'static>> {
        match side {
            Send => {
                let pending = json::parse_call(s).unwrap().unwrap().method(true)?;
                let options = Options {
                    window_min_bytes: MIN_WINDOW,
                    ..Options::default()
                };
                pending.decode(options, &mut Scratch::default()).map(drop)
            }
            Reply => {
                let Incoming::Result(r) = json::incoming(s)? else {
                    panic!()
                };
                r.decode(method).map(drop)
            }
            Failure | Push => json::incoming(s).map(drop),
        }
    }

    // Use a negotiated minimum distinct from the default.
    const MIN_WINDOW: u32 = 4096;
    let max = u64::from(u32::MAX);
    let min = u64::from(MIN_WINDOW);
    let examples = deve_model::testkit::examples();
    #[rustfmt::skip]
    let cases = [
        ("frontier.finish", Reply, "version.heads", Ids, 0, Some(64)),
        ("view.get.docs", Send, "scope.docs", Ids, 0, Some(30_000)),
        ("tree.list", Reply, "nodes[0].name", Text, 1, Some(255)),
        ("stream.commit.tree", Push, "params.content.tree[0].before.name", Text, 1, Some(255)),
        ("tree.resolve.ambiguous", Failure, "error.data.detail.name", Text, 1, Some(255)),
        ("anchor.list", Reply, "anchors[0].name", Text, 1, Some(255)),
        ("anchor.list", Reply, "anchors[0].message", Text, 0, Some(16_384)),
        ("identity.grants", Reply, "rows[0].payload.grant.label", Text, 0, Some(128)),
        ("identity.grants", Reply, "rows[0].payload.grant.authors[0].label", Text, 0, Some(128)),
        ("request.status.next-connection", Reply, "outcome.receipt.ops", Rows, 0, Some(1024)),
        ("request.detail", Reply, "content.ops", Rows, 1, Some(1024)),
        ("request.missing", Reply, "missing", Ids, 1, Some(1024)),
        ("anchor.list", Reply, "anchors", Rows, 0, Some(64)),
        ("frontier.heads", Reply, "heads", Ids, 1, Some(1024)),
        ("entry.submit", Send, "frames", Rows, 1, None),
        ("view.get.doc", Reply, "parts[0].doc.runs[0].len", Number, 1, Some(max)),
        ("request.detail", Send, "section", Number, 1, Some(2)),
        ("stream.open.doc", Send, "window_bytes", Number, min, Some(max)),
        ("stream.resume", Send, "window_bytes", Number, min, Some(max)),
        ("branch.alias.remove", Send, "method_version", Number, 1, Some(1)),
        ("hello", Reply, "version", Number, 1, Some(1)),
    ];
    for (id, side, field, kind, lo, hi) in cases {
        let e = &examples.examples.iter().find(|e| e.id == id).unwrap().data;
        let method = Method::from_name(e["send"]["method"].as_str().unwrap()).unwrap();
        let (template, root) = match side {
            Send => (&e["send"], "/params"),
            Reply => (&e["reply"], "/result"),
            Failure => (&e["reply"], ""),
            Push => (&e["pushes"][0], ""),
        };
        let path = format!("{root}/{}", field.replace(['.', '['], "/").replace(']', ""));
        let mut message = template.clone();
        let mut check = |n: u64, rule: Option<ParamRule>| {
            let len = n as usize;
            *message.pointer_mut(&path).unwrap() = match kind {
                Ids => (0..len)
                    .map(|i| Value::String(format!("{i:064x}")))
                    .collect(),
                Rows => Value::Array(vec![template.pointer(&path).unwrap()[0].clone(); len]),
                Text => Value::String("é".repeat(len / 2) + &"x".repeat(len % 2)),
                Number => Value::from(n),
            };
            let s = message.to_string();
            assert!(s.len() <= MESSAGE_BYTES);
            let expected = rule.map(|rule| {
                Error::InvalidParams(InvalidParamsDetail {
                    field: field.into(),
                    rule,
                })
            });
            assert_eq!(
                decode(&s, side, method).err(),
                expected,
                "{id} {field} at {n}"
            );
        };
        let rule = match kind {
            Number => ParamRule::Value,
            _ => ParamRule::Length,
        };
        check(lo, None);
        if lo > 0 {
            check(lo - 1, Some(rule));
        }
        if let Some(hi) = hi {
            if hi != lo {
                check(hi, None);
            }
            let above = if hi == max { ParamRule::Integer } else { rule };
            check(hi + 1, Some(above));
        } else {
            check(lo + 1, None);
        }
    }
}

#[test]
fn json_text_lists() {
    let items = ["", "é🙂", "\n", "", "\"\\", "é🙂", ""];
    let packed: TextList = items.into_iter().collect();
    assert!(!packed.is_empty());
    assert_eq!(packed.len(), items.len());
    assert!(packed.iter().eq(items));
    let compact = r#"["","é🙂","\n","","\"\\","é🙂",""]"#;
    assert_eq!(packed.to_json(), compact);
    assert_eq!(packed.encoded_len(), compact.len());

    let examples = deve_model::testkit::examples();
    let hello = examples.examples.iter().find(|e| e.id == "hello").unwrap();
    let result = hello.reply.as_ref().unwrap().replace(
        r#""capabilities":[]"#,
        r#""capabilities":["","\u00e9\ud83d\ude42","\u000a","","\"\\","é🙂",""]"#,
    );
    let Incoming::Result(r) = json::incoming(&result).unwrap() else {
        panic!()
    };
    let Reply::Hello(h) = r.decode(Method::Hello).unwrap() else {
        panic!()
    };
    assert_eq!(h.capabilities, packed);
    let bad = result.replace(r#"\u000a"#, r#"\udc00"#);
    let Incoming::Result(r) = json::incoming(&bad).unwrap() else {
        panic!()
    };
    assert_eq!(
        r.decode(Method::Hello).unwrap_err(),
        Error::InvalidParams(InvalidParamsDetail {
            field: "capabilities[2]".into(),
            rule: ParamRule::Surrogate,
        })
    );
}

#[test]
fn json_components_compact_limit() {
    let mut scratch = Scratch::default();
    let prefix = format!(
        r#"{{"jsonrpc":"2.0","id":"a","method":"tree.resolve","params":{{"branch":"{}","at":"tip","root":"root","components":[  ""#,
        "0".repeat(32)
    );
    // The pair becomes four UTF-8 bytes and the control becomes two.
    let fits = "a".repeat(MESSAGE_BYTES - 4096 - 4 - 6) + r#"\uD83D\uDE42\u000a"#;
    let s = format!(r#"{prefix}{fits}"  ]}}}}"#);
    assert!(call(&s, &mut scratch).is_ok());
    let s = format!(r#"{prefix}{fits}a"  ]}}}}"#);
    invalid(&s, "components", ParamRule::Length);
}

#[test]
fn part_chunks() {
    let full = "YWJj".repeat(1024);
    let mut decoded = Vec::new();
    PartData::new(&format!("{full}{full}Zg=="))
        .decode_chunks(|bytes| decoded.extend_from_slice(bytes))
        .unwrap();
    assert_eq!(decoded, format!("{}f", "abc".repeat(2048)).as_bytes());
    PartData::new("").decode_chunks(|_| panic!()).unwrap();
    for invalid in [
        "Zh==",
        "Zg==Zg==",
        "Zg=",
        " Zg==",
        "Zg-_",
        "YWL=",
        &format!("{full}Zh=="),
        &format!("{}Zg==YWJj", &full[..4092]),
    ] {
        assert_eq!(
            PartData::new(invalid).decode_chunks(|_| {}),
            Err(ParamRule::Base64)
        );
    }
}
