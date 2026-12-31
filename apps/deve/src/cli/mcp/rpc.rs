//! The stdio boundary. Keep queued arguments in their original JSON, not an
//! expanded tree. Only the reader admits calls. Cancellation never queues.
use super::{Server, tools};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use std::{
    io::{self, BufRead, Write},
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc;

const BYTES: usize = 20 << 20;
const WAITING: usize = 8;
const MODERN: &str = "2026-07-28";
const LEGACY: &str = "2025-11-25";

fn send(message: Value) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{message}")?;
    out.flush()
}

fn error(id: &Value, code: i32, message: &str) -> io::Result<()> {
    send(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}))
}

// Move the two representations into the reply. Interpolating a Value
// into json! would build another copy of its entire tree.
fn tool_result(value: Value, failed: bool) -> Value {
    let mut text = json!({"type":"text"});
    text["text"] = Value::String(value.to_string());
    let mut result = json!({});
    result["structuredContent"] = value;
    result["content"] = Value::Array(vec![text]);
    result["isError"] = Value::Bool(failed);
    result
}

fn response(id: &Value, mut result: Value, modern: bool) -> Value {
    if modern {
        result["resultType"] = json!("complete");
    }
    let mut message = json!({"jsonrpc":"2.0","id":id});
    message["result"] = result;
    message
}

fn reply(id: &Value, result: Value, modern: bool) -> io::Result<()> {
    send(response(id, result, modern))
}

#[derive(Deserialize)]
struct Message<'a> {
    jsonrpc: String,
    method: String,
    #[serde(borrow)]
    id: Option<&'a RawValue>,
    #[serde(borrow)]
    params: Option<&'a RawValue>,
}

#[derive(Default, Deserialize)]
struct Params<'a> {
    #[serde(default, rename = "_meta")]
    meta: Meta,
    #[serde(rename = "requestId")]
    cancel: Option<Value>,
    name: Option<String>,
    #[serde(borrow)]
    arguments: Option<&'a RawValue>,
}

#[derive(Default, Deserialize)]
struct Meta {
    #[serde(rename = "io.modelcontextprotocol/protocolVersion")]
    version: Option<String>,
}

#[derive(Default)]
struct Pending {
    bytes: usize,
    ids: Vec<Arc<Value>>,
}

pub(super) struct Input {
    pending: Arc<Mutex<Pending>>,
    tx: mpsc::Sender<Job>,
    initialized: bool,
}

pub(super) struct Job {
    pending: Arc<Mutex<Pending>>,
    id: Arc<Value>,
    modern: bool,
    tool: Option<tools::Queued>,
    bytes: usize,
}

pub(super) fn channel() -> (Input, mpsc::Receiver<Job>) {
    let (tx, rx) = mpsc::channel(WAITING);
    (
        Input {
            tx,
            pending: Default::default(),
            initialized: false,
        },
        rx,
    )
}

impl Job {
    pub(super) async fn run(self, server: &mut Server) -> io::Result<()> {
        {
            let mut pending = self.pending.lock().unwrap();
            pending.bytes -= self.bytes;
            if !pending.ids.iter().any(|i| Arc::ptr_eq(i, &self.id)) {
                return Ok(());
            }
        }
        let result = match self.tool.map(tools::Queued::parse) {
            Some(Ok(tool)) => {
                let answer = server.call(tool).await;
                let failed = answer.is_err();
                let value = answer.unwrap_or_else(|error| error.0);
                Ok(tool_result(value, failed))
            }
            Some(Err(e)) => Err(e.to_string()),
            None => Err("Unknown tool or invalid arguments".to_owned()),
        };
        let mut pending = self.pending.lock().unwrap();
        if let Some(i) = pending.ids.iter().position(|id| Arc::ptr_eq(id, &self.id)) {
            pending.ids.swap_remove(i);
            drop(pending);
            match result {
                Ok(value) => reply(&self.id, value, self.modern)?,
                Err(message) => error(&self.id, -32602, &message)?,
            }
        }
        Ok(())
    }
}

