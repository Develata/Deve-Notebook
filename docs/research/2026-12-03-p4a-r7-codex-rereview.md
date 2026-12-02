**BLOCK**。r7 的目录身份检查封住了 r6 的同挂载反例，但同一个 ext4 `casefold` 目录经 `bindfs` 暴露后，仍能让恢复流程删除唯一备份。**缺少真实 `casefold` 回归本身是 SHOULD_FIX。** 本轮的 BLOCKER 来自下面可导致数据丢失的反例。

### BLOCKER

- **BLOCKER** — [2-p4.md:100](~/gitclone/Deve-Notebook/docs/work/2-p4.md:100)、[2-p4.md:58](~/gitclone/Deve-Notebook/docs/work/2-p4.md:58) — **反例与机制**：目标是原生 ext4 `casefold` 目录 `/state` 下尚不存在的 `root.age`。唯一有效备份实际存为 `/state/.root.age.0123456789abcdef.tmp`，恢复源经 `bindfs` 镜像 `/view` 传入，文件名在 `t` 与 `mp` 之间插入 U+200B。FUSE 报告自己的 `st_dev`，两个目录身份因此不同。`bindfs` 把文件查找交给底层 ext4，U+200B 被忽略，源仍打开同一个目录项。ASCII 保留名检查放行，§A.2 随后按实际存储的 ASCII 名删除它。— **影响**：若进程在清理后、发布前被杀，或新文件写入失败，唯一备份和最终文件都不存在。相同的跨视图路径也能把源指向锁名或最终名，临时名分支已经足以造成数据丢失。— **最小修复**：保留目录身份检查，但只在源和目标的目录身份能可靠反映底层目录时据此放行。对 `bindfs` 等无法证明底层目录分离的视图，在取发布锁前拒绝。补一例跨视图回归，断言原目录项及源字节保留，目标文件和发布锁均未创建。此反例由规范和上游实现推导，本轮未挂载实跑。[bindfs 查找实现](https://github.com/mpartel/bindfs/blob/master/src/bindfs.c#L703-L726) · [Linux FUSE 的 `st_dev`](https://github.com/torvalds/linux/blob/master/fs/fuse/dir.c#L1305-L1312) · [ext4 查找规则](https://docs.kernel.org/admin-guide/ext4.html#case-insensitive-file-name-lookups) · [Linux Unicode 归一化](https://github.com/torvalds/linux/blob/master/fs/unicode/mkutf8data.c#L1765-L1773) · [Unicode 字符属性](https://www.unicode.org/Public/12.1.0/ucd/DerivedCoreProperties.txt)

### SHOULD_FIX

- **SHOULD_FIX** — [2-p4.md:327](~/gitclone/Deve-Notebook/docs/work/2-p4.md:327) — **反例与机制**：从 `b017d09a5` 的实现记录查 `9c29ef7f1`，只能找到 r6 和更早的条目。r7 正文也没有记录 `casefold` 挂载失败。— **影响**：只读主分支时，无法把 71 项结果绑定到 r7，也无法查明真实 `casefold` 的覆盖缺口。— **最小修复**：加入 r7 完整 SHA、归档和运行命令、镜像及完整 ID、平台和 UID、UTC 开始时间、日志路径及 17,309 字节，以及 `71 passed / 0 failed / 0 ignored / exit 0`。列明目录重叠、保留名、ACL 字节夹具和真实 xattr 用例，并记录普通 ext4 挂载成功、`casefold` 因缺 `CONFIG_UNICODE` 未运行。[Linux 日志头](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/linux-9c29ef7f1.log:1) · [挂载失败日志](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/r7-casefold.log:48)
- **SHOULD_FIX** — [2-p4.md:208](~/gitclone/Deve-Notebook/docs/work/2-p4.md:208)、[r7 探针](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/r7-casefold.sh:22) — **反例与机制**：即使换到支持 `CONFIG_UNICODE` 的内核，现有脚本也只验证两种拼写能访问同一个文件，未调用恢复入口。— **影响**：探针通过仍无法验证恢复拒绝及其副作用。— **最小修复**：在真实 `casefold` 目录确认两种拼写指向同一文件，再用有效加密备份调用恢复入口，断言拒绝、源字节及 inode 保留、目标和发布锁均未创建。[内核挂载条件](https://github.com/torvalds/linux/blob/master/fs/ext4/super.c#L3523-L3527)
- **SHOULD_FIX** — [2-p4.md:103](~/gitclone/Deve-Notebook/docs/work/2-p4.md:103)、[2-p4.md:209](~/gitclone/Deve-Notebook/docs/work/2-p4.md:209) — **反例与机制**：恢复到 `root.age` 时，另一目录的 `.other.age.lock` 符合正文写出的 `.<name>.lock` 形式，但候选实现只匹配当前目标 `root.age` 的前缀，验收例也只覆盖该前缀。— **影响**：按正文和按候选行为会得到不同结果。— **最小修复**：明确 `<name>` 的绑定范围。按正文当前的全局保留形式，补一条不同目标名前缀也拒绝的验收例，并使实现与之吻合。[候选检查](~/gitclone/Deve-Notebook-p4a/apps/deve/src/key_file.rs:157)
- **SHOULD_FIX** — [2-p4.md:97](~/gitclone/Deve-Notebook/docs/work/2-p4.md:97)、[2-p4.md:146](~/gitclone/Deve-Notebook/docs/work/2-p4.md:146) — **反例与机制**：8,193 字节输入要求读取第 8,193 字节才能判超限，但 §A.4 正文仍写最多读取 8 KiB。§A.3 和错误表已给出正确边界。— **影响**：作为通用读取契约的 §A.4 有两种字面读法。— **最小修复**：将 §A.4 首句统一为解析前最多读取 8,193 字节，最多接受 8,192 字节。

### NICE_TO_HAVE

- **NICE_TO_HAVE** — [2-p4.md:102](~/gitclone/Deve-Notebook/docs/work/2-p4.md:102) — **反例与机制**：用户可能已把普通 `backup.age` 放在待恢复目录，同目录拒绝会要求先移走备份。— **影响**：“costs nothing”掩盖了一步实际操作。— **最小修复**：改为说明遇到同目录拒绝时，从独立备份目录重试。

### 已核实

- 本地 `main` 的 HEAD 是 `b017d09a5`。评审包的 r7、r6、差异和上轮评审与 Git 对象逐字节一致。
- r6 的四项要求中，`09911a10b` 记录已补齐，共 **67 通过、0 失败、0 忽略、退出 0**。`init` 的调用方读取、解析和错误传播责任已明确，库负责预期身份、冲突和根文件检查。恢复源的父目录末段、`UnsafePath` 和加密备份权限豁免已写清，剩余文字问题是 §A.4 的读取上限。Linux ACL 四项独立拒绝及命名所有者例外已写清。D47 与 Q5、§A.4 一致，按 OS 用户串行，多用户同时派生超出 768 MB 目标。[r6 日志](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/linux-09911a10b.log:1) · [D47](~/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:55) · [Linux ACL 模式位实现](https://github.com/torvalds/linux/blob/master/fs/posix_acl.c#L306-L325)
- `08-linux-9c29ef7f1.log` 与现场日志逐字节一致。现存归档目录的 797 个条目与该 SHA 的归档一致。日志头记录完整 SHA、归档和运行命令、镜像 ID、平台、UID 0 和 UTC 开始时间。正文为 `52 + 0 + 6 + 11 + 1 + 1 = 71`，零失败、零忽略，尾部退出状态为 `0`。同目录及祖先别名、异目录锁名及临时名均有通过记录。ACL 字节夹具覆盖各条目的独立判定，真实 xattr 用例覆盖零 mask 下的非所有者命名用户条目。[日志头](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/linux-9c29ef7f1.log:1) · [恢复用例](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/linux-9c29ef7f1.log:357) · [真实 xattr](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/linux-9c29ef7f1.log:423) · [退出状态](~/gitclone/Deve-Notebook-p4a/target/p4a-evidence/linux-9c29ef7f1.log:447)

**未验证**：没有重跑 Linux、workspace gates、真实 `casefold` 或跨挂载反例。候选工作树可读，本轮仅核对相关接口、清理顺序和测试断言。未修改任何文件。