**BLOCK。** `main` 的 `5f24d58cc` 上，P4 §A r3 解决了首次 `init` 在保存 pin 前中断的原始反例，但没有约束**已经有可信身份**时的重试。按现有文字，重试可以采用另一把有效根密钥，也可以在原根文件缺失时发布新身份。B3 已由 D47 关闭。

### BLOCKER

- **BLOCKER** — [2-p4.md:151](~/gitclone/Deve-Notebook/docs/work/2-p4.md:151)、[2-p4.md:180](~/gitclone/Deve-Notebook/docs/work/2-p4.md:180)、[2.md:407](~/gitclone/Deve-Notebook/docs/work/2.md:407)、[1b-b5.md:300](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:300) — **反例**：本地已保存可信 pin A，根文件位置上却是同一口令可打开、内部自洽的 B，例如误放的另一仓库备份。§A.5 要求采用 B 并把它变成 pin，§A.4 则要求与 A 比较。如果根文件缺失，§A.5 又允许直接生成并发布新身份。— **影响**：两种路径都可能改变已固定的仓库身份。缺文件时，新文件一旦发布，还会因禁止替换而阻塞正确恢复。— **最小修复**：把无 pin 采用限定在可信的本地首次初始化位置，明确目标目录及其解析路径受信任。已有可信 pin 或描述符时，先核对已有公开材料，冲突即拒绝。已有身份但根文件缺失时，要求按该身份恢复，发布前即拒绝生成。将这两个反例和原有无 pin 重试用例列入 §A.6。

### SHOULD_FIX

