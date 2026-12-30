# 撤销与局部读取的验证记录

[结论](README.md) · [控制图](paths.md) · [局部读取](local.md) · `plausible_but_unaccepted`

基线 `1fea0c1b7`。仓库产品目录树 `crates` 为 `f7f0ebf5c`、`apps` 为 `c6faf9797`。本轮只新增独立研究，沿用既有签名夹具和测试驱动。Darwin arm64，Lean 4.35.0、Python 3.13.18、Rust 1.97.0。

## 复算

在本目录执行。Python 只用标准库。Lean 文件只导入 Std。Rust 驱动从独立空目录离线构建，需锁定工具链和缓存依赖。它链接原库，未对接任何新求值算法。

```sh
set -e
lean -DwarningAsError=true Intent.lean
lean -DwarningAsError=true Reduction.lean
python3 -B check.py
python3 -B intents.py
python3 -B cones.py
python3 -B signs.py
python3 -B menu.py
python3 -B negative.py
python3 -B ../refactor/check.py
python3 -B ../refactor/check.py --release
```

另用一个临时目录单独链接原有权限研究模型，执行 [receipt.rs](receipt.rs)。不改变实验工程和产品的依赖。

```sh
set -eu
rustfmt --edition 2024 --check receipt.rs
python3 -B - <<'PY'
from subprocess import check_output, run
from tempfile import TemporaryDirectory
with TemporaryDirectory(dir=".") as d:
    run(["rustc", "--edition=2024", "--crate-type=rlib", "--crate-name=adoption_model",
         "../../../../experiments/adoption-model/src/lib.rs", "--out-dir", d], check=True)
    args = ["--edition=2024", "--test", "-Dwarnings", "receipt.rs",
            "--extern", "adoption_model="+d+"/libadoption_model.rlib"]
    lint = check_output(["rustup", "which", "clippy-driver"], text=True).strip()
    run([lint, *args, "--emit=metadata", "--out-dir", d], check=True)
    run(["rustc", *args, "-o", d+"/receipt"], check=True)
    run([d+"/receipt"], check=True)
PY
```

还从上一层复跑 `check.py`、`atomic_check.py`、`nested_check.py`，以及 `Atomic.lean`、`Boundary.lean`、`Clauses.lean`、`Witness.lean`、`Nested.lean`、`Decision.lean`，均通过。Lean 一律把警告作错误。没有运行产品全工作区门、正式验收矩阵、两机同步或产品性能测试。

## 证明对应

