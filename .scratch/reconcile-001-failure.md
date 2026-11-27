# RM-RECON-001 确定性 FAIL 诊断（367×324 vs 447×384）

分支 `wxxxcxx/diag-recon-001`。本轮纯代码 + 日志分析，未占桌面、未跑真机。
实际调用技能：`w-diagnosing-bugs`。

> 说明：诊断途中 `wxxxcxx/rm-layers-t07` worktree（及其 `.build/real-machine-regression/`
> 运行目录）被从磁盘删除。daemon 日志我在删除前已读完并摘录于下文；dump 与验收记录
> 仍可从 commit `57ebabcf` 取出，本文所有几何结论都可用它复核。

## 一句话结论

**这是产品缺陷（两处叠加），不是探针取 target 的缺陷，也不是宿主机/配置因素。**
`447×384 @1460,684` 是**四槽 Window Chain 的第 3 槽**的天然几何（精确到 0.1pt）；
`367×324 @1520,714` 正是探针自己的 drift 写（`target ± 固定偏移`），说明**窗口从未被重写**。
四槽链的存在有两条互相印证的证据：最强的是 dump 里 `slot_ratios` 长度为 3
（profile 只增不减，3 槽链只能长出 2 个 ratio）；辅以 daemon 日志对
不可 resizable 的 Fixed Floating Window（`226143`）报出的 `window write refused`。

## 现象

两次 run（`20261127T184149-82598` / `20261127T184236-83273`），main `a7964174` 干净树，
2 显示器（Mi Monitor 1920×1080 active；Built-in Retina 1470×956 inactive）：

```
ManualReconcile first did not converge within 40 polls (~2000ms):
completedReconciles 2 -> 3,
frame 367x324 at 1520,714,
target 447x384 at 1460,684
```

两次**逐值相同**（helper 窗口 ID 与 PID 都不同：226140 / 226191）。这说明两侧的数都是
**由几何决定**的，不是时序噪声。

## 排除的假设（逐条带证据）

### H1 排除：宿主机 / 配置（visible_frame、Slot Profile、显示器）
- 由 dump 反推 visible frame：slot 0 的 `layout = 693.96×1025 @12,43`，加回 container
  padding 6 → `(6,37,1908,1037)`，正好是 1920×1080 去掉 43pt menu bar 与左右 6pt。
  **两次 run 相同**。
- `slot_ratios = [0.37, 0.6180339887498949, 0.6180339887498949]`，与探针
  `profileSet slot=0 ratio=0.37`（`reconcile.rs:289-297`）一致；探针的 ratio 断言
  （`reconcile.rs:329-343`）若失败会以另一条错误退出，本次没有。
- 两次 FAIL 与历史 PASS 的 visible frame / 显示器分辨率一致（PASS 也在同一台 Mi Monitor 上）。

### H2 排除：探针把 target 读错（"取 target 的实现 bug"）
- `target` 由 `wait_for_stable_frame(desktop, window_ids[0], Some(initial_frame))`
  （`reconcile.rs:318-322`）取**同一个窗口的稳定 frame**，并排除漂移前的值。
- 决定性反证：`displaced`（`reconcile.rs:352-357`）为
  `(x+60, y+30, w-80, h-60)`。代入 target `447×384 @1460,684` 得 **`1520,714,367×324`**
  —— 与观察到的 frame 四个分量全部相同。若 target 取错，四个数不可能同时对上。
- 也就是说：探针**确实观测到一个真实的 447×384 目标窗口**，随后 drift 写落地，
  之后窗口**再没有被任何写入移动过**。

### H3 排除：应用拒绝写入（AXSize -25200）
- 日志里 3 条 `window write refused {"reason":"AXSize failed with AXError(-25200)"}`
  全打在 **`226143`**，即 Fixed Floating Window；drifted 的 `226140` 一条也没有。
- 若 226140 的写被拒，会追加 `window frame stays clamped after repeated writes`
  （`layout.rs:1605`）；日志中没有。

