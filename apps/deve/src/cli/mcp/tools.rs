use super::*;
use serde::{Deserialize, Deserializer};

// Omission is allowed. An explicit null must never turn an ID into a path
// lookup or a pinned read into a read at tip.
pub(super) fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Query {
    #[serde(default, deserialize_with = "present")]
    pub path: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub id: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub cursor: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub limit: Option<usize>,
    #[serde(default, deserialize_with = "present")]
    pub line: Option<usize>,
    #[serde(default, deserialize_with = "present")]
    pub version: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Find {
    #[serde(default, deserialize_with = "present")]
    pub path: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub id: Option<String>,
    pub text: String,
    #[serde(default, deserialize_with = "present")]
    pub line: Option<usize>,
    #[serde(default, deserialize_with = "present")]
    pub limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Edit {
    pub old: String,
    pub new: String,
    #[serde(default, deserialize_with = "present")]
    pub line: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Change {
    Create {
        version: String,
        #[serde(default, deserialize_with = "present")]
        path: Option<String>,
        #[serde(default, deserialize_with = "present")]
        parent: Option<String>,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
        kind: String,
    },
    Edit {
        version: String,
        #[serde(default, deserialize_with = "present")]
        path: Option<String>,
        #[serde(default, deserialize_with = "present")]
        id: Option<String>,
        edits: Vec<Edit>,
    },
    Write {
        version: String,
        #[serde(default, deserialize_with = "present")]
        path: Option<String>,
        #[serde(default, deserialize_with = "present")]
        id: Option<String>,
        text: String,
    },
    Move {
        version: String,
        #[serde(default, deserialize_with = "present")]
        path: Option<String>,
        #[serde(default, deserialize_with = "present")]
        id: Option<String>,
        #[serde(default, deserialize_with = "present")]
        to_path: Option<String>,
        #[serde(default, deserialize_with = "present")]
        to_id: Option<String>,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
    },
    Delete {
        version: String,
        #[serde(default, deserialize_with = "present")]
        path: Option<String>,
        #[serde(default, deserialize_with = "present")]
        id: Option<String>,
    },
    Undo {
        version: String,
        intent: String,
    },
}

impl Change {
    pub(super) fn version(&self) -> &str {
        match self {
            Self::Create { version, .. }
            | Self::Edit { version, .. }
            | Self::Write { version, .. }
            | Self::Move { version, .. }
            | Self::Delete { version, .. }
            | Self::Undo { version, .. } => version,
        }
    }
}

pub(super) enum Tool {
    Change(Change),
    List(Query),
    Read(Query),
    Find(Find),
}

/// One copy of the arguments per waiting call. The worker parses it
/// only after checking cancellation and drops it before calling the host.
pub(super) enum Queued {
    Change(String),
    List(String),
    Read(String),
    Find(String),
}

impl Queued {
    pub(super) fn new(name: &str, args: &str) -> Option<Self> {
        if !args.starts_with('{') {
            return None;
        }
        Some(match name {
            "list" => Self::List(args.to_owned()),
            "read" => Self::Read(args.to_owned()),
            "find" => Self::Find(args.to_owned()),
            "edit" | "write" | "create" | "move" | "delete" | "undo" => {
                // Preserve the JSON verbatim inside Change's external tag.
                // In particular, duplicate fields must reach the decoder.
                Self::Change(["{\"", name, "\":", args, "}"].concat())
            }
            _ => return None,
        })
    }

    pub(super) fn parse(self) -> serde_json::Result<Tool> {
        match self {
            Self::List(raw) => serde_json::from_str(&raw).map(Tool::List),
            Self::Read(raw) => serde_json::from_str(&raw).map(Tool::Read),
            Self::Find(raw) => serde_json::from_str(&raw).map(Tool::Find),
            Self::Change(raw) => serde_json::from_str(&raw).map(Tool::Change),
        }
    }
}

pub(super) fn list() -> Value {
    let string = json!({"type":"string"});
    let target = json!({"path":string,"id":string,"cursor":string});
    let mut read = target.clone();
    read["version"] = string.clone();
    read["limit"] =
        json!({"type":"integer","minimum":1,"maximum":64,"default":16,"description":"KiB"});
    read["line"] = json!({"type":"integer","minimum":1});
    let find = json!({
        "path":string, "id":string, "line":read["line"],
        "text":{"type":"string","minLength":1,"maxLength":deve_model::places::MAX_QUERY},
        "limit":{"type":"integer","minimum":1,"maximum":deve_model::places::MAX_RESULTS,"default":16}
    });
    let base = json!({"path":string,"id":string,"version":string});
    let mut edit = base.clone();
    edit["edits"] = json!({"type":"array","minItems":1,"items":{
        "type":"object","properties":{"old":{"type":"string","minLength":1},"new":string,"line":read["line"]},
        "required":["old","new"],"additionalProperties":false
    }});
    let mut write = base.clone();
    write["text"] = string.clone();
    let mut moving = base.clone();
    for field in ["to_path", "to_id", "name"] {
        moving[field] = string.clone();
    }
    let create = json!({"path":string,"parent":string,"name":string,"kind":{"type":"string","enum":["document","directory"]},"version":string});
    json!({"tools":[
        schema("list","List children by path or id (default /). Repeat the query with cursor for more.",target,&[]),
        schema("read","Read by path or id at version or latest. Repeat with cursor for more.",read,&[]),
        schema("find","Find text by path or id, preferring starts near line. Returns one-based scalar positions at the current version. Read exact text before editing.",find,&["text"]),
        schema("edit","Replace exact old strings by path or id. Use line to disambiguate repeated starts. Edits may touch but cannot overlap.",edit,&["version","edits"]),
        schema("write","Replace the whole document by path or id. Never split a write.",write,&["version","text"]),
        schema("create","Create at path, or under parent ID with name.",create,&["version","kind"]),
        schema("move","Move path or id into to_path or to_id, or rename with name. Choose one.",moving,&["version"]),
        schema("delete","Move a path or id to trash.",base,&["version"]),
        schema("undo","Undo this agent's intent.",json!({"version":string,"intent":string}),&["intent","version"]),
    ]})
}

fn schema(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_targets_cannot_fall_back_and_merge_is_not_an_option() {
        for (name, args) in [
            ("delete", r#"{"version":"heads:","path":"/doc","id":null}"#),
            (
                "move",
                r#"{"version":"heads:","path":"/doc","name":"x","to_id":null}"#,
            ),
            (
                "write",
                r#"{"version":"heads:","path":"/doc","merge":true,"text":"x"}"#,
            ),
            ("read", r#"{"path":"/doc","version":null}"#),
            ("find", r#"{"path":"/doc","text":"a","id":null}"#),
            ("find", r#"{"path":"/doc","text":"a","version":"heads:"}"#),
            (
                "edit",
                r#"{"path":"/doc","version":"heads:","edits":[{"old":"a","new":"b","line":null}]}"#,
            ),
        ] {
            assert!(Queued::new(name, args).unwrap().parse().is_err(), "{name}");
        }
    }
}
