# 替身 Space 错位靠销毁重建收敛，不做迁移

> Status: Accepted. 2026-11-23.

替身的 Space 归属由它第一次 `orderFrontRegardless()` 上屏时的前台 Space 决定；engine 不传目标 Space，平台层也没有把窗口绑定到指定 Space 的接口，复用已有替身只会把它抬到前台而不会重新绑定。因此替身一旦贴错 Space，唯一可靠的收敛方式是在对账中读到实际归属、`dismiss` 该窗口并在目标 Space 重新 `present`。移动、`CanJoinAllSpaces` 与 Managed collection behavior 都被否决：前两者没有绑定点，后者既会让替身参与 Mission Control 与系统 Space 迁移，也违反既有的非 managed 呈现契约。

重建只在目标 Space 成为 Visible Space 时发生，后台期间保留待重建标记；单 tick 最多重建 2 个，同一窗口连续失败 3 次放弃本轮并记日志。矩形不一致分两级：先重写一次替身 frame，仍不一致才升级为销毁重建，避免 AppKit 夹紧造成销毁抖动。重建只重新 `present` 替身，不写真实窗口、不读 live frame，content 用缓存截图或 `Snapshot(None)`。

## 考虑过的方案

- **把替身窗口移动到目标 Space**：否决。平台层没有可用的绑定点；尝试用 `orderFrontRegardless()` 搬运依赖 WindowServer 的隐式规则，正是本次错位的根因。
- **改用 `Managed` collectionBehavior**：否决。它会让替身成为系统管理的普通窗口，重新进入 Mission Control 与 Space 迁移逻辑，并破坏 `RM-CAPTURE-001` 的 `managed=false` 契约。
- **加 `CanJoinAllSpaces`**：否决。那会让替身出现在所有 Space，比当前错误更糟。
- **在 `SpaceChanged` 事件里同步重建**：否决。事件路径不得观察自身或阻塞输入（ADR-0014），且此时 engine 的 current Space 尚未被下一次 tick 采纳。
- **把待重建表持久化**：否决。它属于呈现层的一次性意图，不是布局真值；daemon 重启应从真实布局重新收敛。

## 后果

- 错位的替身会先消失再在正确 Space 出现，允许出现一次短暂空白；放弃重建时保留无截图的 Snapshot 占位（含徽标）并记 `standin-space` 诊断。
- `EngineStandIns` 需要暴露「已呈现替身的 NSWindow number 与自有 frame」两项只读事实；Space 归属仍经既有 `spaces_of_window` 读取，不新增 SkyLight 直调。
- ADR-0011 的 category 表增加 `standin-space`；诊断级别保持五档不变，用户口中的 `warn` 落为 `Notice`。
- 本决策不改变 Window Chain、Slot Profile、Focus Owner、Layout Memory 或真实窗口的写入路径。

## Amendment（2026-12-10：替身直接跨 Space 搬移与后台零闪现创建，Item 213 Ticket 01）

macOS 27.0.1 (26A434) 实测修订：Spool 本进程自有的已上屏 `NSWindow`（`Borderless`、`hasShadow = true`、`level = normal`、`collectionBehavior = [.transient, .ignoresCycle]`，raw = 72）支持 `SLSMoveWindowsToManagedSpace(SLSMainConnectionID(), [wid], targetSpace)`，并可通过 `SLSCopySpacesForWindows(cid, 0x7, [wid])` 读回校验归属等于 `[targetSpace]`。仍然保持 `can_join_all_spaces = false`、`managed = false` 的单 Space 绑定不变量不变。

- 已上屏（`is_shown`）的替身窗口：`move_to_space` 直接调用 `SLSMoveWindowsToManagedSpace`（按 void 调用），并用 `SLSCopySpacesForWindows` 读回；读回精确等于 `[targetSpace]` 才返回 `true`，否则记录可见错误并返回 `false`。
- 后台 Space 零闪现新建序列（目标 Space 非当前活动 Space）：在屏外 `(-10000, -10000)` 创建替身并设 `alphaValue = 0.0` → 应用内容/chrome → `orderFrontRegardless()` → `SLSMoveWindowsToManagedSpace` + 读回校验 → `setFrame(targetRect)` → `alphaValue = 1.0`。禁止对未 `orderFront` 的隐藏窗口先搬后显：AppKit 在该窗口首次上屏时会把它拉回当前活动 Space。
- 搬移失败（SPI 失败或读回不等于 `[targetSpace]`）时，新创建的窗口立即 `retire`；daemon 侧自动回退到 `retire` + `PendingRebuild` 路径，不静默跳过也不把失败报成成功。
- 跨 Space 移窗与错位 Space 对账优先直接复用替身：保留截图与 chrome，不 `retire`，并发一条有界 `Notice`（`stand-in moved to target Space`）；失败再回退原有销毁重建。矩形不一致的两级收敛（先重写 frame，仍不一致才销毁重建）不变。

### 修订原因

早期结论「平台层没有可用的绑定点」已被 macOS 27.0.1 实测推翻；`Transient | IgnoresCycle` 单 Space 绑定与 `managed = false` 契约不变，直接搬移替换原「唯一可靠方式是销毁重建」的首选路径，`retire` + `PendingRebuild` 保留为失败兜底。

一致性：GLOSSARY 的 `Stand-In Space Reconcile` 已同步；ADR-0038 §5 的交叉限制已追加 Amendment。