| 位置 | 由 Lean 检查 | 留在纸面或域外的部分 |
|---|---|---|
| [Intent.recoverable](Intent.lean#L26) | 同键覆盖蕴含成立时，存在让指定字符显示的两个选择集，当且仅当没有同键删除 | 覆盖蕴含从 v1 的推出，选择的实际可执行条件和最短命令数 |
| [fixedRecoverable](Intent.lean#L96) | 给定冻结主操作的既定活性、未冻结项的覆盖蕴含，判定是否仍有恢复选择 | 各控制的冻结集合、从历史求出这些值和最短命令数 |
| [issueShows 与 cancelShows](Intent.lean#L68) | 一次新整键撤销或一次取消如何替换旧响应函数的输入 | 多步归纳、映射到旧子句规范形、字符次序 |
| [preserve 与 reduced](Reduction.lean#L70) | 同一允许集、同样的活性递推，保留所有有见证的边即可同时省去其他边 | 必要性、最小区分测试及合流性 |
| [restrict 与 merge](Reduction.lean#L99) | 固定图在任意多个目标闭合子集上的限制与覆盖并集 | 真实导入是否构成这样的覆盖，实际审批和投递完整性 |
| [character](Reduction.lean#L144) | 插入生效时其直接控制失效，按这个条件筛选删除相关的边仍保留字符可见性 | 独立测试下的必要性、隐藏锚点的次序和目录 |
| [project 与 shrink](Reduction.lean#L177) | 允许集可换成仍到达输出的点。再收窄时可从先前结果继续更新 | 反向区分、位数下界和具名恢复的通信模型 |
| [intersection 与 combined](Reduction.lean#L245) | 对允许集先分别取 C，求交再取 C 保持结果。非空的存活名字集合族取并对应这种计算 | 需要先证明外部遮挡确为逐项取并 |
| [readRows、antitone 与 realize](Reduction.lean#L289) | 重叠按钮按类读取，结果表反序，任意反序的规范行表可由自由遮挡构造 | 本地测试反向区分、行不可删、定长编码和真实可选按钮 |

两份新文件共 26 条 `theorem`，逐条 `#print axioms`。`Intent.lean` 的六条均不依赖公理。`Reduction.lean` 的并集为 `propext`、`Classical.choice`、`Quot.sound`，未引入自定义公理、跳过证明或内核外判定。`preserve`、`project` 等给定满足递推的求值结果。有限无环时存在唯一解由拓扑次序直接得到，未在这两份新文件内重证。

## 有限模型

[控制图](check.py)用每个名字一个整数并行存放所有开关组合的活性位。对照算法只搜索可达路径，不读这些活性位。两边逐名比较，另双向检查“规范形到响应”和“响应到规范形”都单值。

- 固定拓扑标号，1 至 5 点取所有非空输出集合，6 点只取最早一个点。共 65,535 组图与观察，其中 57,089 组减少边数。按点数和观察分别计类，共 8,446 类。包含无关节点和过宽的任意掩码，不能据此预报产品节省量。
- 固定一个输出，枚举 4 个具名点全部 543 张 DAG。逐对允许拓扑次序不同。147,153 对中，24,658 对对所有测试等价。最短区分测试需 2、3、4 个启用点的分别有 117,917、4,530、48 对。每一对都和两张图直接求值的异或结果比较。
- 5 点、三个固定输出集合，32,928 次闭合版本限制和 49,614 次互不包含的两版本合并。两条分支可共享旧点。
- 6 点固定一个插入、两个可能命中的删除和三个控制。16,384 组输入中，按插入生效条件进一步筛选，比直接观察插入和全部命中删除少边的有 8,519 组。总计 563 个字符响应类。另把每个命中删除到插入的边作为虚拟边，控制边集和可见性也逐例相同。

[整键测试](intents.py)固定三个键、两个旧 Undo 名字和最多三条命中同一字的并发删除。允许旧 Undo 只见过同键删除的一部分，但若插入与命中删除同键则必须同时覆盖插入。没有涉及本字的键可以来自同一篇文档的别处。1,243 组中有 761 组恒隐，43 种不同的响应。将全部 32 种旧选择的成功代价取最小，结果与公式一致，有限值为 0 至 3。三次新键选择各试 64 个掩码，三种非空取消各试 32 个掩码，共 357,984 次新旧响应比较。另有窄基线和分开冻结两个反例。

[固定冻结边界](intents.py#L76)另枚举向过去闭合的冻结集合和其上所有既定活性组合。60,705 例中 9,552 例可见或可恢复，其中 3,539 例仍有同键的未冻结删除。所有最少命令数都与直接枚举一致。对冻结项独立给定状态，覆盖了一些未必可由签名历史实现的输入。这个检查未在 v1 中模拟未来的冻结协议。

[局部读取](cones.py)按 1 至 4 点所有非空输出集、5 点两个输出集，检查 81,370 个外部状态，按固定图和输出分别计类合计 30,782 类。2,346,596 次交集更新都与从头计算一致。对 m 从 1 到 10，链和并行来源分别有 m+1 和 $2^m$ 种摘要。再逐个测试具名取消远端遮挡，链上也能区分 $2^m$ 种输入。

[单项影响](signs.py)取固定拓扑标号 2 至 6 点的所有图，最早点为唯一输出，其他点逐个作为被切换输入。对其余各点的所有独立开关，直接看输出差分，再与无弦路径的奇偶集合比。168,146 组中无影响 48,433 组、只有负影响 86,983 组、只有正影响 31,094 组、两者都有 1,636 组。另验三项联合恢复的八个集合。

[整组按钮](menu.py)用三个按钮、零到三个不同非空类别、一个允许任意遮挡的常驻项。对 1 至 3 点全部固定拓扑标号的图，取最早一点为输出。704 组菜单与图、1,258,142 种远端输入，合计 16,510 个局部响应类。按原始名单逐键取消，再枚举所有本地掩码的输出。各行读表重算出的 C 与直接结果一致。反序行表枚举与实际可达表双向相同，按构造还原每张表，每组中逐行去掉都使区分能力下降。另验同类多个名字、不可取消项和两个计数例。

## 负控

[负控脚本](negative.py)先确认各原函数通过。对每个变体，读取脚本后只在内存替换一次，编译成功后运行对应函数。十四次都由断言检出，磁盘上的源文件不变。

| 位置 | 在一次性副本中改什么 | 抓到它的函数 |
|---|---|---|
| `check.py` | 搜索见证时只排除落点，允许绕经同一来源的其他目标 | `controls` |
| `check.py` | 用边数代替启用点数 | `shortest_tests` |
| `check.py` | 把 Bob 当作 Alice | `controls` |
| `check.py` | 直接求所有删除的核，忽略插入生效时的条件 | `characters` 发现一个响应有多种表示 |
| `cones.py` | 遍历时允许穿过被遮挡的点 | `exhaustive` |
| `cones.py` | 两个已化简集合取交后直接返回 | `exhaustive` |
| `intents.py` | 新 Undo 总被当作已取消 | `check` |
| `intents.py` | 允许同键的旧 Undo 只覆盖删除、漏掉插入 | `check`，同键的一插一删已足够 |
| `intents.py` | 把已冻结生效的插入仍当作可被新 Undo 遮挡 | `fixed_horizon`，一插一删 |
| `signs.py` | 把有弦路径也用于判断正负 | `joint` |
| `check.py` | 直接取原控制级别，漏掉收据作者 | `receipts` |
| `check.py` | 以签名人代替收据作者 | `receipts` |
| `menu.py` | 只有整套按钮恰好等于某类时才去掉该类 | `examples` |
| `menu.py` | 把反序条件删去，认为行可独立选取 | `examples` |

## 签名输入

[新增三项](signed.rs)由[原独立驱动](../refactor/check.py)运行。普通构建通过 18 项，忽略的单项签名宽度边界由 release 覆盖。release 通过 19 项，零忽略。两次重叠，不与[上一轮](../refactor/projection.md#复跑与边界)相加。三种键关系与三种取消目标各用一个新库，另两个库分别按 ABC 和 CBA 接收。八个库全部重开，核对精确字符及原插入 ID，最后两个库各检查八个版本。旧版本为显式读取。当前命令使用全部头，未模拟历史 fork 写入。这三项未检验收据审批。

**收据对照另计。** 两项 [Rust 研究测试](receipt.rs)通过，包含格式检查和 Clippy。第一项验证没有跨线控制时 Bob 可以采纳纯插入。第二项检查跨线撤销作者自身只需 OWN、收据同作者或异作者的区别、拒绝后历史未增加、再次送审只新增普通插入仍计入老控制。这个模型只有作者和分支的能力表。Python 的 [receipts](check.py#L194)另用简化授权元组检查代签、作者绑定和不可拼权，没有实际签名、时效和撤权验证。

## 与外部研究报告的核对

- **Q2。** GPT-Pro 报告 §2.1–2.2 对收据直接取原始等级，Bob 以自己名义采纳 Alice 的跨线 Undo 被算成 ADOPT 与 OWN。原交接摘要只写了“相应的最大值”，没有把收据作者这一参数展开。[D176](../../../work/adoption-spec.md#L160) 和[未改动的模型](../../../../experiments/adoption-model/src/rights.rs#L96)都要求逐项算 `edge`，此例为 ADOPT 与 ANY。[分列与整版本的两种前提](support.md#L45)只影响 u 是否计入。§2.4–2.5 提示逐个删除可能错判支持，本轮给出可由 v1 原件读取的例子和单项影响的判据。
- **Q3。** 完整组才可作为版本成员与每个成员始终生效是两个不同断言。[先前的原子性研究](../atomic-undo.md)及此次复算覆盖前者的一些模型。此次对局部求值的刻画限于固定控制图和明确的单向遮挡。目录、定位、证据齐备性与真实跨设备发布未纳入新证明。
- **Q4、Q5。** 对照报告 §4.3–4.4、§5.4 的定理 10、11、16，重写了固定输出的图判据、闭合分支的并集与永久遮挡的规范状态。另给出最短区分测试、基于意图键的后续、重叠按钮的反序行表与有限检查。报告中计算复杂度的完备性结论、一般目录与审计接口均未在这里验收。

**验证强度。** 有限枚举和 Lean 检查的范围如上。自动生成的报告、同一模型系列的复算和独立的数学验收具有不同证据强度。尚未完成跨模型或所有者对这份新证明的独立验证。对产品推广仍有严重缺口，包括真实可执行选择族、跨线审批与撤权、目录和定位骨架、冻结和迟到输入、真实协议需要的完整证据及资源成本。不得据此修改签名原件、回收历史或改变 D176。
