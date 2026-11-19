//! Research harness for `docs/research/2026-11-19-competitor-survey.md`.
//!
//! `cargo run --release -- cases`: how dialect constructs parse with our proposed
//! options, and how they degrade under plain CommonMark (no extensions).
//! `cargo run --release -- bench`: comrak 0.59 full-parse time on two 100k-class
//! corpora, with and without a StickyMD-style owned-tree copy, same version and
//! same options, so the copy cost is separated from the parse cost.

use comrak::nodes::{AstNode, NodeValue};
use comrak::{Arena, Options, markdown_to_html, parse_document};
use std::time::Instant;

/// Proposed dialect set S (survey §1.2).
fn dialect() -> Options<'static> {
    let mut o = Options::default();
    o.extension.strikethrough = true;
    o.extension.table = true;
    o.extension.autolink = true;
    o.extension.tasklist = true;
    o.extension.footnotes = true;
    o.extension.front_matter_delimiter = Some("---".into());
    o.extension.alerts = true;
    o.extension.math_dollars = true;
    o.extension.math_code = true;
    o
}

/// The option set of StickyMD `experiments/phase-01/markdown-math/src/lib.rs`.
fn stickymd() -> Options<'static> {
    let mut o = Options::default();
    o.extension.math_dollars = true;
    o.extension.math_latex = true;
    o.extension.table = true;
    o.extension.tasklist = true;
    o.extension.strikethrough = true;
    o
}

/// Mirror of StickyMD's `OwnedNode`: one `String` per node kind and sourcepos,
/// plus owned literals.
#[allow(dead_code)]
struct OwnedNode {
    kind: String,
    source_position: String,
    literal: Option<String>,
    display_math: Option<bool>,
    children: Vec<OwnedNode>,
}

fn literal(value: &NodeValue) -> (Option<String>, Option<bool>) {
    match value {
        NodeValue::Text(text) => (Some(text.to_string()), None),
        NodeValue::Math(math) => (Some(math.literal.clone()), Some(math.display_math)),
        NodeValue::HtmlBlock(html) => (Some(html.literal.clone()), None),
        NodeValue::HtmlInline(html) => (Some(html.clone()), None),
        NodeValue::Code(code) => (Some(code.literal.clone()), None),
        NodeValue::CodeBlock(code) => (Some(code.literal.clone()), None),
        _ => (None, None),
    }
}

fn own<'a>(node: &'a AstNode<'a>) -> OwnedNode {
    let data = node.data();
    let kind = data.value.xml_node_name().to_string();
    let source_position = data.sourcepos.to_string();
    let (literal, display_math) = literal(&data.value);
    drop(data);
    OwnedNode {
        kind,
        source_position,
        literal,
        display_math,
        children: node.children().map(own).collect(),
    }
}

fn cases() {
    let dialect = dialect();
    let plain = Options::default();
    let rows: &[(&str, &Options)] = &[
        ("costs $5 and $6 today", &dialect),
        ("$ x$ and $x $ and $x$", &dialect),
        ("$x$5", &dialect),
        ("$`a+b`$", &dialect),
        ("> [!NOTE]\n> hi", &dialect),
        ("> [!theorem]\n> hi", &dialect),
        // Degradation under plain CommonMark.
        ("$a_1 + b_1$ and $x*y*z$", &plain),
        ("$`a_1 + b_1`$", &plain),
        ("\\(x\\) and \\[y\\]", &plain),
        ("---\ntitle: t\ntags: [m]\n---\n\nBody", &plain),
        ("See[^1].\n\n[^1]: Dembo", &plain),
        ("See[^1].\n\n[^1]: Dembo and Zeitouni", &plain),
        ("> [!NOTE]\n> hi", &plain),
        // Byte-level inputs the projection must carry unchanged (ADR 0022).
        ("\u{feff}# Title after BOM", &dialect),
        ("# A\r\n\r\npara\r\nline\r\n", &dialect),
        ("---\r\ntitle: t\r\n---\r\n\r\nBody\r\n", &dialect),
        ("line one\u{2028}line two", &dialect),
        ("$x$\r\n\r\n$$\r\ny\r\n$$\r\n", &dialect),
    ];
    for (src, opts) in rows {
        let label = if std::ptr::eq(*opts, &plain) {
            "plain"
        } else {
            "dialect"
        };
        println!(
            "[{label}] {src:?}\n  -> {}",
            markdown_to_html(src, opts).trim().replace('\n', " ")
        );
    }
}

fn mixed_block(i: usize) -> String {
    let p = i.saturating_sub(1);
    format!(
        "## 第 {i} 节 随机图与大偏差\n\n设 $G(n,p)$ 为 Erdős–Rényi 随机图，**巨分支**的大小满足 $|C_1|/n \\to \\theta(c)$，其中 $c=np$。参见 [上一节](sec-{p}.md) 与脚注[^{i}]。\n\n$$\n\\lim_{{n\\to\\infty}} \\frac{{1}}{{n}} \\log \\mathbb{{P}}(|C_1| \\ge a n) = -I(a)\n$$\n\n- [ ] 检查 $I$ 的凸性\n- [x] 写出 Cramér 定理的条件\n\n| 量 | 含义 |\n|---|---|\n| $c$ | 平均度 |\n\n```rust\nfn f(x: u32) -> u32 {{ x + 1 }}\n```\n\n[^{i}]: 见 Dembo–Zeitouni 定理 2.2.3。\n\n"
    )
}

/// 279 mixed blocks, about 100k chars.
fn mixed() -> String {
    let mut doc = String::from("---\ntitle: bench\ntags: [math]\n---\n\n");
    let mut i = 0;
    while doc.chars().count() < 100_000 {
        doc.push_str(&mixed_block(i));
        i += 1;
    }
    doc
}

/// StickyMD's synthetic block, filled to 100 KiB.
fn dense() -> String {
    let block = "## 标题\n\n中文 English **bold** $a^2+b^2=c^2$.\n\n- [ ] task\n\n";
    let mut doc = String::with_capacity(100 * 1024 + block.len());
    while doc.len() < 100 * 1024 {
        doc.push_str(block);
    }
    doc
}

fn measure(mut f: impl FnMut()) -> (f64, f64, f64) {
    for _ in 0..3 {
        f();
    }
    let mut ms: Vec<f64> = (0..60)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (ms[30], ms[57], ms[59])
}

fn bench() {
    for (name, doc) in [("mixed", mixed()), ("dense", dense())] {
        println!("{name}: {} chars, {} bytes", doc.chars().count(), doc.len());
        for (opt_name, opts) in [("dialect", dialect()), ("stickymd", stickymd())] {
            let (p50, p95, max) = measure(|| {
                let arena = Arena::new();
                std::hint::black_box(parse_document(&arena, &doc, &opts));
            });
            println!("  {opt_name:8} parse       p50 {p50:6.2} ms  p95 {p95:6.2}  max {max:6.2}");
            let (p50, p95, max) = measure(|| {
                let arena = Arena::new();
                let root = parse_document(&arena, &doc, &opts);
                std::hint::black_box(own(root));
            });
            println!("  {opt_name:8} parse+own   p50 {p50:6.2} ms  p95 {p95:6.2}  max {max:6.2}");
        }
    }
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("cases") => cases(),
        Some("bench") => bench(),
        _ => eprintln!("usage: competitor-bench cases|bench"),
    }
}