impl Input {
    pub(super) fn read(mut self, mut input: impl BufRead) -> io::Result<()> {
        loop {
            let mut line = Vec::new();
            let n =
                std::io::Read::take(&mut input, (BYTES + 1) as u64).read_until(b'\n', &mut line)?;
            if n == 0 {
                return Ok(());
            }
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            if line.len() > BYTES {
                error(&Value::Null, -32600, "Message over 20 MiB")?;
                input.skip_until(b'\n')?;
            } else {
                self.accept(&line)?;
            }
        }
    }

    fn accept(&mut self, line: &[u8]) -> io::Result<()> {
        let message = match serde_json::from_slice::<Message>(line) {
            Ok(m) if m.jsonrpc == "2.0" => m,
            Err(e) if !e.is_data() => return error(&Value::Null, -32700, "Parse error"),
            _ => return error(&Value::Null, -32600, "Invalid request"),
        };
        let id: Value = match message.id {
            Some(raw) => serde_json::from_str(raw.get()).unwrap_or_default(),
            None => Value::Null,
        };
        if message
            .params
            .is_some_and(|raw| !raw.get().starts_with('{'))
        {
            return if message.id.is_some() {
                error(&id, -32602, "Invalid params")
            } else {
                Ok(())
            };
        }
        let params = message
            .params
            .map(|p| serde_json::from_str::<Params>(p.get()))
            .transpose();
        if message.id.is_none() {
            if message.method == "notifications/cancelled"
                && let Ok(Some(Params {
                    cancel: Some(id), ..
                })) = params
            {
                self.pending.lock().unwrap().ids.retain(|i| **i != id);
            }
            return Ok(());
        }
        if !(id.is_string() || id.is_i64() || id.is_u64()) {
            return error(&Value::Null, -32600, "Invalid id");
        }
        let Ok(params) = params else {
            return error(&id, -32602, "Invalid params");
        };
        let params = params.unwrap_or_default();
        let modern = match params.meta.version.as_deref() {
            Some(MODERN) => true,
            Some(version) => {
                return send(json!({"jsonrpc":"2.0","id":id,"error":{
                "code":-32022,"message":"Unsupported protocol version","data":{"requested":version,"supported":[MODERN,LEGACY]}}}));
            }
            None => false,
        };
        let info = json!({"name":"deve","version":env!("CARGO_PKG_VERSION")});
        let caps = json!({"tools":{}});
        match message.method.as_str() {
            "initialize" if !modern => {
                self.initialized = true;
                reply(
                    &id,
                    json!({"protocolVersion":LEGACY,"serverInfo":info,"capabilities":caps}),
                    false,
                )
            }
            "server/discover" => reply(
                &id,
                json!({"supportedVersions":[MODERN,LEGACY],"capabilities":caps,
                "ttlMs":0,"cacheScope":"private","_meta":{"io.modelcontextprotocol/serverInfo":info}}),
                true,
            ),
            "ping" => reply(&id, json!({}), modern),
            _ if !modern && !self.initialized => {
                error(&id, -32600, "Missing protocol version or initialize")
            }
            "tools/list" => reply(&id, tools::list(), modern),
            "tools/call" => {
                let Some(name) = params.name else {
                    return error(&id, -32602, "Missing tool name");
                };
                let bytes = line.len();
                let mut pending = self.pending.lock().unwrap();
                if pending.ids.iter().any(|i| **i == id) {
                    drop(pending);
                    return error(&id, -32600, "Duplicate request id");
                }
                if pending.bytes + bytes > BYTES || self.tx.capacity() == 0 {
                    drop(pending);
                    return error(&id, -32000, "Call queue full");
                }
                pending.bytes += bytes;
                let id = Arc::new(id);
                pending.ids.push(id.clone());
                let args = params.arguments.map_or("{}", RawValue::get);
                self.tx
                    .try_send(Job {
                        pending: self.pending.clone(),
                        id,
                        modern,
                        tool: tools::Queued::new(&name, args),
                        bytes,
                    })
                    .map_err(|_| io::Error::other("MCP worker stopped"))
            }
            _ => error(&id, -32601, "Method not found"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(id: u32) -> Vec<u8> {
        serde_json::to_vec(
            &json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"list"}}),
        )
        .unwrap()
    }

