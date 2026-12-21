//! Exercise the product boundaries on identical closed-store snapshots.
//! A corrupt read stops its store. Each call gets a fresh copy so the next
//! comparison cannot pass because the previous call stopped its reader.
use super::*;
use deve_core::{HistoryFilter, ReadError};
use deve_ledger::store::StoreError;
use std::fmt::Debug;
use std::num::NonZeroUsize;

const ALL: NonZeroUsize = NonZeroUsize::MAX;
const BUDGETS: [usize; 3] = [0, 160, usize::MAX];

struct Fixture {
    db: Db,
    deletions: Vec<(&'static str, Vec<u8>)>,
    join: OpId,
    anchor: OpId,
}

impl Fixture {
    fn new() -> Self {
        let db = Db::host();
        let mut e = db.engine();
        let w = world();
        for name in ["AN3", "tX"] {
            admit(&mut e, &fixture(name));
        }
        let mut op = w.get("tX").op.clone();
        op.intent = IntentId::from_u64(9000);
        let sibling = admit(&mut e, &signed(&op, "D1"));
        op.parents = [sibling, w.id("tX")].into();
        op.intent = IntentId::from_u64(9001);
        let join = admit(&mut e, &signed(&op, "D1"));
        let mut op = w.get("AN3").op.clone();
        op.intent = IntentId::from_u64(9002);
        op.auth_deps = [w.id("AN3"), join, w.id("m1")].into();
        let Payload::Anchor(a) = &mut op.payload else {
            unreachable!()
        };
        a.frontier = op.auth_deps.clone();
        let anchor = admit(&mut e, &signed(&op, "D1"));
        let mut deletions = vec![
            ("ops", w.id("AN3").0.to_vec()),
            ("ops", w.id("t0").0.to_vec()),
        ];
        for table in [
            "history_order",
            "heads",
            "heights",
            "dag_log",
            "reach_L_op",
            "reach_R_op",
            "reach_L_node",
            "reach_R_node",
        ] {
            let rows = e.test_store().table_rows(table).unwrap();
            let pick = match table {
                "history_order" => rows
                    .iter()
                    .position(|(k, _)| k.ends_with(&w.id("tX").0))
                    .unwrap(),
                "heads" => rows.iter().position(|(k, _)| k.ends_with(&join.0)).unwrap(),
                "heights" | "reach_L_op" | "reach_R_op" => {
                    rows.iter().position(|(k, _)| k == &w.id("t0").0).unwrap()
                }
                _ => rows.len() / 2,
            };
            deletions.push((table, rows[pick].0.clone()));
        }
        e.close().unwrap();
        Self {
            db,
            deletions,
            join,
            anchor,
        }
    }

    fn check<T: Debug + Eq>(&self, site: &str, call: impl Fn(&mut Engine) -> Option<T>) {
        let run = |deletion: Option<&(&str, Vec<u8>)>, budget: Option<usize>| {
            let copy = Db(tempfile::tempdir().unwrap());
            for entry in std::fs::read_dir(self.db.0.path()).unwrap() {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_file() {
                    std::fs::copy(entry.path(), copy.0.path().join(entry.file_name())).unwrap();
                }
            }
            let mut e = copy.engine();
            if let Some((table, key)) = deletion {
                e.test_store().test_edit_raw_row(table, key, None).unwrap();
            }
            if let Some(bytes) = budget {
                e.test_set_frontier_budget(bytes);
            } else {
                e.test_store().test_pre_d78(true);
            }
            call(&mut e)
        };
        let intact = run(None, None).expect(site);
        for budget in BUDGETS {
            assert_eq!(
                run(None, Some(budget)).as_ref(),
                Some(&intact),
                "{site} intact {budget}"
            );
        }
        for deletion in &self.deletions {
            let old = run(Some(deletion), None);
            for budget in BUDGETS {
                if let Some(value) = run(Some(deletion), Some(budget)) {
                    assert!(
                        value == intact || old.as_ref() == Some(&value),
                        "{site} {deletion:?} budget {budget}: {value:?}, intact {intact:?}, old {old:?}"
                    );
                }
            }
        }
    }
}

fn read<T>(result: Result<T, ReadError>) -> Option<Result<T, String>> {
    match result {
        Err(ReadError::Store(StoreError::StoreCorrupt(_))) => None,
        Err(ReadError::Store(other)) => panic!("{other:?}"),
        other => Some(other.map_err(|e| format!("{e:?}"))),
    }
}

#[test]
fn deletion_differential_reads() {
    let f = Fixture::new();
    let doc = NodeId(world().id("c0").0);
    let at = At::Anchor(f.anchor);
    let base: Frontier = [f.join, world().id("m1")].into();
    let version = At::Frontier(base.clone());
    f.check("repository_page", |e| {
        read(e.anchor_list(MAIN, &at, None, None, ALL))
    });
    f.check("repository_heads", |e| {
        read(e.identity_grants(&at, None, None, ALL))
    });
    f.check("tree_list", |e| {
        read(e.tree_list(MAIN, &version, NodeId::ROOT, None, ALL))
    });
    f.check("tree_resolve", |e| {
        read(e.tree_resolve(MAIN, &version, NodeId::ROOT, &["notes.md"]))
    });
    for scope in [Scope::Tree, Scope::Document(doc)] {
        f.check("view_get", |e| {
            read(e.view_get(MAIN, &version, scope, None, ALL))
        });
    }
    f.check("history_list", |e| {
        read(e.history_list(MAIN, &version, doc, HistoryFilter::default(), None, ALL))
    });
    f.check("scope_heads/inclusion", |e| {
        read(e.view_inclusion(
            MAIN,
            &version,
            &[world().id("t0"), world().id("AN3"), f.join, OpId([255; 32])],
        ))
    });
    f.check("tip/heads", |e| {
        read(e.view_get(MAIN, &At::Tip, Scope::Document(doc), None, ALL))
    });
    f.check("replay_heads", |e| {
        read(e.project_base(&base, MAIN, Target::Doc(doc)))
    });
}

#[test]
fn deletion_differential_commands() {
    let f = Fixture::new();
    let doc = NodeId(world().id("c0").0);
    let stale = CommandBase {
        base: [world().id("tX")].into(),
        ..base(9010)
    };
    let edit = |base| Command::DocEdit {
        doc,
        base,
        merge: true,
        input: request::EditInput::Whole("abc"),
    };
    for (site, cmd) in [
        (
            "tree kind/before",
            Command::TreeRestore {
                node: doc,
                dst: NodeId::ROOT,
                base: stale.clone(),
            },
        ),
        (
            "document refusal",
            Command::DocEdit {
                doc: NodeId(world().id("m1").0),
                base: stale.clone(),
                merge: true,
                input: request::EditInput::Whole("abc"),
            },
        ),
        ("edit descent", edit(stale)),
        (
            "control",
            Command::UndoIntent {
                base: CommandBase {
                    base: [f.join].into(),
                    ..base(9012)
                },
                target_author: actor("P"),
                target_intent: world().get("t0").op.intent,
            },
        ),
    ] {
        let req = request(cmd);
        f.check(site, |e| {
            let session = match e.open_session(key("K")) {
                Ok(s) => s,
                Err(StoreError::StoreCorrupt(_)) => return None,
                Err(other) => panic!("{other:?}"),
            };
            match e.command(&session, [42; 16], &req) {
                Ok(answer) => Some(answer),
                Err(CommandError::Store(StoreError::StoreCorrupt(_))) => None,
                Err(other) => panic!("{other:?}"),
            }
        });
    }
}
