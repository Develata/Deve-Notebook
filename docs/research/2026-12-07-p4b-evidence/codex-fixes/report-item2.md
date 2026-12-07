P4b 第 2 项已完成。三项验收均通过，`deve` 共 **104 个测试通过，0 个失败**。临时写入 `ops` 表后，新测试在逐行比较处失败。恢复源码后，SHA-256 与变异前一致，单测复跑通过。

## 改动

- 测试改名为 `pre_p2b_store_is_refused_and_left_logically_untouched`。带记录的 create、不带记录的 create、adopt 三条路径分别在拒绝前后比较文件集合、表名、键值类型和每行字节，并明确断言没有 `reach_*` 表。三次均检查 `StoreCorrupt("reach_L_op")`、零签名和零发送，带记录时还逐字节核对冻结的 `init.request`。 [initialization.rs:318](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/identity_tests/initialization.rs:318)
- 快照将 `ledger.redb` 复制到临时目录，再通过 redb `open_read_only` 打开副本。`list_tables()` 枚举表名，普通表以 `TableDefinition::<&[u8], &[u8]>` 打开，由 redb 校验两端类型，再用 `iter()` 读取原始键值。发现 multimap 即失败，辅助文件继续按字节比较。注释引用了 redb 5.0.0 的 `page_manager.rs:1479` 和 `db.rs:2170`，分别对应打开时重写文件头和关闭时提交分配器状态。 [快照助手](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/identity_tests/initialization.rs:267) · [测试注释](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/identity_tests/initialization.rs:334) · [S1 §1 勘误](/Users/develata/gitclone/Deve-Notebook-p4b/docs/work/2-s1.md:668)
- `deve` 的开发依赖新增一行 `redb.workspace = true`。实际 `git diff Cargo.lock` 如下，唯一变化是 `deve → redb`，版本仍锁定为 `5.0.0`。 [Cargo.toml:35](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/Cargo.toml:35)

```diff
diff --git a/Cargo.lock b/Cargo.lock
index 7d685755d..2df24a918 100644
--- a/Cargo.lock
+++ b/Cargo.lock
@@ -435,6 +435,7 @@ dependencies = [
  "errno",
  "getrandom 0.2.17",
  "libc",
+ "redb",
  "sha2 0.10.9",
  "tempfile",
  "thiserror 2.0.21",
```

## 验收输出

`cargo fmt --all --check` 无输出，退出码 `0`。

`cargo clippy --locked --workspace --all-targets -- -D warnings`

```text
    Checking deve v0.0.0 (/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.87s
Exit code: 0
```

`cargo test --locked -p deve -- --include-ignored` 的各测试目标汇总如下。 [完整测试输出](/tmp/deve-p4b-review.dN7Ub4dU/test.log)

```text
test identity_tests::initialization::pre_p2b_store_is_refused_and_left_logically_untouched ... ok
test result: ok. 84 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 31.46s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.08s
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.06s
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.04s
Exit code: 0
```

## 变异验证

在带记录的 create 分支中，临时加入 `#[cfg(test)]` 写入，在打开旧账本并触发拒绝前向已有的 `ops` 表提交 `p4b-mutation → unexpected`。拒绝错误断言通过，随后快照比较捕获了新增行。 [临时补丁](/tmp/deve-p4b-review.dN7Ub4dU/init.rs.mutation.diff) · [变异完整输出](/tmp/deve-p4b-review.dN7Ub4dU/mutation-transcript.log)

```text
assertion `left == right` failed: create with record: table ops changed
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 83 filtered out; finished in 0.64s
Mutation test exit code: 101
```

`apps/deve/src/init.rs` 变异前和恢复后的 SHA-256 均为 `bcbbc5a409cc85ae216ef8ab2b01c8d314c77b5976d547556ec12b079ab2337e`。恢复后复跑为 `1 passed; 0 failed`，退出码 `0`。已核对原有未提交改动和夹具，最终增量仅涉及目标测试及助手、开发依赖和锁文件。 [恢复后复跑输出](/tmp/deve-p4b-review.dN7Ub4dU/restored.log)