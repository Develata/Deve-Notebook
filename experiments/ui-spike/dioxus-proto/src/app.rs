//! The one component tree every variant renders: a file tree, a formula strip and the
//! framework's own `<textarea>` holding the document. Shared unchanged by all four builds.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use dioxus::prelude::*;

use crate::formulas;

/// The 100,000-char corpus document, used when no note file is supplied.
pub const CORPUS_DOC: &str = include_str!("../../corpus/doc-100k.md");
/// `git ls-files docs` minus `docs/overview/` and `docs/report/` (193 files).
const TREE_LIST: &str = include_str!("../assets/tree.txt");

const CSS: &str = r#"
html, body { margin: 0; padding: 0; height: 100%; background: #fff; color: #111; }
body { font-family: -apple-system, "PingFang SC", "Hiragino Sans GB", sans-serif; font-size: 13px; }
#main { height: 100%; }
.root { display: flex; flex-direction: row; height: 100vh; width: 100vw; overflow: hidden; }
.tree { width: 260px; flex-shrink: 0; overflow-y: scroll; border-right: 1px solid #ccc; background: #f6f6f6; }
.row { padding: 1px 4px; white-space: nowrap; cursor: pointer; }
.row.sel { background: #b5d5ff; }
.dir { font-weight: bold; }
.main { flex-grow: 1; display: flex; flex-direction: column; min-width: 0; }
.formulas { background: #fffbe6; display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; border-bottom: 1px solid #ccc; padding: 4px; flex-shrink: 0; }
.formulas img { margin: 2px 8px; height: 40px; }
.status { flex-shrink: 0; border-top: 1px solid #ccc; padding: 2px 8px; color: #444; }
.formulas .err { color: #b00; margin: 2px 8px; }
.editor { flex-grow: 1; width: 100%; box-sizing: border-box; border: none; padding: 8px; font-family: Menlo, "PingFang SC", "Hiragino Sans GB", monospace; font-size: 14px; line-height: 1.4; resize: none; }
"#;

/// The document the editor starts with. A platform launcher may set it before launch (the
/// harness note); otherwise the corpus document is used.
pub static INITIAL_DOC: OnceLock<String> = OnceLock::new();

fn initial_doc() -> &'static str {
    INITIAL_DOC.get().map(String::as_str).unwrap_or(CORPUS_DOC)
}

#[component]
pub fn App() -> Element {
    rsx! {
        style { {CSS} }
        div { class: "root",
            FileTree {}
            div { class: "main",
                FormulaStrip {}
                Editor {}
                div { class: "status", "状态：就绪 · 中文渲染测试 · Markdown" }
            }
        }
    }
}

/// Uncontrolled: `value` is set once and never echoed through a signal, so a keystroke costs
/// only what the framework's own editor does.
#[component]
fn Editor() -> Element {
    let text = initial_doc();
    rsx! {
        textarea { id: "editor", class: "editor", spellcheck: "false", value: "{text}" }
    }
}

#[component]
fn FormulaStrip() -> Element {
    // Rendered once at mount; `formulas::render_all` reports its own cost on stderr.
    let rendered = use_hook(formulas::render_all);
    rsx! {
        div { class: "formulas",
            for (index , item) in rendered.iter().enumerate() {
                match item {
                    Ok(uri) => rsx! { img { key: "{index}", src: "{uri}" } },
                    Err(error) => rsx! { span { key: "{index}", class: "err", "formula {index}: {error}" } },
                }
            }
        }
    }
}

/// One visible row of the tree.
struct Row {
    path: &'static str,
    name: &'static str,
    depth: usize,
    is_dir: bool,
}

/// Every directory and file of the list, in pre-order, directories before their contents.
fn all_rows() -> Vec<Row> {
    let mut rows = Vec::new();
    let mut seen_dirs = BTreeSet::new();
    for path in TREE_LIST.lines().filter(|line| !line.is_empty()) {
        for (index, _) in path.match_indices('/') {
            let dir = &path[..index];
            if seen_dirs.insert(dir) {
                rows.push(Row {
                    path: dir,
                    name: dir.rsplit('/').next().unwrap_or(dir),
                    depth: dir.matches('/').count(),
                    is_dir: true,
                });
            }
        }
        rows.push(Row {
            path,
            name: path.rsplit('/').next().unwrap_or(path),
            depth: path.matches('/').count(),
            is_dir: false,
        });
    }
    rows
}

#[component]
fn FileTree() -> Element {
    let rows = use_hook(|| std::rc::Rc::new(all_rows()));
    // Collapsed directories; everything starts expanded so all rows are laid out.
    let mut collapsed = use_signal(BTreeSet::<&'static str>::new);
    let mut selected = use_signal(|| None::<&'static str>);
    let collapsed_now = collapsed.read();
    let visible = rows.iter().filter(|row| {
        !collapsed_now.iter().any(|dir| {
            row.path.len() > dir.len()
                && row.path.starts_with(dir)
                && row.path.as_bytes()[dir.len()] == b'/'
        })
    });
    rsx! {
        div { class: "tree",
            for row in visible {
                div {
                    key: "{row.path}",
                    class: if row.is_dir { "row dir" } else if *selected.read() == Some(row.path) { "row sel" } else { "row" },
                    style: "padding-left: {row.depth * 12 + 4}px",
                    onclick: {
                        let (path, is_dir) = (row.path, row.is_dir);
                        move |_| {
                            if is_dir {
                                let mut set = collapsed.write();
                                if !set.remove(path) {
                                    set.insert(path);
                                }
                            } else {
                                selected.set(Some(path));
                            }
                        }
                    },
                    if row.is_dir {
                        if collapsed_now.contains(row.path) { "▸ {row.name}" } else { "▾ {row.name}" }
                    } else {
                        "{row.name}"
                    }
                }
            }
        }
    }
}
