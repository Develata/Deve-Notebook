**BLOCK** — `main` 的 `1da4e4a41` 上，P4 §A r4 修复了已有 pin 时的两个反例，但只持久化 descriptor 时，`init` 的公开规则与库入口仍会选择不同分支。Linux 日志可定位，52 项通过和真实 POSIX ACL xattr 测试均有证据，源码 SHA 和完整命令仍缺运行记录佐证。

### BLOCKER

- **BLOCKER** — [2-p4.md:190](~/gitclone/Deve-Notebook/docs/work/2-p4.md:190)、[2-p4.md:193](~/gitclone/Deve-Notebook/docs/work/2-p4.md:193)、[B5 §B.2](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:300) — **反例**：可信本地 descriptor A 已落盘，独立 pin 尚未保存，根文件缺失。§A.5 要求返回 `IdentityNeedsRestore`，库规则却允许在没有 pin 时生成。若根文件位置上已有同一口令可打开的 B，库规则也允许采用 B。指定 SHA 的入口只收 `Option<RepoId>`，现有验收只覆盖已有 pin 的两种情况。**影响**：重试仍可能改变仓库身份，发布的新文件还会阻碍原身份恢复。**最小修复**：明确入口的预期身份如何由可信 pin 或可信本地 descriptor 得到。只有两者均未持久化才允许首次采用或生成。两者并存时先核对一致性。补仅有 descriptor 时根文件缺失和根文件属于 B 的用例。[库入口](~/gitclone/Deve-Notebook-p4a/apps/deve/src/root_file.rs:150)

### SHOULD_FIX

- **SHOULD_FIX** — [2-p4.md:295](~/gitclone/Deve-Notebook/docs/work/2-p4.md:295)、[Linux 日志开头](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/linux-128d8c9b4.log:1) — **反例**：同一源码树执行 `cargo test -p deve`，只要锁文件无需更新，就可能产生相同的编译和测试摘要。现有日志也未打印源码 SHA、`git archive` 命令或容器镜像标识。**影响**：可以核实结果并与该提交的测试源码相互印证，无法独立绑定到记录中的精确输入和命令。**最小修复**：关联当次启动记录，包含完整 SHA、归档命令、镜像标识、Cargo 命令及退出状态。若启动记录已遗失，标明这些字段来自运行者记录，在下次采证时一并捕获。[Cargo `--locked` 文档](https://doc.rust-lang.org/cargo/commands/cargo-test.html#manifest-options)

- **SHOULD_FIX** — [2-p4.md:101](~/gitclone/Deve-Notebook/docs/work/2-p4.md:101)、[Linux ACL 测试](~/gitclone/Deve-Notebook-p4a/apps/deve/tests/device.rs:193) — **反例**：测试为另一 UID 写入读权限条目，同时将 ACL mask 设为零。内核访问检查下该 UID 没有有效读权限，应用仍拒绝。Linux 条款可读成按条目拒绝，总则也可读成只拒绝有效授权。**影响**：两种解读会对同一个 `0600` 文件给出不同结果。**最小修复**：明确写出 Linux 对其他主体的非零权限条目在零 mask 下也拒绝，与本次实测的保守规则一致。[Linux `acl(5)`](https://man7.org/linux/man-pages/man5/acl.5.html#ACCESS_CHECK_ALGORITHM)

### NICE_TO_HAVE

- **NICE_TO_HAVE** — [2-p4.md:3](~/gitclone/Deve-Notebook/docs/work/2-p4.md:3) — **反例**：只看状态行的读者会把本次审阅对象识别为 r3，旁边的变更说明则标为 r4。**影响**：审阅记录容易挂到错误版本。**最小修复**：将状态行改为 `draft r4`。

### 已核实

- r3 基线为 `5f24d58cc`，r4 正文提交为 `99245e364`，其后的 `1da4e4a41` 添加 Linux 记录。两版正文、差异、上轮审阅和仓库规则与指定 Git 对象逐字节一致，契约摘录与对应正文相符。
- **上轮修复**：已有 pin 的两条反例均有明确拒绝规则和测试。固定小写 basename 封住了 r4 发布及重试时的大小写别名入口。尾部 `/`、`/.` 已明确拒绝，验收区分目录链接、文件链接和 FIFO。本机只读探针也复现了 `/tmp` 被 `O_NOFOLLOW` 拒绝而 `/tmp/`、`/tmp/.` 可打开。`logN=256` 与 31 字节 stanza body 均先归为畸形头，放宽提示仅在默认上限 17 遇到 18 时出现。摘要、Q5、§A.4 和 Q-P4-1 对 D47 的表述一致，均按同一 OS 用户串行，并声明多用户限制。[Apple APFS 文件名规则](https://developer.apple.com/library/archive/documentation/FileManagement/Conceptual/APFS_Guide/FAQ/FAQ.html) · [Linux 路径解析](https://man7.org/linux/man-pages/man7/path_resolution.7.html#Trailing_slashes) · [C2SP age 规范](https://c2sp.org/age#scrypt-recipient-stanza) · [Rust age 0.12.1](https://github.com/str4d/rage/blob/v0.12.1/age/src/native/scrypt.rs#L199-L224) · [Q5](~/gitclone/Deve-Notebook/docs/work/2.md:95)
- **Linux 实测记录**：bundle 和工作树中的日志逐字节相同，均为 15,053 字节。日志显示 Linux `7.0.14-linuxkit`、`aarch64`、UID 0、`rustc 1.97.0`，合计 `34 + 6 + 11 + 1 = 52` 项通过，零失败、零忽略。ACL 用例显示 `ok`，对应源码直接调用 `fsetxattr` 写入 `system.posix_acl_access`，断言调用成功、模式仍为 `0600`，再断言应用拒绝。链接、FIFO 和设备密钥进程竞态用例也显示通过。[测试结果](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/linux-128d8c9b4.log:388) · [ACL 系统调用](~/gitclone/Deve-Notebook-p4a/apps/deve/tests/device.rs:213)

### 未核实

- **NEEDS_VERIFICATION** — 本轮未重跑 Linux 测试或 workspace 门禁，未验证另一 UID 持有文件、压力下的并发、掉电恢复或 P6 联合峰值。`128d8c9b4` 的源码可读，仅用于核对规格可实现性和日志对应的测试行为。代码评审、`init` 的账本步骤和 P7 路径布局均未覆盖。全程只读。