    #[test]
    fn tool_replies_move_the_original_tree_and_include_its_text() {
        for modern in [false, true] {
            for failed in [false, true] {
                let value = json!({"items":[{"name":"甲\r\n\"\\🙂"}],"ok":!failed});
                let original = value["items"][0]["name"].as_str().unwrap().as_ptr();
                let text = value.to_string();
                let message = response(&json!("call"), tool_result(value, failed), modern);
                let result = &message["result"];
                assert_eq!(message["id"], "call");
                assert_eq!(message["jsonrpc"], "2.0");
                assert_eq!(result["isError"], failed);
                assert_eq!(
                    result.get("resultType"),
                    modern.then(|| json!("complete")).as_ref()
                );
                assert_eq!(result["content"], json!([{"type":"text","text":text}]));
                let tree = &result["structuredContent"];
                assert_eq!(tree.to_string(), text);
                assert_eq!(
                    tree["items"][0]["name"].as_str().unwrap().as_ptr(),
                    original
                );
            }
        }
    }

    #[test]
    fn bounded_admission_and_cancellation() {
        let (mut input, mut queue) = channel();
        input.initialized = true;
        for id in 1..=9 {
            input.accept(&request(id)).unwrap();
        }
        assert_eq!(queue.len(), 8);
        input
            .accept(
                br#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}"#,
            )
            .unwrap();
        let first = queue.try_recv().unwrap();
        input.accept(&request(1)).unwrap();
        let pending = input.pending.lock().unwrap();
        assert_eq!(pending.ids.len(), 8);
        assert!(pending.ids.iter().all(|i| !Arc::ptr_eq(i, &first.id)));
    }

    #[test]
    fn a_queued_change_keeps_the_wire_charge_and_duplicate_fields() {
        let (mut input, mut queue) = channel();
        input.initialized = true;
        let call = br#"{"jsonrpc":"2.0","id":42,"method":"tools/call","params":{"name":"write","arguments":{"version":"heads:", "text":"\u0061", "text":"b"}}}"#;
        input.accept(call).unwrap();
        let job = queue.try_recv().unwrap();
        assert_eq!(job.bytes, call.len());
        assert_eq!(input.pending.lock().unwrap().bytes, call.len());
        let expected = serde_json::from_str::<tools::Change>(
            r#"{"write":{"version":"heads:", "text":"\u0061", "text":"b"}}"#,
        )
        .err()
        .unwrap();
        let got = job.tool.unwrap().parse().err().unwrap();
        assert!(got.to_string().contains("duplicate field"));
        assert_eq!(got.to_string(), expected.to_string());
    }

    #[test]
    fn invalid_calls_still_wait_in_the_same_queue() {
        let (mut input, mut queue) = channel();
        input.initialized = true;
        for (id, name, args) in [(1, "unknown", json!({})), (2, "edit", json!([]))] {
            let line = json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
                "params":{"name":name,"arguments":args}});
            input.accept(line.to_string().as_bytes()).unwrap();
        }
        assert_eq!(input.pending.lock().unwrap().ids.len(), 2);
        for id in [1, 2] {
            let job = queue.try_recv().unwrap();
            assert_eq!(*job.id, id);
            assert!(job.tool.is_none());
        }
    }

    #[test]
    fn one_frame_and_the_entire_waiting_budget() {
        let (mut input, queue) = channel();
        input.initialized = true;
        let mut big = request(1);
        big.resize(20 << 20, b' ');
        input.accept(&big).unwrap();
        input.accept(&request(2)).unwrap();
        assert_eq!(queue.len(), 1);
        let (mut input, mut queue) = channel();
        input.initialized = true;
        big.extend_from_slice(b" \n");
        big.extend(request(2));
        input.read(big.as_slice()).unwrap();
        assert_eq!(*queue.try_recv().unwrap().id, 2);
    }
}
