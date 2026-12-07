**P2c-1 的可信回放已接入原工作树。全量验收卡在一条 P2b 旧断言，尚不能签收。**

[旧测试](/Users/develata/gitclone/Deve-Notebook-p2c/crates/deve-ledger/tests/reachability/mod.rs:605) 要求 `kernel_replay == 1`，而 r5 要求同一加载的普通回放计数为 `0`。`cargo test --locked --workspace` 和全量 `store,testkit` 测试均因此退出 `101`，各只有这一项失败。其余指定命令均退出 `0`，被提前停止的后续测试目标也已补跑通过。按交接的修改范围保留了旧断言，待授权把它更新为 `kernel_replay == 0` 和 `trusted_replay == 1`。

- **加载路径**使用 crate-private `parse_admitted(&[u8]) -> Result<AdmittedRow, Error>`，经原版本分派解析文法并计算 `OpId`，再调用 `apply_admitted`。`IndexedReplayPast` 在加载事务内复用 P2b 的 R 查询。内核物化失败映射为 `StoreCorrupt("text replay")` 或 `StoreCorrupt("tree replay")`，缺少 R 行保留 `StoreCorrupt("reach_R_op")`。
- **四个入口**的可信回放增量与预期行数一致。打开为 `2/2`，失败 trial 恢复、读取和 `judge` 均为 `1/1`。四处的普通回放、静态谓词、内核判定、过去遍历、阶段重跑和历史访问计数均为零。
- **D、E、F 与负对照**均已验证。Ledger 的 release 过滤逐名匹配 `--list`，16 项全部通过，包含 E 组 11 项、四个加载入口和点号行测试。CRDT 的 release 过滤 53 项全部通过。D、E、F 的临时改动都触发了预期失败，恢复后的 SHA-256 与修改前一致。
- **Release 测量**覆盖文本和树各 1,000、10,000、100,000 行。10 万行的可信加载中位数为文本 **556.9 ms**、树 **604.9 ms**，普通路径分别为 **588.7 ms**、**624.8 ms**。原始 C2 的位置 0 用例也已复现，两档 Undo 分别重建回放 **160,679** 和 **170,679** 条事件。

[完整实施记录、逐项测试与分相测量](/Users/develata/Documents/Codex/2026-12-08-p2c-1-evidence/P2c-1-handoff.md) · [每条验收命令的原始输出和退出码](/Users/develata/Documents/Codex/2026-12-08-p2c-1-evidence/acceptance.log)

HEAD 仍为 `665637c5a`，变更留在 `p2c-loads` 工作树。合并前的跨模型审查仍待完成。