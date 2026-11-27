# RM-RECON-001 修复复盘

分支 `wxxxcxx/fix-recon-chain`，提交 `6d8cd2e3`。技能：`w-implement`、`w-tdd`（按接缝调用）、
`w-retro` + `w-writing-for-agents`。未跑真机。

## 一句话结论

补丁本身很小（两个纳管入口各加一次事实判定），代价几乎全花在**定位**上：先信了诊断报告的
「修复位置」，在分类层和链模型之间来回读了两遍才回到真正的入口。

## 1. 代码搜索：实际的工具与代价

| 工具 | 次数（约） | 用途 | 评价 |
| --- | --- | --- | --- |
| `sed -n 'A,Bp'` | 18 | **一半在找东西，一半在读已知段** | 找东西那半是纯浪费 |
| `rg` | 9 | 文本检索 | 合格 |
| `ast-grep` | 5 | 结构查询、outline | 启动慢但一枪命中 |
| serena | 0 | — | 没试；这次都是结构问题，`ast-grep` 够用 |

**代价**：往返 `engine_host.rs`（6653 行）的 `sed` 翻页占了本轮最多的 token。
`ast-grep run -p 'self.engine.insert_dwindle($IDS, $B)'` 一次就给出了唯一调用点；
在这之前我已经用 `sed` 翻过同一片区域两遍。

协调者中途纠了一次（`AGENTS.md` §「代码检索与分析」）。纠正后没有再退化。

**要改的**：`AGENTS.md` 那条已经写得很清楚，缺的不是规则，是**入口处的动作**。
在 `w-implement` 的第一步加一行指针即可——"定位代码用 `ast-grep` / serena；`sed` 只读已知范围"。
一份 skill 的步骤里出现，比 AGENTS.md 深处的一节更容易在那一刻被读到。

## 2. 复现优先：成立，但测试来得太晚

先红后绿这条**守住了**：产品代码第一次修改之前，测试已经因为缺陷本身失败——
`left: [WindowId(41), WindowId(42)]`（链里有那个固定窗口），不是断言写错。

但顺序上有两笔真实的浪费：

1. **定位跑了约 25 次工具调用才写第一行测试。** 诊断报告已经把机制写到了
   `ensure_len` 只增不减、`slot_ratios` 长度 3——足够直接写复现测试。
   我却又把整条分类链路读了一遍才动手。
2. 红之前有 **2 次失败**，都不是缺陷：一次是忘了把 `world.space` 设成 display 的
   current Space（seed 建到别的 Space 去了），一次是 `window_ids_for_space` 的排序
   假设错了。这两次是我对测试 harness 的误解，本该在写断言前先查清。

**要改的**：诊断报告给了机制时，**先写测试再读实现**——测试会告诉你哪一层在说谎，
读实现只会确认你已经相信的东西。

## 3. 拦在哪一层：纳管入口，否掉的层有据可查

选的是**守护进程纳管入口**（`seed_restore_probe_windows` /
`seed_restore_probe_window_in_space` / 跨 Space 移动），理由是三处里只有它能修好
**已经证明的那个入口**，且不需要动链模型。

| 候选层 | 为什么否掉 |
| --- | --- |
| 分类层 `is_tiling_eligible` | **已经是对的**。`reconcile_live_window_in_space_outcome` 读到可读的 `is_resizable == false` 就降级。它拦不住一个根本没经过它的插入。 |
| 链模型 / `ensure_len` | 事实无关（facts-free），要给它加事实参数就是 ticket 明令禁止的链模型重构。 |
| 纳管入口（选中） | 三个入口里唯一在**任何事实进模型之前**就写链的地方。修在这，链长恒定，可 resizable 的浮动窗口行为不变。 |

诊断报告的「建议下一步 1」指向的分类层其实是错的那层——见下一节。

## 4. 诊断报告要更正的两处

1. **入口没钉住。** 报告写"确认具体入口：是 `is_resizable` 读到 true，还是
   `user_floating` / rule override 之外的路径"，并建议改
   `reconcile_live_window_in_space_outcome`。实际入口是探针 seed 的
   `insert_dwindle`——它在事实读取之前就写链，**根本不经过**那个函数。
   照报告的建议改，修的是已经正确的代码。
2. **报告里"弱证据"那条其实是主证据。** 报告把 `226143` 的
   `window write refused` 标为"较弱"，因为 `place_appeared_window` 也会发这个错。
   但那条路径的文案是 `"write refused"`（`reconcile.rs:262`），**不是**
   `"window write refused"`（`layout.rs`）。措辞差异正好把两条路径分开，
   日志那条是**确定**的链内成员证据。

**要改的**：诊断报告的「建议下一步」如果点名了文件与函数，落票时要把它当成
**待验证假设**而不是待执行指令。这次如果先验证，定位成本能砍掉一半。

## 5. 一处自查出来的语义错误

第一版修复用的是 `add_floating_window`，它顺手把窗口记成 `user_floating`——
那是"用户决定浮动"的标记，探针 fixture 并不是。改成
`insert_floating_into_initialized_space`：只加浮动层成员，不冒充用户意图。
**要改的**：挑纳管 API 时先读它的副作用，再挑名字最像的那个。

## 6. 以后会做不同的（两条）

1. **红测试紧跟机制结论，而不是紧跟实现阅读。** 有了"链长中途从 4 变 3"这个结论，
   复现测试就是那一个断言；读完实现再写，只是把结论又确认了一遍。
2. **`cargo build --release` 提前跑一次。** 我在收尾才发现 `spool-daemon` 在
   release 下编译不过（`lib.rs` 无条件调用 `#[cfg(debug_assertions)]` 方法）。
   这是**既有**问题，在 `91868534` 上同样失败，`scripts/build` 只构建 debug 所以
   没暴露。它不是本票的范围，但"仓库没有任何 release 编译检查"是一个真实的
   护栏缺口——见下。

## 候选改进（按严重度）

1. **仓库没有 release 编译检查。** `scripts/check` 只跑结构护栏，`scripts/build`
   只构建 debug，`cargo test --workspace` 也是 debug。结果
   `cfg(debug_assertions)` 边界写错（本次的 `lib.rs` 就是）在本地和 CI 全绿的状态下
   一直藏着。最便宜的兜法：在 `scripts/check` 里加一次
   `cargo check -p spool-daemon --release`。成本约一次增量 check，能确定性拦住
   一整类错误。
2. **诊断报告的「建议下一步」需要一条验证门槛。** 报告的定位结论很硬
   （几何复算 + profile 长度），但"修复位置"是推测。在
   `docs/agents/` 的 issue-tracker 或 feature-slices 里加一行：报告的修复建议
   是假设，落票前用 `ast-grep` 核对入口。本次没写进去，因为改的是流程文档而非
   本票范围——交协调者定。
