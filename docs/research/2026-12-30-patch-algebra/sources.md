# 文献路线与适用边界

[研究入口](README.md) · [补丁](patches.md) · [版本路径](paths.md) · [观察等价](observations.md)

下列位置按链接中的版本标注。优先读前三篇，再按问题跳读。研究笔记中的 P、G、A、B、C 编号只在本目录有效。没有根据这些检索声称任何结果具有文献首创性。

## 先读一个例子、一个定义、一个反例

1. Prakash、Knister，[Undoing Actions in Collaborative Work](https://web.eecs.umich.edu/~aprakash/papers/prakash-knister-cscw92.pdf#page=4)，§5.2.2、§6.1–6.2。先读 Transpose 的两条要求，再读临时历史副本。换序要保证同样的终态，还要解释被留下的工作。只满足其中第一条，常有许多无意义的解。
2. Jacobson，[A Formalization of Darcs Patch Theory Using Inverse Semigroups](https://ww3.math.ucla.edu/camreport/cam09-83.pdf)，定义 1.1、1.5–1.8，命题 1.1–1.3，§2、§4。补丁集的对合已经是假设，命题 1.2 把它延伸到字和效果。不能由此推出任意删除天然有逆。定理 4.1 需要唯一换序关系以及三项的 permutivity。它比较复合后的部分映射，要求比三次操作碰巧显示相同正文强。这里未用它推导 G2 或 A2。
3. Dolan，[The Only Undoable CRDTs Are Counters](https://arxiv.org/pdf/2006.10494)，§2，尤其公理 1–2、Fact 6、命题 3。有限的具体操作集、可达的抽象状态、在同一状态可用的任意两操作换序后仍可用且结果相同、每步可经有限序列回到原抽象状态，导出有限生成阿贝尔群及相应计数器表示。等价允许用动作序列模拟。若一个操作在某状态合法，取同一个操作两次也受公理 1 约束。版本窗口的“首次加入固定事件”不能做第二次。若改成幂等收件，完整的只追加事件集又不能靠追加恢复原集合。仅这一点就足以阻止直接套用，无须假定现实操作 ID 无限。

## 群胚、路径与合并

- [Stacks Project，Definitions 4.2.1–4.2.5](https://stacks.math.columbia.edu/tag/0013) 给出范畴和群胚的基础定义。读到所有箭头可逆即可。
- Angiuli、Morehouse、Licata、Harper，[Homotopical Patch Theory，扩展版](https://www.carloangiuli.com/papers/hpt-expanded.pdf)，引言、独立行编辑的例子。上下文作点，补丁作路径，路径之间可给出额外等同。论文并未把所有同端点路径都认作相同。G2 的结论依赖具体事件偏序及所取商关系。
- Mimram、Di Giusto，[A Categorical Theory of Patches](https://www.lix.polytechnique.fr/~smimram/docs/mimram_ctp.pdf)，引言至文件范畴及其余完备化。用推出表达合并，通过扩展对象表达冲突。希望知道为什么要保留单向箭头时读这一篇。
- Diekert、Lohrey，[Word equations over graph products，§2.1](https://inf.informatik.uni-stuttgart.de/fmi/ti/personen/Lohrey/07-Graphprod.pdf#page=3)。固定的对称反自反独立关系产生迹幺半群。坐标会随版本改变的裸命令未必有这样的全局关系。
- Chalopin、Chepoi，[A Counterexample to Thiagarajan’s Conjecture on Regular Event Structures](https://arxiv.org/pdf/1605.08288)，预备知识中 configuration 和 domain 的定义。G1–G2 只使用无冲突有限偏序的向下闭子集，不使用论文的反例或几何分类。
- Lanese、Phillips、Ulidowski，[An Axiomatic Theory for Reversible Computation](https://www.cs.unibo.it/~lanese/newpublications/fulltext/tocl2024-axRev.pdf)，定义 3.3、3.7 与命题 3.4、3.8。先逆后正的路径整理与同端点的因果等价在文献中有更一般的理论。本目录对固定窗口直接证明，不把所有选择性撤销都假设为因果回滚。

## Hilbert 空间的确切角色

- [MIT 18.102，Hilbert Spaces，§10 定理 3.3 及后续伴随构造](https://math.mit.edu/~rbm/18.102Sp20/Chapter3.pdf#page=10)。Riesz 表示处理连续线性标量泛函，双重取伴随与存在双侧逆是不同性质。
- Heunen，[On the Functor ℓ²](https://arxiv.org/pdf/1012.4526)，§4.3 以及关于忠实性的讨论。输入已经是部分单射。用基向量检验伴随就能读懂关键计算。
- Davidson，[Free Semigroup Algebras, A Survey](https://www.math.uwaterloo.ca/~krdavids/Preprints/FSGs.pdf)，自由半群的左正则表示与 Fock 空间。词的基向量适合表达历史身份。只应用一次消灭算子再丢弃旧向量，无法推断弹出的字母。这里用到的是生成算子在有界算子代数中的伴随，未假定非自伴的自由半群代数本身对取伴随封闭。
- Lawson，[The Polycyclic Inverse Monoids and the Thompson Groups Revisited](https://pure.hw.ac.uk/ws/files/45276267/POLY.pdf)，§1 的主右理想之间的双射。整段前缀替换可用首部压入和匹配弹出表达。P1 的模板还可跨越未读的可变位置，不能由该前缀模型直接推出 P2。

## 协作编辑

- Yu、André、Ignat，[A CRDT Supporting Selective Undo for Collaborative Text Editing](https://members.loria.fr/CIgnat/files/pdf/YuDAIS15.pdf)，关于 undo element 的链、并发撤销和依赖。链的奇偶规则不能直接替换分叉取消图上的逐事件有效性。
- Stewen、Kleppmann，[Undo and Redo Support for Replicated Registers](https://arxiv.org/abs/2404.11308)，图 1 与相关工作对 Dolan 的讨论。作者通过内部状态持续向前、仅恢复外部观察来区分两种要求。对象是寄存器。本文对带身份序列的主张另行证明。
- Zed 的[工程说明](https://zed.dev/blog/crdts#undo-and-redo)展示按操作保存撤销计数及并发赋值，还说明文章写作时的作者限制。不能由单一计数的奇偶推出 E10 中哪一个 Undo 仍然有效。
- Sun，[OT FAQ §3.24–3.27](https://www3.ntu.edu.sg/computing/staff/czsun/projects/otfaq/) 解释同位插入中的伪平局。具体算法也可通过限制变换路径解决某些收敛条件。
- Weidner、Kleppmann，[The Art of the Fugue](https://arxiv.org/abs/2305.00583)，算法 1 与 §5.3。左、右来源和隐藏节点参与排序。固定共同基线的间隙例子并未复现完整规则。
- Gentle、Kleppmann，[Collaborative Text Editing with Eg-walker](https://api.repository.cam.ac.uk/server/api/core/bitstreams/5b788146-546f-46f7-a40c-fe8bb94034f2/content#page=8)，§3 的 prepare 和 effect 两个版本。保留原事件，按父版本解释坐标，按结果版本输出。本文不依赖其性能数字。
- Ink & Switch，[Patchwork 的 AI 分支演示](https://www.inkandswitch.com/patchwork/notebook/2024-version-control/07/)。演示支持选择采纳、保留机器人归属。这是交互参照，不能据此推论重复合并、跨设备撤销或审阅权限的精确规则。