- **SHOULD_FIX** — [2-p4.md:45](~/gitclone/Deve-Notebook/docs/work/2-p4.md:45)、[2-p4.md:67](~/gitclone/Deve-Notebook/docs/work/2-p4.md:67) — **反例**：在大小写不敏感且保留原拼写的 APFS 上，创建者用 `Root.age`，被杀后重试用 `root.age`。两次解析可指向同一目标和锁，精确清理却漏掉 `.Root.age.0123456789abcdef.tmp`。当前卷的只读探针确认了这类大小写别名与目录枚举行为。— **影响**：原 B1 的跨目标误删已关闭，但重试仍可留下临时文件。— **最小修复**：规定每个密钥位置在所有发布和重试入口使用同一个规范 basename，并补大小写别名用例。[Apple APFS 文件名规则](https://developer.apple.com/library/archive/documentation/FileManagement/Conceptual/APFS_Guide/FAQ/FAQ.html)
- **SHOULD_FIX** — [2-p4.md:87](~/gitclone/Deve-Notebook/docs/work/2-p4.md:87)、[2-p4.md:215](~/gitclone/Deve-Notebook/docs/work/2-p4.md:215) — **反例**：本机只读探针中，`O_DIRECTORY | O_NOFOLLOW` 拒绝 `/tmp` 这个符号链接，却打开了 `/tmp/` 和 `/tmp/.`。§A.6 的单项 `a symlink` 可以只测密钥文件链接。— **影响**：祖先信任前提已补上，但验收仍可漏掉目标目录本身经链接解析的情况。— **最小修复**：对目标目录末尾的 `/` 和 `/.` 明确拒绝或先剥离后检查，并分别验收目录链接、密钥文件链接和 FIFO。[Linux 路径解析手册](https://man7.org/linux/man-pages/man7/path_resolution.7.html#Trailing_slashes)
- **SHOULD_FIX** — [2-p4.md:122](~/gitclone/Deve-Notebook/docs/work/2-p4.md:122)、[2-p4.md:130](~/gitclone/Deve-Notebook/docs/work/2-p4.md:130) — **反例**：`logN=256` 符合 age 的十进制文法，也超过两个配置上限。Rust `age` 0.12.1 在解析为 `u8` 时就拒绝，Go `age` 1.3.2 则将它判为超过上限。另一个边界是可解析但解码后仅 31 字节的 stanza body，Rust 在检查工作因子前将它判为头损坏。— **影响**：密文和明文超限分类已补齐，但不同实现仍可给同一输入返回不同的稳定错误。第 122 行也仍可读成所有超限错误都提示放宽选项。— **最小修复**：写明参数和 32 字节 body 的结构检查优先，指定超出 `u8` 的分类，并统一为仅默认上限 17 遇到 18 时提示选项。[C2SP age 规范](https://c2sp.org/age#scrypt-recipient-stanza) · [Rust age 0.12.1](https://github.com/str4d/rage/blob/v0.12.1/age/src/native/scrypt.rs#L199-L224) · [Go age 1.3.2](https://github.com/FiloSottile/age/blob/v1.3.2/scrypt.go#L151-L175)
- **SHOULD_FIX** — [2-p4.md:243](~/gitclone/Deve-Notebook/docs/work/2-p4.md:243)、[2-p4.md:275](~/gitclone/Deve-Notebook/docs/work/2-p4.md:275) — **反例**：两处 Linux 记录已相容，但都无法定位所述临时日志。`2d3da9adf` 的确含有真实 xattr 测试，源码无法证明该测试实际跑过。— **影响**：36 项历史结果和覆盖范围无法独立核实，也不能作为 r3 的运行凭据。— **最小修复**：合并为一条带 SHA、平台、命令、运行人与查阅人的记录，附可访问日志。找不到原日志时，标明该结果为转述。

### NICE_TO_HAVE

- **NICE_TO_HAVE** — [2-p4.md:12](~/gitclone/Deve-Notebook/docs/work/2-p4.md:12)、[2.md:95](~/gitclone/Deve-Notebook/docs/work/2.md:95) — **反例**：只读开头或 Q5 的读者仍可能把 Q-P4-1 当作待决，或把“跨进程”理解为跨 UID。§A.4 和 Q-P4-1 均准确记录了 D47。— **影响**：摘要与上位计划容易被误读，当前操作规则已有明确解释。— **最小修复**：把开头改为已决定，在 Q5 的跨进程锁后直接注明“同一 OS 用户，见 D47”，保留同机 host 与一次 unlock 的联合峰值测试。[D47](~/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:55) · [联合峰值验收](~/gitclone/Deve-Notebook/docs/work/2.md:449)

### 已核实

- bundle 的完整件与指定 Git 对象逐字节一致，契约摘录与 `HEAD` 对应行一致。目标文件最后由 `b5e909b4b` 更新，两笔后续 S2 提交没有改动它。两个工作树检查时均干净。
- 上轮 **B1 原反例关闭**，`root` 的清理规则不会匹配 `root.age` 的临时文件。**B3 依 D47 关闭**，§A.4 准确声明了多 OS 用户派生时超出 768 MB 目标。**B4、B5 在规格层关闭**，分别补上设备私钥写前检查、已有目标成功返回前的目录 `fsync`。上轮 NICE_TO_HAVE 的 `link` 前被杀和 `finish()` 失败也已纳入验收。[发布与验收](~/gitclone/Deve-Notebook/docs/work/2-p4.md:48) · [Apple ACL 继承规则](https://developer.apple.com/library/archive/documentation/FileManagement/Conceptual/FileSystemProgrammingGuide/FileSystemDetails/FileSystemDetails.html#//apple_ref/doc/uid/TP40010672-CH7-SW19) · [Linux `fsync(2)`](https://man7.org/linux/man-pages/man2/fsync.2.html)

### 未核实

- **NEEDS_VERIFICATION** — [2-p4.md:234](~/gitclone/Deve-Notebook/docs/work/2-p4.md:234) — 本轮未重跑 Cargo 门禁、age 互操作、ACL、并发、故障注入或掉电恢复测试，也未复测 RSS。历史运行声明仍需对应 SHA 的日志或重跑凭据。
- `p4a-keys` 的 `67fe37913` 可读，仅用于核对规格的可实现性。代码评审、`init` 的账本步骤、P7 路径布局及 P6 联合峰值均未覆盖。全程只读。