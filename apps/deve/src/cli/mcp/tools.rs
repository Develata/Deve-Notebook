use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Query {
    pub path: Option<String>,
    pub id: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<usize>,
    pub line: Option<usize>,
    pub version: Option<String>,
}

pub(super) enum Tool {
    List(Query),
    Read(Query),
}

pub(super) fn parse(name: &str, args: &str) -> Option<serde_json::Result<Tool>> {
    if !args.starts_with('{') {
        return None;
    }
    Some(match name {
        "list" => serde_json::from_str(args).map(Tool::List),
        "read" => serde_json::from_str(args).map(Tool::Read),
        _ => return None,
    })
}

pub(super) fn list() -> Value {
    let string = json!({"type":"string"});
    let target = json!({"path":string,"id":string,"cursor":string});
    let mut read = target.clone();
    read["version"] = string;
    read["limit"] =
        json!({"type":"integer","minimum":1,"maximum":64,"default":16,"description":"KiB"});
    read["line"] = json!({"type":"integer","minimum":1});
    json!({"tools":[
        schema("list","List children by path or id (default /). Repeat the query with cursor for more.",target,&[]),
        schema("read","Read by path or id at version or latest. Repeat with cursor for more.",read,&[]),
    ]})
}

fn schema(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
}
