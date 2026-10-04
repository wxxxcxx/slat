# 全屏窗口与浮动/最小化统一：一种离开，一条回来的路

Id: 07
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [从状态到桌面布局](../map.md)
Blocked by: none

## Question

一个窗口进入原生全屏时，Spool 现在**给它单独造一个 Space（一条只装它的条带）**，并在那上面挂一个记录（原来在哪条条带、哪个 Space、第几列），退出时靠它把窗口放回去。

本次要把它改成**和浮动、最小化同一种形状**：窗口离开所有条带，平台负责它的 Space 与几何，回来走同一条重入列路径。

## 现状（只读核对，基线 `9b8875a`）

| 事项 | 今天 |
|---|---|
| 进入全屏 | `reconcile_fullscreen_spaces`：把窗口从原条带摘掉，给它造 `LayoutStrip::fullscreen(space, window)`，并在那个 Space 上插 `NativeFullscreenMarker { layout_strip, workspace_id, index }`；列宽另存 `FullscreenReturnWidth` |
| 退出全屏 | 那个临时 Space **被系统销毁**时，`rehome_pending_workspace` 认出它是全屏 Space，把窗口单独摘出来交给 `readmit_fullscreen_window`（清标记 + 挂 `WindowDefaultsPending`），再由**普通接纳流程按规则**安置 |
| 恢复位置/宽度 | 位置由系统还原；宽度靠 `FullscreenReturnWidth` |
| 从全屏往西切焦点 | `focus_from_native_fullscreen` 读那三个字段，跳回"原来那条条带的最后一列" |
| 顶栏的全屏图标 | 靠"那个 Space 的条带里有这个窗口"（**不看系统**，所以扫描失败也不闪） |

## 已裁决（用户，2026-10-04）

1. **统一**：全屏与浮动/最小化共用"离开布局 / 回到布局"两个动作。
2. **顶栏图标要保住**（不许闪）。实现走 **A′**：读**已有的** `DeclaredSpace.observed`（保留在两轮核对之间），不问系统。
3. **列宽只保数值**：从系统还原的框里取，转成绝对值；**不记**，也不保"按比例缩放"。
4. **退出时是动画过去**（不是瞬移），起点必须是**系统还原后的矩形**。
5. **全屏窗口上"往西切焦点"不响应**（C）。

## 已查明的四处耦合（每一处都是尝试中撞出来的）

1. **渲染的唤醒条件**原来靠"条带形状/位置变化"。把窗口移出条带后要显式唤醒。
2. **列宽不能用在通用重入列路径上**。放上去会盖掉规则里的宽度（实测：期望"原生归属显示器的一半"1000，被盖成框宽 400）。**只对"退出全屏"这一种回来生效**——用一个小标记（`FullscreenReturn`，不带值）标这一次转移。
3. **退出动画有帧边界契约**。测试 `fullscreen_exit_motion_is_derived_from_restored_state_not_a_snap` 要求：系统还原的矩形必须在"发生第一次写入的那一帧之前"就被采纳，否则起点会读成上一帧的旧画面（实测 `0,20..400,768`，应为 `900,600..1400,1000`）。也就是"回来"要占**两帧**：先采纳、再入列（旧路径靠延迟重新接纳顺带拿到了这一帧）。
4. **空间销毁路径里的全屏分支不只是"返回"**。删掉它之后，**与全屏无关的**若干重新安置测试（`destroyed_space_waits_for_unique_membership` 等 8+ 个）在 `9b8875a` 上是绿的、改后变红。这条分支承担的作用尚未查清 —— **下次动手前必须先查明它**，这是本票的第一个任务。

## 计划

1. **先查清耦合 4**：那条分支除了"返回全屏窗口"还在做什么。做法是**按改动分块二分**，而不是通读代码。

   **要读的位置**（全在 `src/ecs/workspace.rs`）：
   - `rehome_pending_workspace`：`let fullscreen_window = source.fullscreen.as_ref().and_then(|_| source.windows.first());` 以及它下面 `entities.remove(index)` 的那一段；
   - `readmit_fullscreen_window`：它做的四件事（清标记、`WindowDefaultsPending`、**移除 `PreviousTiledStrip`**、从条带里摘掉）；
   - `pending_workspace_snapshot`：`windows: strip.all_windows()`；
   - `tiled_by_target` 的构造方式。

   **按这个顺序排除**（从最便宜、最可疑开始）：
   - **H1（先查）**：删掉销毁类查询里的 `Option<&NativeFullscreenMarker>` 字段后，**元组的元素顺序**是否错位。解构里 `Has<ActiveWorkspaceMarker>` 与 `Has<VisibleNativeSpaceMarker>` **都是 bool**，写反了照样编译通过。修法是只应用这一处改动，跑那 8 个测试，红则说明错位或另有依赖。
   - **H2**：`readmit_fullscreen_window` 里的 `try_remove::<PreviousTiledStrip>()` 是否被别处依赖（歧义成员关系那几条测试都涉及它）。
   - **H3**：`entities.remove(index)` 从组里摘掉全屏窗口这一步，是否借着"全屏窗口本来就在被销毁 Space 的 `all_windows()` 里"影响了**别的**窗口的重新安置分组。
   - **H4**：`rejoin_restored_windows` + `FullscreenReturn` 是否会**残留**（未被重入列消费时每帧重触发）。这条最容易验证：跑那 8 个测试时断言没有窗口带着 `FullscreenReturn`。

   查清后把结论写回本票，再往下做第 2 步。
2. 窗口级的"我在原生全屏中"事实（替代从条带形状反推）；把 8 处形状判断换成它或系统拓扑。
3. 不再造临时 Space：进入 = 从条带摘掉 + 打标记。
4. 退出 = 采纳系统还原的矩形（第 N 帧）→ 清标记 + 重入列（第 N+1 帧）；宽度只在这一路径取框宽。
5. 顶栏：`floating_windows` 把全屏窗口纳入，`floating_by_space` 改用 `DeclaredSpace.observed` 归位（不再依赖可能失败的扫描）。
6. 焦点：删掉 `focus_from_native_fullscreen`，全屏时直接不响应。
7. 删掉 `FullscreenReturnWidth`；`Column::Fullscreen` 这个变体连同各分支一起删（读模型的 `ColumnKind::Fullscreen` 保留，属对外 wire）。

## 验收

- `cargo test --workspace`、两套 clippy、`cargo fmt --check` 干净。
- 真机：全屏进出（回到原列、原宽度、**动画**回去）、取消浮动、最小化恢复各走一遍。
- 顶栏的全屏图标在进出过程中**不闪**。
- 全屏中按"往西切焦点"**无反应**。

## 边界

- 不改读模型的 `ColumnKind::Fullscreen`（对外契约）。
- 不做"按比例保宽"：用户在本次裁决中明确只要数值。
