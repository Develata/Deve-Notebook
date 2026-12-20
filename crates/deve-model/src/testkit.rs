//! Shared, expanded P6 test vectors. Never enabled by a product build.

use data_encoding::{BASE64, HEXLOWER};
use serde_json::{Value, value::RawValue};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const SOURCE: &str =
    include_str!("../../../docs/research/2026-12-19-p6-host-ipc/wire/examples.json");
const B5: &str = include_str!("../../../docs/research/2026-11-24-b5-vectors/vectors.json");
type Fields<'a> = BTreeMap<&'a str, &'a RawValue>;

/// Fixtures and exchanges for a host, client or codec replay.
pub struct Examples {
    /// Shared challenge, instance and limits.
    pub fixture: Value,
    /// Initial store definitions.
    pub stores: Value,
    /// All exchanges in source order.
    pub examples: Vec<Example>,
}

/// An expanded example retaining the document's object order.
pub struct Example {
    /// Stable name.
    pub id: String,
    /// Full exchange including replay metadata and expanded values.
    pub data: Value,
    /// Compact send, or the exact raw text if specified.
    pub send: Option<String>,
    /// Compact expected reply.
    pub reply: Option<String>,
    /// Ordered compact pushes.
    pub pushes: Vec<String>,
    /// Spawned host event.
    pub pipe: Option<String>,
}

/// Load and expand every example. Invalid fixture data fails the test.
pub fn examples() -> Examples {
    let root: Fields = serde_json::from_str(SOURCE).unwrap();
    let records: Vec<&RawValue> = serde_json::from_str(root["examples"].get()).unwrap();
    Examples {
        fixture: serde_json::from_str(root["fixture"].get()).unwrap(),
        stores: serde_json::from_str(root["stores"].get()).unwrap(),
        examples: records.iter().map(|r| expand(r.get())).collect(),
    }
}

// Remove insignificant spaces without passing ordered objects through Value.
fn compact(raw: &RawValue) -> String {
    let mut inside = false;
    let mut escaped = false;
    raw.get()
        .chars()
        .filter(|&c| {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                inside = !inside;
            }
            inside || !c.is_ascii_whitespace()
        })
        .collect()
}

fn expand(source: &str) -> Example {
    let mut expanded = source.to_owned();
    let metadata: Value = serde_json::from_str(source).unwrap();
    for op in ["fill", "repeat"] {
        let Some(paths) = metadata[op].as_object() else {
            continue;
        };
        for (path, spec) in paths {
            let mut target = expanded.as_str();
            for key in path.split('.') {
                target = serde_json::from_str::<Fields>(target).unwrap()[key].get();
            }
            let value = if op == "fill" {
                assert_eq!(target, "\"\"");
                format!("\"{}\"", fill(spec))
            } else {
                let one: Vec<&RawValue> = serde_json::from_str(target).unwrap();
                assert_eq!(one.len(), 1);
                format!(
                    "[{}]",
                    vec![one[0].get(); spec.as_u64().unwrap() as usize].join(",")
                )
            };
            let at = target.as_ptr() as usize - expanded.as_ptr() as usize;
            expanded.replace_range(at..at + target.len(), &value);
        }
    }
    let fields: Fields = serde_json::from_str(&expanded).unwrap();
    let mut data: Value = serde_json::from_str(&expanded).unwrap();
    let object = data.as_object_mut().unwrap();
    object.remove("fill");
    object.remove("repeat");
    Example {
        id: data["id"].as_str().unwrap().to_owned(),
        send: fields
            .get("send")
            .map(|v| compact(v))
            .or_else(|| data["raw"].as_str().map(str::to_owned)),
        reply: fields.get("reply").map(|v| compact(v)),
        pushes: fields
            .get("pushes")
            .map(|v| {
                serde_json::from_str::<Vec<&RawValue>>(v.get())
                    .unwrap()
                    .into_iter()
                    .map(compact)
                    .collect()
            })
            .unwrap_or_default(),
        pipe: fields.get("pipe").map(|v| compact(v)),
        data,
    }
}

fn fill(f: &Value) -> String {
    let n = |k: &str, default: usize| f[k].as_u64().map_or(default, |n| n as usize);
    let blob = |k: &str| {
        BASE64
            .decode(f[k].as_str().unwrap_or("").as_bytes())
            .unwrap()
    };
    let mut raw = blob("head");
    raw.resize(raw.len() + n("zeros", 0), 0);
    raw.extend(blob("unit").repeat(n("times", 1)));
    if let Some(count) = f["revocations"].as_u64() {
        for id in revocations(count) {
            raw.extend(id);
        }
    }
    for i in 1..=n("ids", 0) {
        raw.extend(crate::OpId::from_u64(i as u64).0);
    }
    BASE64.encode(&raw[n("from", 0)..n("to", raw.len())])
}

// g4 is itself root-signed. Reuse its header up to (but not including)
// intent, then encode one parent, no auth deps, and a revoked grant.
fn revocations(n: u64) -> Vec<[u8; 32]> {
    let vectors: Value = serde_json::from_str(B5).unwrap();
    let g4 = &vectors["ops"]["g4"];
    let hex = |k: &str| HEXLOWER.decode(g4[k].as_str().unwrap().as_bytes()).unwrap();
    let header = Sha256::new()
        .chain_update(b"deve-notebook.op-id\0")
        .chain_update(&hex("body")[..116]);
    let grant = hex("op_id");
    let mut ids: Vec<_> = (1..=n)
        .map(|intent| {
            header
                .clone()
                .chain_update(u128::from(intent).to_be_bytes())
                .chain_update(1u32.to_be_bytes())
                .chain_update(&grant)
                .chain_update(0u32.to_be_bytes())
                .chain_update([0x12])
                .chain_update(&grant)
                .chain_update([1])
                .finalize()
                .into()
        })
        .collect();
    ids.sort_unstable();
    ids
}