### H4 排除：`space changed 8348` 导致对错 Space 布局（宿主侧）
- 日志确有 3 条 `space changed {"space":"8348"}`（8348 是非活动显示器的 Space），
  时间 `117.549 / 118.465 / 119.176`；但：
  - `visible_spaces_from`（`engine_host.rs:3581-3605`）与
    `restore_current_space_after_traversal`（`:3548`）会把 current 恢复成 active 显示器的
    Space（=1），dump 也确认 `engine_current=true` 于 Space 1。
  - 该事件在单显示器的历史 PASS run 里根本不存在，却仍 PASS —— 不能单独解释 FAIL。
- 值得单独立票（见"建议"），但不是本次 367×324 的原因。

### H5 部分成立：AX 快照 vs WindowServer 判据来源
- 探针读 **WindowServer bounds** 优先（`focus_floating.rs:106-118`）；引擎布局判定读
  **AX 快照**（`layout.rs:916` → `accessibility.rs:1243-1255`）。
- 这条差异本身在旧 memory（`restore-windowserver-vs-ax`）里有据。它是下面"为什么没写"
  最可能的出口之一，见机制结论。

## 机制结论（`file:line`）

### 事实 A：`447×384` 是四槽链的几何（可精确复算）
用真实算法（`chain.rs:173-201` 的 `spine_tree`、`:166-170` 的 `tree_weights`、
`tree.rs:281-312` 的按比例切分与 `:323-330` 的 inset）代入 visible frame `(6,37,1908,1037)`、
ratios `[0.37, 0.618…, 0.618…]`、padding 6：

| 链长 | slot 0 | slot 1 | slot 2 | slot 3 |
| --- | --- | --- | --- | --- |
| 3 槽 | 693.96×1025 @12,43 | 1190.04×628.90 @717.96,43 | **1190.04×384.10 @717.96,683.90** | — |
| 4 槽 | 693.96×1025 @12,43 | 1190.04×628.90 @717.96,43 | 730.90×384.10 @717.96,683.90 | **447.14×384.10 @1460.86,683.90** |

- dump 的 `layout`（226140，slot 2）**逐位等于 3 槽表的 slot 2**
  （`1190.0399999999997 × 384.098753666359 @717.96,683.901246333641`）。
- 探针记录的 target **逐位等于 4 槽表的 slot 3**（四舍五入 `447×384 @1460,684`）。
- helper 1 的尺寸上限是 `900×700`（`spool-system-probe.rs:2913-2924`
  `helper_window_limits`）。因此：
  - 4 槽 slot 3（447×384）**不触发 clamp** → effect 就是 447×384 → 探针的 target。
  - 3 槽 slot 2（容器 1190×384）**触发 max_width 900** → `Centered`
    （`layout.rs:232-256`）→ effect `900×384 @862.98,683.9`。
- 历史所有 PASS run 的 target 正是 **`900×384 @863,684`**（见 main 仓库
  `.build/real-machine-regression/20261126T180517-32084` 等的 `manual_reconcile=converged`）。

> 所以 **`367×324` 与 `447×384` 的差值来源**是：探针的 `target` 取自**四槽链**，
> 而同样的窗口在**三槽链**下的目标完全不同（`1190×384` 容器 → clamp 成 `900×384 @863,684`）。
> 两个数字不是同一目标被缩放的产物，而是**两个不同链长的不同目标**。

### 事实 B：四槽链确实存在过
1. **dump 的 `slot_ratios` 长度为 3。** `ensure_profile_for_chain`
   （`known_spaces.rs:273-276`）是 `ensure_len(chain.len()-1)`，而 `ensure_len`
   （`chain.rs:126-129`）**只增不减**；`remove_tiling_window_at`（`:318-341`）刻意保留
   ratios（`:343` 注释 "Slot Profile ratios stay put"）。dump 那时链是 **3** 槽，
   应有 profile 长度 2，实际是 3 → **链曾经是 4 槽**。这条最硬：它不依赖任何日志。
