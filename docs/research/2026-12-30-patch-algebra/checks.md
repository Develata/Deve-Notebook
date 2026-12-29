# 复算、反例和证明债

[研究入口](README.md) · [部分补丁](patches.md) · [版本路径](paths.md) · [观察等价](observations.md)

状态为 `plausible_but_unaccepted`。本地研究基线 `a6ffa43a3e59a2f3763efec74efcd1b336d32233`。研究中的符号不改变项目版本和操作格式。

## 如何复算

在本目录运行。所用 Python 3.13.18 与 Lean 4.35.0（提交 `eb6cafb7290e`）。Python 只用标准库。三个 Lean 文件彼此独立，只导入 Std，无需建立 Lake 项目或修改仓库工具链。下列命令假设 PATH 中的 Lean 已选定上述版本。

```sh
python3 -B check.py
lean -DwarningAsError=true Boundary.lean
lean -DwarningAsError=true Clauses.lean
lean -DwarningAsError=true Witness.lean
```

### Lean 检查了哪一步

| 文件 | 精确范围 | 未形式化 |
|---|---|---|
| [Boundary.lean](Boundary.lean) | `cut`、`cancel`、`realizeSingle`、`responseScoped`、`probes` | 合法拓扑序的生成、事件授权、接入真实投影 |
| [Clauses.lean](Clauses.lean) | `maximum`、`recoverAllowed`、`containsClause`、`recoverClauses`、`canonical` | 初始规则集的提取、常假分支的构造、字符次序 |
| [Witness.lean](Witness.lean) | `extend`、`liftView`、`smallTests`、`selectHeads`、`showsHeads`、`smallFrontiers` | 将一般编辑器映射为固定开关模型，从二元观察重建完整词，以及真实 DAG 上的模型假设 |

三个文件均通过，警告视作错误。逐声明 `#print axioms` 的并集为 `propext`、`Quot.sound`、`Classical.choice`，最后一项只出现在 Clauses 的经典反证及其依赖中。没有未完成证明、自定义公理或跳过内核的判定。这里只对上述独立文件负责。

**阅读提示。** `List.foldr_append` 精确表达“反向走完后缀，再处理前缀”。`List.recOn` 在空表直接传递边界相等，加入一条控制时由 `stepScoped` 保证只读取旧名字。`Clauses` 中的 `containsClause` 用经典反证。若某集合不包含任何保留子句，则从允许区中去掉它，剩余部分仍能命中所有子句，与它声称命中每个成功查询矛盾。`Witness` 中 `List.Subset` 忽略顺序和重复，列表拼接代表并集，重复计入长度只会使上界宽松。无需假设查询者已知哪个字符会造成差异。

### Python 完整输出

[check.py](check.py) 在内存中穷举，无随机种子、输入文件或网络请求。不允许关闭断言。

```text
antichain models = 16988
both zero = 1972
composite pairs = 24649
control cuts = 153581
control graphs = 33868
direct evaluations = 2872867
distances = 73787
distinct gates = 3121
distinct templates = 2628
distinguishing probes = 9
equal nonzero = 4451
frontier pairs = 17840
frozen views = 1719936
gate pairs = 2857709
padding = 13208
posets = 408
raw equal = 495
raw pairs = 10263
residual pairs = 1156
shallow probes = 1022
signed pairs = 42022
template paths = 22621
triples = 35832
wide frontiers = 1020
```

