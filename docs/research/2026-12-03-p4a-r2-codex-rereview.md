**BLOCK。** `f6dc52cdc` 的 P4 §A r2 仍有五处签核阻塞。恢复入口的可信 `RepoId` 校验和载荷大端编码已经明确，但发布、`init` 重试、整机解锁互斥和设备私钥写入时机仍有反例。`2d3da9adf` 已实现其中几项保护，HEAD 规格需要同步写明。

### BLOCKER

1. **BLOCKER** — [2-p4.md:38](~/gitclone/Deve-Notebook/docs/work/2-p4.md:38) — `root.age` 的创建者持有 `.root.age.lock`，暂停在创建 `.root.age.0123456789abcdef.tmp` 后。此时 `root` 的创建者持有另一把锁，其 `.<final>.*.tmp` 清理规则会匹配前一个进程的临时文件 — 活跃创建者随后无法按路径发布，r1 的 B1 在跨目标时仍成立 — 清理只匹配完整目标名、恰好 16 位小写十六进制和 `.tmp` 后缀，并保留锁名与临时名的命名空间，禁止把它们用作合法目标名。分支已实现精确清理，规格仍写通配符。[实现中的匹配规则](~/gitclone/Deve-Notebook-p4a/apps/deve/src/key_file.rs:200) · [Linux `link(2)`](https://man7.org/linux/man-pages/man2/link.2.html)

2. **BLOCKER** — [2-p4.md:38](~/gitclone/Deve-Notebook/docs/work/2-p4.md:38)、[2-p4.md:138](~/gitclone/Deve-Notebook/docs/work/2-p4.md:138)、[2.md:396](~/gitclone/Deve-Notebook/docs/work/2.md:396) — 首次 `init` 发布根文件后、持久化首个 pin 前被杀。重试进入 §A.2 的已有根文件分支，却被要求走 §A.5，提供尚未保存的可信 `RepoId`，并与本次输入的种子和 nonce 比较 — 合法的初始化中间状态无法重试，两个并发 `init` 也缺少让后到者采用胜者身份的规则 — 为 `init` 写明单独的已有文件分支。持发布锁复用可信本地初始化位置中的根文件，解密并校验已有的公开材料，再继续初始化。外部备份恢复继续要求可信 pin。补一个“根文件已发布、pin 尚未持久化”的重试用例。

3. **BLOCKER** — [2-p4.md:122](~/gitclone/Deve-Notebook/docs/work/2-p4.md:122)、[2.md:95](~/gitclone/Deve-Notebook/docs/work/2.md:95) — 同一台主机上，两个 UID 各自在私有状态根取得 `unlock.lock`，都能进入 `logN=18` 的派生 — 每 UID 互斥无法兑现 Q5 所述的整机内存约束，现有双仓库测试也无法区分二者 — 让共享 768 MB 预算的 Deve 入口使用同一个稳定锁对象，并验证跨 UID 互斥。若部署只允许一个派生 UID，应由 owner 确认并写成可执行的限制。[Linux `flock(2)`](https://man7.org/linux/man-pages/man2/flock.2.html)

4. **BLOCKER** — [2-p4.md:66](~/gitclone/Deve-Notebook/docs/work/2-p4.md:66)、[2-p4.md:40](~/gitclone/Deve-Notebook/docs/work/2-p4.md:40) — macOS 私有目录可带允许另一主体搜索目录并继承读取权限的 ACL。r2 要求在**读取前**检查，仍允许实现先把私钥写进继承了授权的临时文件，再在读回时拒绝 — 拒绝发布时，私钥字节已经可能被读到，r1 的 B5 只关闭了读取一侧 — 明确在创建临时文件前检查目录，并在写入任何私钥字节前检查临时文件描述符的类型、UID、模式和 ACL。打开已有文件时继续检查。分支已有临时文件写前检查。[分支写入顺序](~/gitclone/Deve-Notebook-p4a/apps/deve/src/device.rs:89) · [Apple ACL 继承规则](https://developer.apple.com/library/archive/documentation/FileManagement/Conceptual/FileSystemProgrammingGuide/FileSystemDetails/FileSystemDetails.html)

5. **BLOCKER** — [2-p4.md:38](~/gitclone/Deve-Notebook/docs/work/2-p4.md:38)、[2-p4.md:43](~/gitclone/Deve-Notebook/docs/work/2-p4.md:43)、[2.md:397](~/gitclone/Deve-Notebook/docs/work/2.md:397) — A 在 `link` 成功后、目录 `fsync` 前被杀。B 看见最终名，清理临时名后可按第 2 步直接返回成功。随后掉电时，最终目录项仍可能丢失 — 调用方可能已经继续提交引用该密钥的状态，违反 P4 的发布持久性要求 — 已有目标分支也必须在清理完成后、返回成功前对目录执行 `fsync`，失败则返回错误。分支已经这样做。[分支重试路径](~/gitclone/Deve-Notebook-p4a/apps/deve/src/key_file.rs:139) · [Linux `fsync(2)`](https://man7.org/linux/man-pages/man2/fsync.2.html)

### SHOULD_FIX

- **SHOULD_FIX** — [2-p4.md:63](~/gitclone/Deve-Notebook/docs/work/2-p4.md:63) — 如果设备目录路径的中间分量可被另一个主体改指向，两次打开可能选中两个同 UID、权限均合格的目录。后续操作各自绑定描述符，仍可能生成两把设备密钥 — r1 的打开后路径漂移已解决，首次路径解析仍缺少信任前提 — 要求调用方控制解析所经的祖先目录，或从可信状态根描述符逐级打开。验收明确区分目录链接、文件链接和 FIFO。[Linux `open(2)` 对 `O_NOFOLLOW` 的定义](https://man7.org/linux/man-pages/man2/open.2.html)
- **SHOULD_FIX** — [2-p4.md:92](~/gitclone/Deve-Notebook/docs/work/2-p4.md:92)、[2-p4.md:98](~/gitclone/Deve-Notebook/docs/work/2-p4.md:98) — 8,193 字节输入在解析前被拒绝，认证成功的 4,097 字节明文也超限，但错误表未定义这两类结果。能通过通用头解析、随后因 scrypt 参数格式错误被拒的输入，也可能被归到“口令错误或 stanza 损坏” — 不同实现会对同一输入给出不同的错误类别 — 明确密文和明文的超限分类、`cap + 1` 判定、scrypt 结构错误的归属，并将放宽选项提示限于默认上限遇到 `logN=18` 的情形。[age 0.12.1 的 scrypt 校验顺序](https://raw.githubusercontent.com/str4d/rage/v0.12.1/age/src/native/scrypt.rs)
- **SHOULD_FIX** — [2-p4.md:199](~/gitclone/Deve-Notebook/docs/work/2-p4.md:199)、[2-p4.md:231](~/gitclone/Deve-Notebook/docs/work/2-p4.md:231) — 同一记录一处称 Linux arm64 跑过并覆盖 ACL 路径，另一处称 Linux ACL 和 `flock` 未运行 — 读者无法判断具体 SHA 和平台上的验收状态 — 用一条带 SHA、平台及日志位置的记录注明谁运行、谁查阅、哪些场景仍待验证。

### NICE_TO_HAVE

- **NICE_TO_HAVE** — [2-p4.md:50](~/gitclone/Deve-Notebook/docs/work/2-p4.md:50)、[2-p4.md:159](~/gitclone/Deve-Notebook/docs/work/2-p4.md:159) — 实现已有 `link` 前后 `SIGKILL` 和 `finish()` 故障注入测试，规格验收只明确要求 `link` 后被杀，遗漏了 `finish()` 失败的发布断言 — 后续实现可以遗漏这两个边界而仍满足验收清单 — 把 `link` 前被杀后清理、`finish()` 失败时最终名不存在列入 §A.6。[进程测试](~/gitclone/Deve-Notebook-p4a/apps/deve/src/key_file.rs:429) · [写入故障测试](~/gitclone/Deve-Notebook-p4a/apps/deve/src/root_file.rs:591) · [age 0.12.1 的 `finish()`](https://raw.githubusercontent.com/str4d/rage/v0.12.1/age/src/primitives/stream.rs)

### 已核实

- bundle 01–07 与指定提交、差异及契约摘录逐项一致。实际审阅基线是 `f6dc52cdc`，r1 是 `7f06dcc92`。两个工作树均可读取，审阅前后均无工作区改动。
- r1 的 B2 对**外部恢复**已关闭。有效错卡会因可信 pin 不匹配被拒，已有目标也必须用目标口令打开到相同的种子、nonce 和 `RepoId`。B4 已关闭。用 OpenSSL 独立派生公钥并重建载荷，结果与分支的 105 字节夹具逐字节相同，版本字节为 `00 01`，SHA-256 为 `ef626b6f9428e00e4d6fbcc041540b735b92558103e0d92ec3623b488a7056fe`。[B5 的 pin 契约](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:300) · [RFC 8032 §5.1.5](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.5)
- r1 余下修订已见于正文或验收：解析前的密文上限、末块认证及 EOF、发布前 `finish()` 与解密回读、独立检查 PKCS#8 写出版本、写入拒绝空口令、互操作记录只留比较结果、OS 随机源、可失败签名和未预哈希的 1 MiB B5 body。根种子或 nonce 取熵失败时，分支生成入口会返回错误。`cargo tree` 的验收也已包含 `normal,build`。[根材料生成入口](~/gitclone/Deve-Notebook-p4a/apps/deve/src/root_payload.rs:40) · [RFC 8410 §10.3](https://www.rfc-editor.org/rfc/rfc8410.html#section-10.3) · [Go age 1.3.2 口令接口](https://github.com/FiloSottile/age/blob/v1.3.2/scrypt.go#L113-L121) · [Cargo 依赖边类型](https://doc.rust-lang.org/cargo/commands/cargo-tree.html#tree-options)
- 实际用 Go `age` 1.3.2 在内存中解开了提交中的公开夹具。头部 `logN=18`，退出状态为 `0`，结果与独立复算过的载荷相同。

### 未核实

- **NEEDS_VERIFICATION** — [2-p4.md:198](~/gitclone/Deve-Notebook/docs/work/2-p4.md:198) — 本轮读取了相关实现与测试，未重跑 Cargo 门禁、回退测试、真实进程竞争、ACL、掉电恢复、Rust 双上限或 Rust → Go 测试。历史 PASS、测试数、依赖统计和 RSS 仍需对应 SHA 的运行记录。当前只读验证确认了公开夹具可被 Go 解密，尚未复现它的生成过程或 Rust 的读取结果。
- 审阅限于 r2 改动及其触及的 Q5、Q8、P4、B5 契约。实现分支仅用于核对规格与记录，未做代码评审，未覆盖 `init` 的账本步骤、P7 的交互和路径布局，以及 host 与 unlock 的联合 RSS。