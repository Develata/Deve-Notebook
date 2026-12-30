//! One test so the allocator measures only one decode at a time.
#![allow(unsafe_code)] // GlobalAlloc requires unsafe delegation to the system allocator.

use deve_model::{
    json::{self, Options, Refusal, Scratch},
    request::{Command, EditInput},
    wire::*,
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    fmt::Write,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

struct Counting;
#[global_allocator]
static ALLOCATOR: Counting = Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// Model large blocks in whole 16 KiB pages and smaller blocks in 16-byte units.
fn block(n: usize) -> usize {
    if n >= 128 * 1024 {
        (n + 16 + 16383) & !16383
    } else {
        32.max((n + 8 + 15) & !15)
    }
}

// SAFETY: Forward pointers and layouts unchanged. The default realloc
// allocates before freeing, so the peak includes both allocations.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let bytes = block(layout.size());
            let live = LIVE.fetch_add(bytes, Relaxed) + bytes;
            PEAK.fetch_max(live, Relaxed);
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(block(layout.size()), Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

const SMALL: usize = 64 * 1024 - 1;
// Mirrors deve_protocol::limits::DECODE_PEAK_BYTES (checked by decode_charge).
const LIMIT: usize = 9 << 20;

fn measure<'a>(
    case: &str,
    message: &'a str,
    scratch: &'a mut Scratch,
    bound: usize,
) -> Result<(Call<'a>, usize), Error<'static>> {
    assert_eq!(message.len(), MESSAGE_BYTES);
    let hello_done = !message.contains(r#""method":"hello""#);
    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    let result = match json::parse_call(message) {
        Ok(Some(env)) => env
            .method(hello_done)
            .and_then(|p| p.decode(Options::default(), scratch)),
        Err(Refusal::Answer(e)) => Err(e),
        _ => panic!("{case} dropped or closed"),
    };
    let peak = PEAK.load(Relaxed) - before;
    let retained = LIVE.load(Relaxed) - before;
    eprintln!("{case}: peak {peak} bytes");
    let bound = bound.min(LIMIT - 64 * 1024);
    assert!(peak <= bound, "{case}: {peak} > {bound}");
    result.map(|call| (call, retained))
}

fn refused(case: &str, message: &str, bound: usize, field: &str, rule: ParamRule) {
    assert_eq!(
        measure(case, message, &mut Scratch::default(), bound).unwrap_err(),
        Error::InvalidParams(InvalidParamsDetail {
            field: field.to_owned().into(),
            rule
        })
    );
}

fn pad(mut s: String) -> String {
    s.extend(std::iter::repeat_n(' ', MESSAGE_BYTES - s.len()));
    s
}

// Return the full message and the index of the final element.
fn array(template: &str, item: &str, last: &str, width: usize) -> (String, usize) {
    let (head, tail) = template.split_once('@').unwrap();
    let space = width.min(MESSAGE_BYTES - head.len() - tail.len());
    let count = (space - 2 - last.len()) / (item.len() + 1);
    let mut s = String::with_capacity(MESSAGE_BYTES);
    s.push_str(head);
    s.push('[');
    for _ in 0..count {
        s.push_str(item);
        s.push(',');
    }
    s.push_str(last);
    s.push(']');
    s.push_str(tail);
    (pad(s), count)
}

#[test]
fn json_memory_bounds() {
    use ParamRule::*;
    // The 3..=40 sweep peaked at 5..=14 with a middle or trailing escape.
    // Keep the leading escape for comparison and exercise the heap index too.
    for members in (5..=14).chain([17, 33, 40]) {
        let tail = r#","":0"#.repeat(members - 1);
        let name = "a".repeat(MESSAGE_BYTES - tail.len() - r#"{"\n":0}"#.len());
        for (position, at) in [
            ("start", 0),
            ("middle", name.len() / 2),
            ("end", name.len()),
        ] {
            let (left, right) = name.split_at(at);
            let s = format!(r#"{{"{left}\n{right}":0{tail}}}"#);
            assert_eq!(
                measure(
                    &format!("envelope {members} names {position}"),
                    &s,
                    &mut Scratch::default(),
                    LIMIT
                )
                .unwrap_err(),
                Error::InvalidRequest(InvalidRequestDetail {
                    reason: InvalidRequestReason::Duplicate
                })
            );
        }
    }
    let k = "0".repeat(64);
    let r = "0".repeat(32);
    let msg = |method: &str, fields: &str| {
        format!(r#"{{"jsonrpc":"2.0","id":"a","method":"{method}","params":{{{fields}}}}}"#)
    };
    let view = msg(
        "view.get",
        &format!(r#""branch":"{r}","at":"tip","scope":{{"docs":@}}"#),
    );
    refused(
        "docs over count",
        &array(&view, "0", "0", MESSAGE_BYTES).0,
        SMALL,
        "scope.docs",
        Length,
    );

    let resolve = msg(
        "tree.resolve",
        &format!(r#""branch":"{r}","at":"tip","root":"root","components":@"#),
    );
    let empty = r#""""#;
    let escaped = r#""\n""#;
    for (case, last, rule) in [
        ("components over width", escaped, Length),
        ("components late type", "0", Type),
        ("components late surrogate", r#""\ud800""#, Surrogate),
    ] {
        let (s, index) = array(&resolve, escaped, last, MESSAGE_BYTES);
        let field = if rule == Length {
            "components".into()
        } else {
            format!("components[{index}]")
        };
        refused(case, &s, SMALL, &field, rule);
    }
    let long = format!(r#""\n{}""#, "a".repeat(MESSAGE_BYTES - 4096));
    refused(
        "one wide escaped component",
        &array(&resolve, empty, &long, long.len() + 2).0,
        SMALL,
        "components",
        Length,
    );
    let (s, index) = array(&resolve, escaped, escaped, MESSAGE_BYTES - 4096);
    let mut scratch = Scratch::default();
    let (Call::TreeResolve(c), retained) =
        measure("escaped components", &s, &mut scratch, LIMIT).unwrap()
    else {
        panic!()
    };
    assert_eq!(c.components.len(), index + 1);
    assert!(c.components.iter().all(|s| s == "\n"));
    assert_eq!(retained, block(4 * (index + 1)) + block(index + 1));

    let (s, index) = array(&resolve, empty, empty, MESSAGE_BYTES - 4096 - 1);
    let mut scratch = Scratch::default();
    let (Call::TreeResolve(c), retained) =
        measure("components fit", &s, &mut scratch, LIMIT).unwrap()
    else {
        panic!()
    };
    assert_eq!(c.components.len(), index + 1);
    assert_eq!(retained, block(4 * (index + 1)));

    let hello = msg(
        "hello",
        r#""version":1,"client":{"name":"","version":""},"required_capabilities":@,"repo":"0909090909090909090909090909090909090909090909090909090909090909","instance":"""#,
    );
    let plain = hello.replace('@', "[]");
    let name = "a".repeat(MESSAGE_BYTES - plain.len() - 2);
    let s = plain.replace(r#""name":"""#, &format!(r#""name":"{name}\n""#));
    let mut scratch = Scratch::default();
    let (Call::Hello(h), _) = measure("escaped client name", &s, &mut scratch, LIMIT).unwrap()
    else {
        panic!()
    };
    assert_eq!(h.client.name.len(), name.len() + 1);
    assert!(h.client.name.ends_with('\n'));
    assert!(h.required_capabilities.is_empty());

    let (s, index) = array(&hello, escaped, escaped, MESSAGE_BYTES);
    let mut scratch = Scratch::default();
    let (Call::Hello(h), retained) = measure("escaped hello", &s, &mut scratch, LIMIT).unwrap()
    else {
        panic!()
    };
    assert_eq!(h.required_capabilities.len(), index + 1);
    assert!(h.required_capabilities.iter().all(|s| s == "\n"));
    assert_eq!(retained, block(4 * (index + 1)) + block(index + 1));

    let (s, index) = array(&hello, empty, empty, MESSAGE_BYTES);
    let mut scratch = Scratch::default();
    let (Call::Hello(h), retained) = measure("hello", &s, &mut scratch, LIMIT).unwrap() else {
        panic!()
    };
    assert_eq!(h.required_capabilities.len(), index + 1);
    assert_eq!(retained, block(4 * (index + 1)));
    let (s, index) = array(&hello, empty, "0", MESSAGE_BYTES);
    refused(
        "hello late type",
        &s,
        SMALL,
        &format!("required_capabilities[{index}]"),
        Type,
    );
    refused(
        "hello numbers",
        &array(&hello, "0", "0", MESSAGE_BYTES).0,
        SMALL,
        "required_capabilities[0]",
        Type,
    );

    let extra = hello.replace('@', r#"@,"x":0"#);
    refused(
        "hello unknown after list",
        &array(&extra, empty, empty, MESSAGE_BYTES).0,
        LIMIT,
        "params",
        Unknown,
    );

    let common = format!(r#""creating_key":"{k}","request_id":"{r}","digest":"{k}","repo":"{k}""#);
    let redo = msg(
        "redo.ops",
        &format!(
            r#"{common},"method_version":1,"author":"{k}","branch":"{r}","base":[],"intent":"{r}","targets":@"#
        ),
    );
    let count = (MESSAGE_BYTES - redo.len()) / (k.len() + 3);
    let mut ids = String::from("[");
    for i in 0..count {
        write!(ids, r#""{i:064x}","#).unwrap();
    }
    ids.pop();
    ids.push(']');
    let s = pad(redo.replace('@', &ids));
    let mut scratch = Scratch::default();
    let (Call::Command(c), retained) = measure("redo targets", &s, &mut scratch, LIMIT).unwrap()
    else {
        panic!()
    };
    let Command::RedoOps { targets, .. } = c.command.command() else {
        panic!()
    };
    assert_eq!(targets.len(), count);
    eprintln!("redo targets: {count} ids, {retained} bytes retained");
    assert!(retained <= 40 * count);

    let submit = msg("entry.submit", &format!(r#"{common},"frames":@"#));
    let (s, index) = array(&submit, empty, empty, MESSAGE_BYTES);
    let mut scratch = Scratch::default();
    let (Call::EntrySubmit(e), retained) =
        measure("empty frames", &s, &mut scratch, LIMIT).unwrap()
    else {
        panic!()
    };
    assert_eq!(retained, block((index + 1) * size_of::<u32>()));
    assert_eq!(e.frames.iter().len(), index + 1);

    let padded = r#""Zg==""#;
    let (s, index) = array(&submit, padded, padded, MESSAGE_BYTES);
    let mut scratch = Scratch::default();
    let (Call::EntrySubmit(e), retained) =
        measure("padded frames", &s, &mut scratch, LIMIT).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        retained,
        block((index + 1) * size_of::<u32>()) + block(index + 1)
    );
    assert!(e.frames.iter().all(|f| f == b"f"));

    let edit = msg(
        "doc.edit",
        &format!(
            r#"{common},"method_version":1,"author":"{k}","doc":"{k}","branch":"{r}","base":[],"intent":"{r}","merge":false,"input":{{"splices":@}}"#
        ),
    );
    refused(
        "splices numbers",
        &array(&edit, "0", "0", MESSAGE_BYTES).0,
        SMALL,
        "input.splices[0]",
        Type,
    );
    let splice = r#"{"pos":0,"len":0,"text":"\n"}"#;
    let (s, index) = array(&edit, splice, splice, MESSAGE_BYTES);
    let mut scratch = Scratch::default();
    let (Call::Command(c), retained) = measure("escaped splices", &s, &mut scratch, LIMIT).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        retained,
        block((index + 1) * size_of::<deve_model::request::Splice>()) + block(index + 1)
    );
    let Command::DocEdit {
        input: EditInput::Splices(v),
        ..
    } = c.command.command()
    else {
        panic!()
    };
    assert_eq!((v.len(), v.capacity()), (index + 1, index + 1));
    assert!(v.iter().all(|s| s.text == "\n"));

    let inclusion = msg(
        "view.inclusion",
        &format!(r#""branch":"{r}","at":"tip","ops":@"#),
    );
    let (s, _) = array(&inclusion, "0", "0", MESSAGE_BYTES);
    refused("inclusion numbers", &s, LIMIT, "ops[0]", Type);

    let mut extra = String::new();
    for i in 0.. {
        if extra.len() + 128 > MESSAGE_BYTES {
            break;
        }
        write!(extra, r#""{i}":0,"#).unwrap();
    }
    assert!(extra.matches(',').count() >= 200_000);
    let s = pad(msg("stream.close", &format!(r#"{extra}"subscription":1"#)));
    refused("unknown params", &s, SMALL, "params", Unknown);
    for (tail, reason) in [
        (r#""id":"a""#, InvalidRequestReason::Unknown),
        (r#""\u0030":1"#, InvalidRequestReason::Duplicate),
    ] {
        let s = pad(format!("{{{extra}{tail}}}"));
        assert_eq!(
            measure(
                &format!("envelope {reason:?}"),
                &s,
                &mut Scratch::default(),
                LIMIT
            )
            .unwrap_err(),
            Error::InvalidRequest(InvalidRequestDetail { reason })
        );
    }
}