| 范围 | 对照与限制 |
|---|---|
| 模板 P1 | 二元字母表，位置 0–2，序列长度 0–4。每条与长度 0–6 的全部 127 个输入逐字执行比较，含无定义结果。每个效果表与模板双向核对。两段各长至多 2 时比较双向复合，另列两边都无定义的数目 |
| P2、P3 | 补位恒等覆盖长度 0–6 的二元输入、目标位置 0–7、垫到最远下标 9。P3 用三点集上全部 34 个部分单射，枚举目标效果、候选搬移和全部残余，检查解存在性与唯一性 |
| 数字坐标、冻结基线 | 不变坐标的原串长 0–10，插入长 1–3，任意非空删除，混合情况只取一种标号。三操作实验原串长 0–6，单字符插入或非空连续删除。逐间隙生成期望词，对照六个顺序逐步插入并打删除标记，检查八个开关状态 |
| 版本图 G1–G2 | 0–5 事件，固定拓扑标号后枚举全部传递闭关系。逐状态 BFS 与对称差公式比较，所有不同事件的合法相邻步检查换序。没有穷举无限回游路径 |
| 成员与顺序 A2 | $(n,k,b)$ 分别为 $(4,1,1),(4,1,2),(5,2,1)$。枚举正负条件的不同真值表，验证小测试限制在成员表上单射。对每对表检查共现能否以小集合见证。另测两种紧例 |
| 头集合 A3 | 0–4 事件的所有固定拓扑标号偏序。对单插入要求、任意删除遮挡下的所有不同成员表，比较全部理想和至多双头的区分力与共现。并发撤销的反例检查 2–9 条独立重做的所有子集 |
| 子句 B1 | 0–4 个可点名 Undo，0–3 个删除覆盖集合含重复，所有插入覆盖。由原谓词列出所有成功查询，再通过失败集合的直接子集恢复极小集族。与消元去冗余结果对照 |
| 控制图 C1–C2 | 一个原始插入与 0–6 个控制。每个控制可撤销该插入或取消任意非空的更早控制子集。逐节点递归查所有入边，和反向扫描比较。测试后缀全是 Revert 的所有分割点，含空后缀。嵌套深度 1–9 检查浅层观察等价和首次区分 |
| 实例 | 伪平局、数值坐标误删及 D96 的六次投影。它们只检查列出的条件，未运行两台机器和真实签名 |

### 负控

以下命令分别在内存副本引入五个错误。它们依次破坏插入定义域、删除右端边界、并发遮挡、子句消元和共现上界。五项都被相应断言发现。只检验这些具体错误是否可探测。

```sh
python3 -B - <<'PY'
from pathlib import Path
src = Path("check.py").read_text()
for test, original, bad in [
    ("templates", "int(not insert)", "1"),
    ("frozen", "l <= c < r", "l <= c <= r"),
    ("controls", "seed |= targets[i]", "seed ^= targets[i]"),
    ("normal_forms", "d & ~a for d in ds", "d for d in ds"),
    ("small_queries", "mask = limited(2 * k)", "mask = limited(2 * k - 1)"),
]:
    assert src.count(original) == 1
    scope = {"__name__": "mutant"}
    exec(compile(src.replace(original, bad), "mutant", "exec"), scope)
    try:
        scope[test]()
    except AssertionError:
        print("detected", test)
    else:
        raise RuntimeError("survived " + test)
PY
```

## 结论的强度

- **已检查的数学内核。** 三个独立文件中的定理。没有把文献、程序测试或模型自评计作独立研究审查。
- **手证候选。** P1–P3、G1–G2、A1、A2 的紧性、A3 后需要任意 $m$ 个头的反例、B1 的有限消元步骤及信息下界、C1 以外迟到 Undo 的 $m$ 位下界、C2 的任意深度构造。有限检查不能证明对任意 $m$ 的陈述。
- **严重缺口。** 若要声称可以替换真实回放器、丢弃历史、合并审批或修改权限检查，还缺少对真实接收、签名、部分采纳、断连后补历史、锚点、跨文档和事务失败的保持性证明。低阶测试也没有覆盖任意控制图。这些缺口阻止工程推广。
- **已排除的推广。** 将局部恒等推广到全输入、将任意移动窗口等同于选择性撤销、把按 Undo 查询的摘要直接用于可点名所有 Revert 的未来，都有文中反例。
- **独立性。** Claude 和 Antigravity 分别审读了 `c75c4e0c6` 的 P1–P3、G1–G2、A1–A3、B1、C1–C2。随后针对覆盖集合与身份的复查发现 B1 原例不可实现。修订后的例子、同一签名的迟到 Undo 见证和一般下界尚未经过完整独立复核。模型审读和 Lean 核验各有范围，均不代表数学验收。未验证产品验收矩阵。
