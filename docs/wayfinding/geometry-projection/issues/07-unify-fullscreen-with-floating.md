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
4. **空间销毁路径里的全屏分支的作用已查明**（2026-10-04，基线 `9b8875a`；每条都跑了完整 `cargo test -p spool`，共 1385 条）：它**只做"返回"这一件事**，承重的是 `NativeFullscreenMarker` 这道**门**，不是分支体。
   - H1（销毁类查询里两个相邻 bool 写反）：**否**。只把 `Has<ActiveWorkspaceMarker>` 与 `Has<VisibleNativeSpaceMarker>` 对调 → 1385 全绿；删掉 `Option<&NativeFullscreenMarker>` 字段后再对调 → 也只红 2 条全屏测试。
   - H2（`readmit_fullscreen_window` 移除 `PreviousTiledStrip`）：**否**。删掉该移除 → 1385 全绿。
   - H3（`entities.remove(index)` 影响**别的**窗口的分组）：**否**。它只把已识别的那个窗口从桶里摘出，其他窗口的分组不受影响。
   - `freeze_workspace_windows` 里用 marker 取源索引那段：**否**。改成一律用条带索引 → 1385 全绿。
   - H4（`FullscreenReturn` 残留）：**无法复现**——该标记在本仓不存在，属尝试中新加的代码。
   - **整条分支停用**（`PendingWorkspaceSnapshot.fullscreen` 恒 `None`）：只红 2 条，且都是全屏返回本身——`fullscreen_exit_keeps_the_custom_column_width`、`fullscreen_membership_failure_retries_without_losing_the_source_index`。⇒ 对全屏以外的测试，这条分支**不产生任何可观测影响**。
   - **把门去掉**（`source.windows.first()` 无条件当全屏返回者）才会红，且红的正是与全屏无关的重新安置测试：`destroyed_space_tombstone_waits_for_source_display_topology_after_transient_omission`、`destroyed_user_space_rehomes_every_window_from_live_membership`、`repeated_space_destruction_preserves_pending_active_state`、`startup_fullscreen_exit_is_order_independent_when_space_events_share_a_frame`、`startup_fullscreen_exit_waits_for_live_space_membership_before_destroying_strip`、`unavailable_before_space_destroy_waits_in_source_then_rehomes`（6 条）。机制：分支体会把被销毁 Space 的**第一个窗口**从 `tiled_by_target` 桶里摘出，改走 `WindowDefaultsPending` 的新窗口接纳，而不是随 `move_layout_group` 一起挪走，那个窗口于是落不进目标条带。
   - **结论**：上一轮那 8 条的成因不是分支自身逻辑，而是**替换检测门时门失效**。用"窗口级事实"替代条带形状时，该事实必须对普通窗口判为**非全屏**；分支体本身除"返回"外无需额外保留任何行为。

## 计划（已实施）

1. ~~**先查清耦合 4**~~ ✅ 已查清，见上方耦合 4：分支只做"返回"，承重的是 `NativeFullscreenMarker` 门；H1/H2/H3 与 freeze 源索引均无瓜葛，H4 不可复现。实现时替代门必须对普通窗口判非全屏。
2. ✅ 窗口级事实 `NativeFullscreen`（窗口组件）。8 处形状判断改读它或系统拓扑：`display_viewport_changed`、`reconcile_frames`、`commit_window_frames`（两处）、`apply_window_positions`、`observe_external_window_geometry`、`settle_external_window_geometry`、`TiledStacking::paused`；另加 `finish_setup`（启动投影按 `topology.is_fullscreen(space)` 跳过全屏 Space）与 `detect_moved_windows`。
3. ✅ 进入 = 从所有条带摘掉 + 打标记，不再造临时 Space/条带；摘除是幂等的（同帧里别的阶段又给已标记窗口塞了列时会再摘一次）。
4. ✅ 退出在 `Last`：采纳 `ObservedWindowFrame`（系统还原的矩形）到 `Position/Bounds/DesiredWindowFrame/PresentedWindowFrame`，清 `NativeFullscreen`，插 `WindowDefaultsPending` + `FullscreenReturn`；下一帧走普通接纳。宽度只在这一路径取框宽，转 `WidthIntent::Absolute`。
5. ✅ 顶栏：`floating_windows` 纳入全屏窗口；`floating_by_space` 改按 `DeclaredSpace.observed` 归位；`reconcile_declared_space` 在读不可用时**保留**上一次的 `observed`（否则一次失败的扫描仍会丢窗口），窗口内顺序取跟踪顺序，不读扫描。
6. ✅ 删掉 `focus_from_native_fullscreen`；全屏时向西切焦点无反应（向东仍进全屏窗口）。读模型不依赖可能失败的扫描，所以顶栏图标不闪。
7. ✅ 删掉 `FullscreenReturnWidth`、`Column::Fullscreen`（连同各分支）、`NativeFullscreenMarker`、`LayoutStrip::fullscreen`/`is_fullscreen` 与销毁路径的全屏分支；读模型 `ColumnKind::Fullscreen` 保留。

## 验收

- ✅ `cargo test --workspace`（1382 + 133 条全绿）、`cargo fmt --all`、两套 clippy（`--all-targets`、`--no-default-features --locked`，均 `-D warnings`）干净。
- ⏳ 真机（需用户在桌面上验收）：全屏进出（回到原列、**动画**回去、宽度取系统还原框）、取消浮动、最小化恢复；顶栏图标不闪；全屏中"往西切焦点"无反应。退出动画的帧边界契约由 `fullscreen_exit_motion_is_derived_from_restored_state_not_a_snap` 与无动画对照覆盖，但真机观感仍需现场确认。

## 边界

- 不改读模型的 `ColumnKind::Fullscreen`（对外契约）。
- 不做"按比例保宽"：用户在本次裁决中明确只要数值。
- 决策细节见 [ADR 0016](../../../adr/0016-native-fullscreen-is-a-window-fact.md)。
