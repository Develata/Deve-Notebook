> Record. codex-reviewer's narrow review of Claude's edits to P5-1 (`0d5e5101e`); its blocker was answered by reverting the hunk (`d111e4df9`). Local paths are shortened; links point to the files in the repo, whose line numbers may have moved since.

**`0d5e5101e` 有一个 BLOCKER。** B1 的文档准确。B2 的提前分配会让 wasm32 上原本返回 `DecodeError` 的输入触发 panic。已核对 HEAD、父提交 `37c00557f` 和干净的工作区，全程只读。

### B1 — `Code::is_recorded`

通过。`is_recorded(self)` 只检查 `detail_tag().is_some()`，因此由 `Code` 变体决定。`UnknownBase` 的标签是 `Some(0x0000)`，`BaseNotRepresentable` 的标签是 `Some(0x0011)`，两者都返回 `true`。S2 §8 同时规定了这两个码的 receipt 用法，以及各自的读错误和 CLI 本地拒绝用法。新增注释准确表达了「该码可以写入 receipt」。这与 P5 的代码表一致，P5-1 小节也没有另设按调用上下文判定的规则。无需修改。[实现](../../crates/deve-model/src/code.rs:209) · [P5 代码表](../../docs/work/2-p5.md:128) · [P5-1](../../docs/work/2-p5.md:134) · [S2 §8](../../docs/work/2-s2.md:1245)

### B2(a) — 分配安全

**BLOCKER — `command.rs:537`、`:590` — 输入字节检查通过后，仍可能触发容量 panic — 公开解码入口无法返回预期的结构错误 — 最小修复是恢复父提交的逐项解析和收集。**

`Reader::count(12)` 在读完计数后检查 `count <= remaining / 12`。wasm32 上 `u32 as usize` 不截断，检查本身没有乘法。相邻的 `set32` 中，先验的 `count <= remaining / 32` 也保证了 `count * 32` 不溢出。问题出在 `Vec` 的字节上限。每条 splice 的编码最少 12 字节，内存中的 `Splice` 在 wasm32 上占 16 字节，在常见 64 位目标上占 24 字节。若 wasm32 上 `count = 2²⁷` 且剩余 1.5 GiB，计数检查会通过，随后 `Vec` 请求 2 GiB，超过 `isize::MAX`，在解析第一条 splice 前就会 panic。这里 2 GiB 仍能用 `usize` 表示，Rust 的容量检查会拒绝它。[计数检查](../../crates/deve-model/src/request/command.rs:537) · [提前分配](../../crates/deve-model/src/request/command.rs:584) · [Rust 类型布局](https://doc.rust-lang.org/reference/type-layout.html#pointers-and-references-layout) · [Rust 1.97 分配实现](https://raw.githubusercontent.com/rust-lang/rust/1.97.0/library/alloc/src/raw_vec/mod.rs)

S2 §4.3 的 16 MiB 写入上限若在调用前执行，会挡住这个容量反例。当前公开的 `RequestV1::decode_command` 自身没有该上限。即使输入在 16 MiB 以内，新实现也可能在发现第一条 splice 无效之前，额外请求约 21.3 MiB（wasm32）或 32 MiB（常见 64 位）。实际 OOM 取决于运行时的可用内存。[公开解码入口](../../crates/deve-model/src/request.rs:84) · [S2 写入上限](../../docs/work/2-s2.md:981) · [Rust 分配失败语义](https://doc.rust-lang.org/std/alloc/fn.handle_alloc_error.html)

### B2(b) — 解码结果和错误顺序

两版在所需分配均成功时返回相同的 typed value 或首个 `DecodeError`。计数检查仍先于元素解析，每条仍按 `pos → len → 字符串长度 → UTF-8` 的顺序读取，尾随字节仍在参数全部解析成功后检查。零条 splice 的结果也相同。可观察的 `Vec::capacity()` 可以变化，这是该提交的预期效果。[字段读取](../../crates/deve-model/src/request/command.rs:545) · [尾随字节检查](../../crates/deve-model/src/request/command.rs:192)

分配失败时，B2(a) 的同一缺陷改变了错误优先级。若上述 wasm32 边界输入的第一条 splice 含有无效 UTF-8，父提交会在收集到第一个元素之前返回 `Err(Utf8)`，当前提交会先触发容量 panic。恢复逐项收集即可恢复这条路径的错误顺序。[Rust `Result` 收集实现](https://doc.rust-lang.org/src/core/result.rs.html#2158) · [Rust `Vec` 首元素处理](https://doc.rust-lang.org/src/alloc/vec/spec_from_iter_nested.rs.html#24)

**NEEDS_VERIFICATION — 构建与运行证据 —** `deve-model` 测试、wasm32 构建和 workspace clippy 的退出码均为作者报告。只读审查未重跑这些命令，也未在 wasm32 运行时复现边界反例。上述结论来自仓库代码和 Rust 分配实现的静态核对。[P5-1 验收要求](../../docs/work/2-p5.md:134)