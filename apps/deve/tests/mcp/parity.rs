//! P7's relay and typed call comparison. Spell out every catalog field
//! here so that even a new optional field needs a decision.
use super::*;
use common::{relay::typed, writes::node};
use deve_model::{
    BranchId, Frontier, OpId,
    request::{Command, CommandBase, EditInput, RequestForm, RequestV1, Splice},
    wire::{At, Scope, TreeList, TreeResolve, TreeRoot, ViewGet},
};

fn schema(m: &mut Mcp) {
    m.send(json!({"jsonrpc":"2.0","method":"tools/list","id":"catalog","params":{}}));
    let catalog = m.receive();
    let tools = catalog["result"]["tools"].as_array().unwrap();
    let expected = [
        ("list", "cursor id path"),
        ("read", "cursor id limit line path version"),
        ("find", "id limit line path text"),
        ("create", "kind name parent path version"),
        ("write", "id path text version"),
        ("edit", "edits id path version"),
        ("move", "id name path to_id to_path version"),
        ("delete", "id path version"),
        ("undo", "intent version"),
    ];
    assert_eq!(tools.len(), expected.len());
    for (name, fields) in expected {
        let tool = tools.iter().find(|t| t["name"] == name).unwrap();
        let props = &tool["inputSchema"]["properties"];
        let mut names: Vec<_> = props.as_object().unwrap().keys().cloned().collect();
        names.sort();
        assert_eq!(names.join(" "), fields, "{name}");
        if name == "edit" {
            let edits = props["edits"]["items"]["properties"].as_object().unwrap();
            assert_eq!(edits.len(), 3);
            assert!(
                ["old", "new", "line"]
                    .iter()
                    .all(|k| edits.contains_key(*k))
            );
        }
    }
}

fn heads(version: &Value) -> Frontier {
    version
        .as_str()
        .unwrap()
        .strip_prefix("heads:")
        .unwrap()
        .split(',')
        .filter(|s| !s.is_empty())
        .map(|word| OpId(node(&json!(word)).0))
        .collect()
}

fn intent(value: &Value) -> IntentId {
    let text = value.as_str().unwrap();
    assert_eq!(text.len(), 32);
    IntentId(std::array::from_fn(|i| {
        u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap()
    }))
}

