第 **1、3–8 项已完成**。第 **2 项**的三条入口均正确拒绝旧库，但严格字节验收仍失败。redb 5.0.0 在关闭被拒绝的句柄时会写入分配器状态，超出了 S1 §1 允许改写的文件头范围。

## 逐项结果

| 项 | 改动与验证 |
|---|---|
| 1 | 用 `Store::deliver` 准入唯一一条 genesis grant，构造没有请求记录或 claim 的账本。测试确认 `identity_empty()` 为 false，create 返回 `InitLedgerNotEmpty` 且零签名、零发送，另一条 genesis 的原始重发也被拒绝，账本和请求状态保持原样。[initialization.rs:213](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/identity_tests/initialization.rs:213) |
| 2 | 按 P2b 的测试方法，在 redb 事务中删除七张 `reach_*` 表，生成公开种子夹具。带记录 create、无记录 create 和 adopt 均返回 `StoreCorrupt("reach_L_op")`。三条路径的文件长度均为 73,728 字节，文件头以外的首个差异均在偏移 16,386。测试仅豁免前 320 字节，严格断言保留。[夹具说明](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/tests/fixtures/README.md:26) · [initialization.rs:252](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/identity_tests/initialization.rs:252) |
| 3 | 终局拒绝和 `RequestConflict` 在展示纸卡前返回。扩展测试确认两种情况都零展示、零签名、零发送，原有首次发送前展示测试也通过。[init.rs:499](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/init.rs:499) · [initialization.rs:900](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/identity_tests/initialization.rs:900) |
| 4 | 已验证记录遇到 `Waiting` 时返回 `InitError::Settlement`。状态查询只提供等待状态，因此此路径携带空的 `missing` 列表。测试用真实等待 claim 覆盖该分支，并核对冻结记录和零发送。[init.rs:507](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/init.rs:507) · [initialization.rs:960](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/identity_tests/initialization.rs:960) |
| 5 | 原子撤销复用批次的已检查操作体，先算完整请求大小，再签名。扩展超限测试确认仍返回准确的 `RevocationTooLarge`，且零签名、零发送。[entries.rs:211](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/entries.rs:211) · [entries 测试:80](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/identity_tests/entries.rs:80) |
| 6 | `DeviceKey::open` 与 `open_or_create` 共用私有目录检查及错误映射。扩展覆盖目录软链接、密钥文件软链接和非法路径后缀，设备测试全部通过。[device.rs:78](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/device.rs:78) · [device 测试:254](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/tests/device.rs:254) |
| 7 | 新增两条批次测试，分别覆盖其他 repo、instance 或 creating key，以及第二批的 `start` 与前一批已提交尾部不符。均断言 `JournalCorrupt`、零签名、零发送。[entries 测试:254](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/identity_tests/entries.rs:254) · [entries 测试:295](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/identity_tests/entries.rs:295) |
| 8 | 恢复指南按原有章节、步骤、表格和核验清单译为英文。[identity-recovery.md](/Users/develata/gitclone/Deve-Notebook-p4b/docs/guide/identity-recovery.md) |

## 变异测试

每次单独执行 `cargo test --locked -p deve --lib "$TEST" -- --exact`。六次均退出 `101`，每次都是指定测试 `0 passed; 1 failed`。

| 项 | 临时变异 | `TEST` |
|---|---|---|
| 1 | 移除 `Tab::Ops`，空账本断言失败 | `identity_tests::initialization::synced_genesis_alone_refuses_init_and_raw_resend` |
| 3 | 分别恢复终局拒绝和冲突分支的展示调用，两次均观测到一次多余调用 | `identity_tests::initialization::terminal_refusal_keeps_the_frozen_request_and_replacement_keys_are_refused` |
| 5 | 恢复先签名后验大小，观测到两次多余签名 | `identity_tests::entries::atomic_size_no_send_and_revoke_by_grant` |
| 7a | 跳过 repo 比对，错误记录未返回 `JournalCorrupt` | `identity_tests::entries::batch_rejects_another_repo_instance_or_creating_key` |
| 7b | 跳过 `batch.start != tail`，错误批次未返回 `JournalCorrupt` | `identity_tests::entries::batch_rejects_start_outside_the_recorded_tail` |

各文件恢复后的 SHA-256 与变异前逐次一致。

```text
identity.rs  90db100c19549b12fcd42f7f3bbe8a0860f0256d25d0d4c45509f4e880dade2c
init.rs      bcbbc5a409cc85ae216ef8ab2b01c8d314c77b5976d547556ec12b079ab2337e
entries.rs   4f330afdf0796345280a0131ab55972794398e3ed7bd164252c8e0f96c7634cf
batch.rs     5f278092124817a93279086d28231e2327d743f197896beb7b0350601b0deca8
```

## 验收输出

```text
$ cargo fmt --all --check
exit=0

$ cargo clippy --locked --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 4.22s
exit=0

$ cargo test --locked -p deve -- --include-ignored
running 84 tests
test identity_tests::initialization::pre_p2b_store_is_refused_without_writes_beyond_the_redb_header ... FAILED
test result: FAILED. 83 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 72.73s
exit=101

$ cargo test --locked -p deve-ledger --features store,testkit -- --include-ignored
test result: ok. 20 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 266.28s
test result: ok. 109 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 745.28s
exit=0
```

账本命令合计 **236 通过、0 失败、0 忽略**。`deve` 提前退出后补跑了剩余目标，**19 个集成测试和 1 个文档测试全部通过**，两个补跑命令均退出 `0`。[deve 完整日志](/var/folders/hp/f92qcyq13vl60r97clcqkv8w0000gn/T/tmp.8MPbKQGD7H/acceptance-deve.log) · [账本完整日志](/var/folders/hp/f92qcyq13vl60r97clcqkv8w0000gn/T/tmp.8MPbKQGD7H/acceptance-ledger.log)

改动留在 `p4b-identity` 的工作树，`HEAD` 仍为 `4329f3986`，`Cargo.lock` 的 SHA-256 与 `HEAD` 一致。生产路径沿用原有编码。

**第 2 项需要裁定。** 直接调用 `Store::open` 也复现了文件头之外的 5,375 字节变化，redb 的关闭路径会提交分配器状态。你希望保留严格字节要求并授权另行修正 store 打开路径，还是允许验收把 redb 的分配器维护列为例外？ [redb 关闭路径](/Users/develata/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/redb-5.0.0/src/db.rs:2131)