2. **daemon 日志对 `226143` 报了 3 次 `window write refused`。** 布局 pass 只遍历
   `tree.all_leaves()`（`layout.rs:913`），`place`/`park` 的 `window write refused`
   只由 `apply_effect` 发出（`layout.rs:786-803`）。能对 Fixed Floating Window 发
   `AXSize`，说明它当时**是某个 spine tree 的叶子**。dump 里它已是
   `layer=floating, slot=null` → 它在 case 进行中被移出了链。
   - 该错误的 `AXError(-25200)` = `kAXErrorIllegalArgument`（不是 -25201 的
     `InvalidUIElement`）：元素有效、只是拒绝改尺寸，与"不可 resizable"一致。
   - 它**不排除**该窗口经由 `place_appeared_window` 的 fast path 被写
     （`engine_host/reconcile.rs:212-259`），那条路径不要求 chain 成员资格，
     且失败文案是 "write refused" 而非 "window write refused"。因此这条证据
     **较弱**，但两条证据指向同一结论。

### 事实 C：窗口在被 drift 后从未被重写
- 2 秒 × 40 poll 内 frame 恒为 `367×324@1520,714`，而 `completedLoops` 继续增长
  （`actualHz≈48`）。
- `dirtyReasonCounts` 在 FAIL reason 与 dump 中相同（`windowMoved:5, windowResized:7`）。
  若 reconcile 真写了该窗口，会新增 moved/resized。
- 我在删除前读到的日志：`226140` 最后一次 `layout geometry echo absorbed` 在
  `ts=118.512`（`write_generation=10`），而 reconcile RPC 在 `ts=119.154`；
  **reconcile 之后没有任何针对 226140 的 echo / refused / 新 reconcile**，同时
  `completedReconciles` 从 2 → 3 不再变化。

### 综合：两个产品侧缺陷叠加

**缺陷 1（根因，制造了不可能的 target）：不可 resizable 的窗口被放进 Window Chain。**
第 4 个 helper 是 `Titled | Closable`（无 `Resizable`，`spool-system-probe.rs:2985`），
`is_resizable = is_attribute_settable("AXSize")`（`accessibility.rs:715`），
`is_tiling_eligible()` 要求 `is_resizable`（`window.rs:81-86`）。它却一度成为链叶子
（事实 B）。于是链长在 case 中途从 4 变 3，探针在 4 槽时刻采到的 `target`（447×384）
在该链长下**不再存在**；在 3 槽下同一窗口的目标是 `900×384@863,684`。
**任何正确的 reconcile 都不可能收敛到 447×384。**

**缺陷 2（让 FAIL 变成"完全不动"）：布局 pass 用陈旧的 AX frame 做 `in_place` 判定。**
`layout.rs:989` 的 `in_place(effect, live.frame)` 用的是 `desktop.live_window()` 的 AX
快照（`:917`），而不是 WindowServer bounds。该 case 期间 AX 风暴严重（日志里 97 条
`AXWindows did not enumerate…` + "capture generation budget timed out"），快照很可能
仍停在 drift 之前的值；`in_place` 于是为真 → `continue`（`:1016`）→ 一次写都不发。
探针与 dump 都读 WindowServer，所以看到的是 drift 原值。这正好解释**两次逐值相同**：
陈旧判据在这个 fixture 下是系统性的，不是偶发。

> 证据强度：缺陷 1 有几何复算 + profile 长度这条不依赖日志的硬证据，**确定**。
> 缺陷 2 能解释全部残留观测（无写入 + 计数不涨 + 逐值相同），与已知的
> AX↔WindowServer 差异一致，但**没有直接日志行**（需要在 `in_place` 分支加诊断才能钉死，
> 见"仍需真机验证"）。

## 367×324 与 447×384 的精确差值来源

```
target          = 447 × 384 @ 1460,684      ← 四槽链 slot 3 的 effect（无 clamp）
drift           = (x+60, y+30, w-80, h-60)  ← reconcile.rs:352-357
                = 1520, 714, 367, 324       ← 与观察到的 frame 逐值相同
三槽链下同一窗口 = 容器 1190.04×384.10 @717.96,683.90
                → max 900×700 clamp → Centered → 900 × 384 @862.98,683.9
```