#[test]
fn tool_fields_reach_the_catalog() {
    use Command::*;
    common::writes::with_cli_within(common::owner::LONG, async {
        let mut f = Fixture::initialized();
        agent(&f);
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let _host = f.start();
        bot(&f, "7776000");
        let mut m = Mcp::open(&front);
        schema(&mut m);
        let branch = BranchId::MAIN;
        let author = ActorId([6; 32]);
        let root = m.call("list", json!({"id":id(NodeId::ROOT)}));
        let key = DeviceKey::open(&f.device.join("agents/bot"))
            .unwrap()
            .public_key();
        let send = |m: &mut Mcp,
                    tool: &str,
                    args: Value,
                    make: &dyn Fn(CommandBase) -> Command<'static>| {
            let cut = heads(&args["version"]);
            let answer = m.call(tool, args);
            assert!(answer["intent"].is_string(), "{answer}");
            let messages = seen.messages();
            let message = messages
                .iter()
                .rev()
                .find(|s| {
                    let v: Value = serde_json::from_str(s).unwrap();
                    v["params"]["request_id"] == answer["request_id"]
                        && v["params"]["intent"] == answer["intent"]
                })
                .unwrap();
            typed(message, |call| {
                let Call::Command(sent) = call else {
                    panic!("{call:?}")
                };
                let intent = intent(&answer["intent"]);
                assert_eq!(id(intent), answer["intent"]);
                let expected = make(CommandBase {
                    branch,
                    base: cut,
                    intent,
                });
                let request = RequestV1::command(f.repo, author, expected).unwrap();
                let digest = request.digest();
                let RequestForm::Command(command) = request.form else {
                    unreachable!()
                };
                assert_eq!(
                    sent,
                    &deve_model::wire::CommandCall {
                        creating_key: key,
                        request_id: sent.request_id,
                        digest,
                        repo: f.repo,
                        method_version: 1,
                        command
                    }
                );
            })
            .unwrap();
            answer
        };
        let parent = NodeId::ROOT;
        let dir = send(
            &mut m,
            "create",
            json!({"path":"/d","version":root["version"],"kind":"directory"}),
            &|base| DirCreate {
                parent,
                base,
                name: "d",
            },
        );
        let dst = node(&dir["id"]);
        let made = send(
            &mut m,
            "create",
            json!({"name":"a","parent":id(parent),"version":dir["version"],"kind":"document"}),
            &|base| DocCreate {
                parent,
                base,
                name: "a",
            },
        );
        let doc = node(&made["id"]);
        let wrote = send(
            &mut m,
            "write",
            json!({"path":"/a","text":"文ab\nabc","version":made["version"]}),
            &|base| DocEdit {
                doc,
                base,
                merge: false,
                input: EditInput::Whole("文ab\nabc"),
            },
        );
        let found = m.call("find", json!({"path":"/a","text":"ab","line":2,"limit":1}));
        assert_eq!(found["version"], wrote["version"]);
        assert_eq!(found["places"][0]["row"], 2);
        let page = m.call(
            "read",
            json!({"path":"/a","version":wrote["version"],"line":2,"limit":1}),
        );
        assert_eq!(page["text"], "abc");
        let mut checked = [false; 3];
        for message in seen.messages() {
            if !matches!(
                method(&message).as_str(),
                "tree.list" | "tree.resolve" | "view.get"
            ) {
                continue;
            }
            typed(&message, |call| match call {
                Call::TreeList(TreeList {
                    branch: b,
                    at,
                    parent: p,
                    page,
                }) => {
                    assert_eq!((*b, *p, page.as_ref()), (branch, parent, None));
                    assert_eq!(*at, At::Frontier(heads(&root["version"])));
                    checked[0] = true;
                }
                Call::TreeResolve(TreeResolve {
                    branch: b,
                    at,
                    root,
                    components,
                    page,
                }) => {
                    if *at == At::Frontier(heads(&wrote["version"])) {
                        assert_eq!((*b, root, page.as_ref()), (branch, &TreeRoot::Root, None));
                        assert!(components.iter().eq(["a"]));
                        checked[1] = true;
                    }
                }
                Call::ViewGet(ViewGet {
                    branch: b,
                    at,
                    scope,
                    page,
                }) => {
                    if *at == At::Frontier(heads(&wrote["version"])) {
                        assert_eq!((*b, scope, page.as_ref()), (branch, &Scope::Doc(doc), None));
                        checked[2] = true;
                    }
                }
                _ => unreachable!(),
            })
            .unwrap();
        }
        assert_eq!(checked, [true; 3]);
        let edited = send(
            &mut m,
            "edit",
            json!({"id":made["id"],"version":page["version"],"edits":[{"old":"ab","line":2,"new":"z"}]}),
            &|base| DocEdit {
                doc,
                base,
                merge: false,
                input: EditInput::Splices(vec![Splice {
                    pos: 4,
                    len: 2,
                    text: "z",
                }]),
            },
        );
        let moved = send(
            &mut m,
            "move",
            json!({"path":"/a","to_id":dir["id"],"version":edited["version"]}),
            &|base| TreeMove {
                node: doc,
                base,
                dst,
            },
        );
        let renamed = send(
            &mut m,
            "move",
            json!({"id":made["id"],"name":"b","version":moved["version"]}),
            &|base| TreeRename {
                node: doc,
                base,
                name: "b",
            },
        );
        let deleted = send(
            &mut m,
            "delete",
            json!({"path":"/d/b","version":renamed["version"]}),
            &|base| TreeDelete { node: doc, base },
        );
        let target_intent = intent(&deleted["intent"]);
        send(
            &mut m,
            "undo",
            json!({"intent":deleted["intent"],"version":deleted["version"]}),
            &|base| UndoIntent {
                base,
                target_author: author,
                target_intent,
            },
        );
    });
}
