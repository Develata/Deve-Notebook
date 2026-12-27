//! JSON Lines. No font-dependent coordinates in a comparison.
use super::*;
use deve_shell::Answer;
#[cfg(feature = "trace")]
use deve_shell::TargetId;
use serde_json::{Value, json};

pub(super) const FIXTURE: &str = "中a😀be\u{301}文";

fn state(shell: &Shell) -> Value {
    json!([
        shell.source(),
        shell.probe_field().map(|(_, s)| s),
        shell.refused().collect::<Vec<_>>()
    ])
}
fn answer(a: &Answer) -> Value {
    match a {
        Answer::None => Value::Null,
        Answer::Done => json!("done"),
        Answer::Flag(b) => json!(b),
        Answer::Range(r) => json!([r.start, r.end]),
        Answer::Text(t, r) => json!([t, r.start, r.end]),
        Answer::Index(i) => json!(i),
        Answer::Rect(_, r) => json!({"rect":r}),
    }
}

fn valid_header(h: &Value) -> bool {
    h["version"] == 1
        && matches!(h["origin"].as_str(), Some("made" | "recorded"))
        && ["system", "source", "commit"].iter().all(|k| {
            h[k].as_str().is_some_and(|s| {
                !s.is_empty()
                    && s.len() <= 128
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            })
        })
        && h["field"].is_boolean()
        && h["selection"].is_boolean()
}

#[cfg(feature = "trace")]
mod writer {
    use super::*;
    use std::{env, fs::File, io::Write};

    #[derive(Default)]
    pub(in crate::macos) struct Recorder {
        started: bool,
        file: Option<File>,
        remaining: u32,
        act: String,
        pub(in crate::macos) pending: Option<String>,
    }

    fn header(
        actual: &str,
        system: &str,
        source: &str,
        commit: &str,
        field: bool,
        selection: bool,
    ) -> Option<Value> {
        if actual.as_bytes() != FIXTURE.as_bytes() {
            return None;
        }
        let h = json!({"version":1,"origin":"recorded","system":system,"source":source,"commit":commit,"field":field,"selection":selection});
        valid_header(&h).then_some(h)
    }
    fn line(out: &mut impl Write, v: Value) -> std::io::Result<()> {
        writeln!(out, "{v}")
    }

    impl Recorder {
        pub(in crate::macos) fn begin(&mut self, shell: &mut Shell) -> Option<TargetId> {
            if self.started {
                return None;
            }
            let actual = shell.source()?;
            self.started = true;
            let get = |k| env::var(k).unwrap_or_default();
            let field = get("PROBE_TARGET") == "field";
            let case = get("PROBE_CASE");
            let selection = matches!(case.as_str(), "selection" | "inside" | "before" | "after");
            let h = header(
                &actual,
                &get("PROBE_OS"),
                &get("PROBE_SOURCE"),
                &get("PROBE_COMMIT"),
                field,
                selection,
            );
            let Some(h) = h else {
                shell.wrong_fixture();
                return None;
            };
            let id = shell.prepare_probe(FIXTURE, field, selection)?;
            self.file = File::create_new("trace.jsonl").ok();
            if self.file.is_none() {
                shell.wrong_fixture();
                return None;
            }
            self.write(h);
            self.remaining = get("PROBE_N").parse().unwrap_or(3);
            self.act = case;
            Some(id)
        }
        fn write(&mut self, v: Value) {
            if let Some(f) = &mut self.file
                && line(f, v).is_err()
            {
                self.file = None;
                eprintln!("Recording failed.");
            }
        }
        pub(in crate::macos) fn call(
            &mut self,
            shell: &Shell,
            id: TargetId,
            c: &Call,
            key: Option<(u16, bool)>,
        ) {
            if self.file.is_none() {
                return;
            }
            let field = shell.probe_field().is_some_and(|(f, _)| f == id);
            let mut event = json!({"field":field,"call":c});
            if let Some((code, repeat)) = key {
                event["keyCode"] = json!(code);
                event["repeat"] = json!(repeat);
            }
            self.write(event);
            if matches!(c,Call::Mark(w,..) if !w.is_empty()) && self.remaining > 0 {
                self.remaining -= 1;
                if self.remaining == 0
                    && matches!(
                        self.act.as_str(),
                        "before" | "after" | "inside" | "click" | "switch" | "pause" | "quit"
                    )
                {
                    self.pending = Some(self.act.clone());
                }
            }
        }
        pub(in crate::macos) fn reply(&mut self, shell: &Shell, a: &Answer) {
            if self.file.is_some() {
                let mut event = json!({"answer":answer(a),"state":state(shell)});
                if let Answer::Rect(r, _) = a {
                    event["points"] = json!([r.x, r.y, r.width, r.height]);
                }
                self.write(event);
            }
        }
        pub(in crate::macos) fn action(&mut self, shell: &Shell, act: &str) {
            if self.file.is_some() {
                self.write(json!({"act":act,"state":state(shell)}));
            }
        }
    }
    #[test]
    fn only_exact_fixture_and_plain_header() {
        let h = |text: &str, source: &str| header(text, "27.3", source, "abcd", true, false);
        assert!(h("other", "ABC").is_none());
        assert!(h(&format!("{FIXTURE}\n"), "ABC").is_none());
        assert!(h(FIXTURE, "/private").is_none());
        let mut out = vec![];
        line(&mut out, h(FIXTURE, "ABC").unwrap()).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert_eq!(s.lines().count(), 1);
        assert!(valid_header(&serde_json::from_str(&s).unwrap()));
    }
}
#[cfg(feature = "trace")]
pub(super) use writer::Recorder;