即：`367×324` 不是"目标被缩小"，而是探针**自己写进去的 drift**；`447×384` 与
`X=1460`、`Y=684` 全部是四槽 spine 的解析几何。PASS run 的 `900×384@863,684` 与三槽
spine 一致。

## 与既有"偶发 32%"的关系

**不是同一机制，是不同缺陷的不同表现。**

| | 既有偶发（#101） | 本次 |
| --- | --- | --- |
| 形态 | 单次 FAIL，重跑即过 | 两次逐值相同 |
| 失败点 | `AXWindows` 超时 / 成员不可读（RM-WRITE-001 一类） | target 与链长不一致 + 完全不写 |
| 是否几何决定 | 否（时序） | **是**（两个数字都是解析值） |
| 重跑能否掩盖 | 能 | 否 |

共享的成分只有 H5（AX vs WindowServer 的判据来源），但触发点不同。**把本次归入已知偶发
是错误分诊。**

## 仍需真机验证的点（不写成通过）

1. 在 `layout.rs:989` 的 `in_place` 分支加 `[DEBUG-diag001]` 定点日志，记录
   `window_id / live.frame / effect.frame() / window_server_frame / in_place`，
   跑一次 RM-RECON-001。这能**钉死缺陷 2**。
2. 确认不可 resizable 窗口进入链的**具体入口**：是 `is_resizable` 读到 true，
   还是 `user_floating` / rule override 之外的路径。需要在
   `reconcile_live_window_in_space_outcome`（`known_spaces.rs:1153-1250`）记录
   `class / tiling_eligible / is_resizable`。
3. `space changed 8348` —— 与 #77/#112 不同源（那两个是 Space 切换本身），
   是"非活动显示器的 Space 被 engine 切到"，建议单独建票并做真机确认。

## 建议下一步

1. **产品修复 A（根因）**：`is_tiling_eligible` 的判定必须与 `AXSize` 是否可设一致；
   更稳妥的是让 `reconcile_live_window_in_space_outcome` 在窗口**不可 resizable** 时
   拒绝入链并记录一条诊断。修好后链长恒为 3，探针的 target 也会稳定在
   `900×384@863,684`。
2. **产品修复 B（让失败可见且可收敛）**：`in_place` 对已 `TargetChanged` 的窗口改用
   `window_server_frame` 比较（或至少在 AX 判为到位而 WindowServer 不符时补一次写）。
   这符合 ADR-0032 "compositor 是 size 的真值"。
3. **探针加固（并行、成本低）**：`target_slot` 现在用 `window_ids.len()-1`
   （`reconcile.rs:299-303`），是 helper 窗口数而**不是**链长；`target` 也在 `insert`
   之前取（`:318`）。应改为从 `tree` 读链长、并在 `insert` 之后取 target，
   这样链长变化时 case 会报 precondition 失败而不是几何误判。
4. 不要**把本次归入 #101 的已知偶发**。

## 证据清单

- `.scratch/layer-model/evidence/reconcile-failure-dump.json`
  （`git show 57ebabcf:...`，提交里仍可取出）
- `.scratch/layer-model/evidence/real-machine-acceptance.json`（同 commit，RM-RECON-001 条目）
- `crates/spool-platform/src/bin/spool_system_probe/reconcile.rs:289-357, 505-560, 658-682`
- `crates/spool-domain/src/layout.rs:913-1016, 1710-1720`
- `crates/spool-domain/src/chain.rs:126-129, 166-201`
- `crates/spool-domain/src/tree.rs:281-330`
- `crates/spool-domain/src/known_spaces.rs:273-276, 318-343, 1153-1250`
- `crates/spool-domain/src/window.rs:81-86`
- `crates/spool-platform/src/accessibility.rs:714-715, 1243-1255`
- `crates/spool-platform/src/bin/spool-system-probe.rs:2985, 2913-2924`
- 运行日志（删除前摘录）：`20261127T184149-82598` / `20261127T184236-83273` 的
  `daemon-reconcile-daemon.log`、`stdout.log`
- 历史 PASS 对照：main 仓库 `.build/real-machine-regression/20261126T180517-32084`
  等，`manual_reconcile=converged … target:900x384 at 863,684`
