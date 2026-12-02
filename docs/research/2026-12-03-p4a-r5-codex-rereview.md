**BLOCK** — `main` 的 `69f93e84b` 上，P4 §A r5 已关闭上一轮的身份切换 blocker，但恢复源的命名豁免引入了新的数据丢失反例。合法备份可以被目标发布流程当作临时文件删除，且删除发生在新根文件发布之前。

### BLOCKER

- **BLOCKER** — [2-p4.md:92](~/gitclone/Deve-Notebook/docs/work/2-p4.md:92)、[2-p4.md:58](~/gitclone/Deve-Notebook/docs/work/2-p4.md:58) — **反例**：从 `state/.root.age.0123456789abcdef.tmp` 恢复到 `state/root.age`。源是普通文件，能解密并匹配可信 pin，目标尚不存在。— **机制**：命名豁免允许读取源，随后 §A.2 的清理器会按目标的临时文件模式删除同一个目录项。规格中的 “kept elsewhere” 没有明确要求源与目标分处不同目录，候选测试也明确允许两者在同一目录。— **影响**：即使恢复成功，源备份也会消失。若清理后、发布前进程被杀或写入失败，唯一备份和目标都可能不存在，无法重试。— **最小修复**：保留普通备份名的豁免，在发布或清理前拒绝与目标锁或临时文件命名空间重叠的源目录项。按打开后的目录判断是否为同一目录，并覆盖大小写别名。补一个拒绝后源字节仍完整、目标未创建的用例。[恢复调用顺序](~/gitclone/Deve-Notebook-p4a/apps/deve/src/root_file.rs:229) · [清理逻辑](~/gitclone/Deve-Notebook-p4a/apps/deve/src/key_file.rs:248) · [同目录恢复测试](~/gitclone/Deve-Notebook-p4a/apps/deve/src/root_file_acceptance.rs:466) · [Linux `unlinkat(2)`](https://man7.org/linux/man-pages/man2/unlink.2.html)

### SHOULD_FIX

- **SHOULD_FIX** — [2-p4.md:187](~/gitclone/Deve-Notebook/docs/work/2-p4.md:187)、[2-p4.md:193](~/gitclone/Deve-Notebook/docs/work/2-p4.md:193)、[2-p4.md:201](~/gitclone/Deve-Notebook/docs/work/2-p4.md:201) — **反例**：首次 `init` 尚未完成，只有 pin 已落盘，根文件有效且匹配。— **机制**：导语称首次完成前没有可信 `RepoId`，旧句又要求根文件匹配并不存在的 descriptor。新分支已能正确处理这类重试，但入口描述也与候选 SHA 不一致，候选由公开入口接收 pin 和 descriptor，并在库内解析预期身份。— **影响**：按文档实现的调用方可能拒绝合法重试，或把一致性检查放到错误的边界。— **最小修复**：统一写成公开入口从两项可信持久化输入解析 `Option<RepoId>`，已有身份时要求解密所得身份匹配该值。只有两项均确实缺失才允许采用或生成，并明确读取或解析失败如何返回。[库入口](~/gitclone/Deve-Notebook-p4a/apps/deve/src/root_file.rs:160) · [B5 §B.2](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:300)
- **SHOULD_FIX** — [2-p4.md:92](~/gitclone/Deve-Notebook/docs/work/2-p4.md:92)、[2-p4.md:100](~/gitclone/Deve-Notebook/docs/work/2-p4.md:100) — **反例**：受信的私有目录中有一份 `0644` 的加密备份 `Root.age`。— **机制**：“every other check” 可读成继承紧接着的设备密钥 `0600`、UID 和 ACL 要求。候选的恢复读取路径检查安全打开及普通文件类型，随后验证密文和可信身份。— **影响**：两种实现会对同一份有效备份给出不同结果。— **最小修复**：在恢复源条款直接列出适用的文件、目录和权限检查，明确设备私钥的权限检查是否适用于加密备份。[恢复读取路径](~/gitclone/Deve-Notebook-p4a/apps/deve/src/root_file.rs:334)
- **SHOULD_FIX** — [2-p4.md:103](~/gitclone/Deve-Notebook/docs/work/2-p4.md:103)、[2-p4.md:105](~/gitclone/Deve-Notebook/docs/work/2-p4.md:105) — **反例**：`0600` 文件的 ACL 有一条指向文件所有者本人、权限非零的命名用户条目，mask 为零。— **机制**：r5 字面要求拒绝任意命名用户条目，但总则限定其他主体，候选也明确接受这个用例。— **影响**：按字面实现会拒绝候选允许的文件。— **最小修复**：写明非零的命名用户条目在其 UID 不同于所有者时拒绝，零 mask 规则继续适用于其他主体，并明确非零文件所属组条目的处理。[候选 ACL 断言](~/gitclone/Deve-Notebook-p4a/apps/deve/src/acl.rs:225) · [Linux `acl(5)` 访问检查](https://man7.org/linux/man-pages/man5/acl.5.html#ACCESS_CHECK_ALGORITHM)

### NICE_TO_HAVE

- **NICE_TO_HAVE** — [2-p4.md:311](~/gitclone/Deve-Notebook/docs/work/2-p4.md:311) — **反例**：只读日志头部找不到退出状态，测试总数也须从正文汇总。— **机制**：记录把头部、测试输出和尾部统称为 header。— **影响**：复核者按指引会找错位置。— **最小修复**：标明输入及开始时间在头部，测试结果在正文，退出状态在尾部。[日志头部](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/linux-0d9338ab5.log:1) · [退出状态](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/linux-0d9338ab5.log:436)

### 已核实

- bundle 的 r5、r4、差异和上轮审阅与指定 Git 对象逐字节一致，D47、Q5/Q8、P4 和 B5 摘录与仓库正文相符。状态行已改为 `draft r5`。D47 的每 OS 用户一把锁和多用户派生超出 768 MB 目标的表述一致。[状态行](~/gitclone/Deve-Notebook/docs/work/2-p4.md:3) · [D47 限制](~/gitclone/Deve-Notebook/docs/work/2-p4.md:161)
- 上轮身份 blocker 的核心行为已修复。仅有 descriptor 时，缺根文件拒绝且未生成，另一身份的有效根文件也被拒绝。pin 与 descriptor 冲突会先于打开根文件被拒绝。对应测试均显示 `ok`。[Linux 身份用例](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/linux-0d9338ab5.log:349)
- 拒绝 `..` 组件本身成立。本机只读探针中，`O_NOFOLLOW` 拒绝 `/tmp`，却允许 `/tmp/..` 打开 `/private`。`../backup/Root.age` 这类合法的系统路径会被 Deve 拒绝，可改用指向所需目录且不含 `..` 的路径。`root..age` 中的点属于普通文件名。Linux 日志中两个 `..` 拒绝用例均通过。[Linux 路径解析]​​(https://man7.org/linux/man-pages/man7/path_resolution.7.html) · [Rust `Path::components`](https://doc.rust-lang.org/std/path/struct.Path.html#method.components) · [Linux 路径用例](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/linux-0d9338ab5.log:343)
- 上轮两项 Linux 证据要求均已满足。两份日志逐字节一致，均为 16,280 字节。头部记录完整 SHA、归档命令、镜像标签和 ID、运行命令及 UTC 开始时间。现存 `linux-src` 的 795 个条目与该 SHA 的 `git archive` 逐项相符，无额外条目。测试合计 `42 + 6 + 11 + 1 = 60`，零失败、零忽略，退出状态为 `0`。ACL 用例确实调用 `fsetxattr`，断言另一 UID 有原始读权限、mask 为零、文件模式仍为 `0600`，并断言应用拒绝。这里的原始读权限和零 mask 是写入测试夹具的值。[Linux 运行记录](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/linux-0d9338ab5.log:1) · [ACL 用例结果](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/linux-0d9338ab5.log:412) · [ACL 夹具和断言](~/gitclone/Deve-Notebook-p4a/apps/deve/tests/device.rs:193) · [Git `archive`](https://git-scm.com/docs/git-archive)

### 未核实

- **NEEDS_VERIFICATION** — [2-p4.md:305](~/gitclone/Deve-Notebook/docs/work/2-p4.md:305) — 本轮未重跑容器，也未独立证明历史容器实际挂载的源目录和使用的镜像 ID。恢复源丢失反例由规格和指定 SHA 的调用顺序推导，未执行删除或故障注入。未覆盖 workspace 门禁、跨 UID 实测、P6 联合峰值、P7 路径布局及完整代码评审。候选源码可读，仅用于核对规格和日志。全程只读。