#[cfg(feature = "testkit")]
impl Application {
    /// Replay a complete nonempty trace in a fresh hidden fixture window.
    pub fn replay(&self, lines: &str) -> Result<(), String> {
        let mut lines = lines.lines().enumerate();
        let parse = |(i, line): (usize, &str)| {
            serde_json::from_str::<Value>(line).map_err(|_| format!("bad JSON at {}", i + 1))
        };
        let h = parse(lines.next().ok_or("empty trace")?)?;
        if !valid_header(&h) {
            return Err("invalid header".into());
        }
        let field = {
            let mut b = self.view.ivars().borrow_mut();
            let s = b.as_mut().unwrap();
            if s.shown || s.shell.source().as_deref() != Some(FIXTURE) {
                return Err("fixture required".into());
            }
            s.shell
                .prepare_probe(FIXTURE, h["field"] == true, h["selection"] == true)
                .ok_or("cannot prepare")?
        };
        self.view.install(field, false);
        let mut calls = 0;
        for _ in 0..65536 {
            let Some((i, line)) = lines.next() else {
                return if calls == 0 {
                    Err("no calls".into())
                } else {
                    Ok(())
                };
            };
            let item = parse((i, line))?;
            let mismatch = || format!("mismatch at line {}", i + 1);
            if let Some(act) = item["act"].as_str() {
                let mut b = self.view.ivars().borrow_mut();
                let s = b.as_mut().unwrap();
                if !s.shell.probe_act(act) || item["state"] != state(&s.shell) {
                    return Err(mismatch());
                }
                drop(b);
                self.view.drive(None);
                continue;
            }
            let c: Call = serde_json::from_value(item["call"].clone()).map_err(|_| mismatch())?;
            let client = {
                let b = self.view.ivars().borrow();
                let s = b.as_ref().unwrap();
                let is_field = item["field"].as_bool().ok_or_else(mismatch)?;
                s.bindings
                    .iter()
                    .find(|c| (c.id() == field) == is_field)
                    .ok_or_else(mismatch)?
                    .client
                    .clone()
            };
            let result = client.call(c);
            let mut expected = parse(lines.next().ok_or("missing answer")?)?;
            if matches!(&result, Answer::Rect(..))
                && let Some(obj) = expected.as_object_mut()
            {
                obj.remove("points");
            }
            let b = self.view.ivars().borrow();
            if expected
                != json!({"answer":answer(&result),"state":state(&b.as_ref().unwrap().shell)})
            {
                return Err(mismatch());
            }
            calls += 1;
        }
        Err("trace too long".into())
    }
}
