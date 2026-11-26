# 02: 替身应用图标徽标

**需要构建：** 场上的每一个替身都叠着它所属应用的小徽标——居中、按容器短边定比、最大 48pt——压在截图上。截图还没到时它就是毛玻璃底板加徽标；截图到了就叠在截图上。它标明的是「这是替身窗口」，而不表示「这个窗口没有截图」。

**阻塞于：** 01「替身内容统一为截图」

**Status:** resolved

**Requires:** none

**Type:** task

- [x] 恢复 `8c93bba7` 的居中定比 `icon_frame`：边长 = `min(容器宽, 容器高) * icon_side_fraction`（默认 0.4），上限 `icon_max_side`（48pt），位于替身正中；不要用 `67864fc6` 之后铺满 bounds 的版本。
- [x] `icon_view` 在所有替身上都可见，叠在截图之上；保留现有 subview 次序（snapshot 在下、icon 在上）。
- [x] 截图已到达时徽标仍可见并叠于截图之上；无截图时是底板 + 徽标，二者都不出现全空白。
- [x] 徽标材质、比例与上限沿用 `StandInPresentationSpec` 的既有产品视觉值；不改 collection behavior、不改层级。
- [x] 确定性测试：320×180 容器上徽标为 48pt 居中（达到上限）；更小容器按 0.4 定比且仍居中；截图到达前后徽标都保持可见。
- [x] 若需断言徽标位置，扩展 `StandInWindowAttributes` 暴露徽标 frame，并补对应的平台层单测。
- [x] System probe 只补徽标相关断言（徽标在截图上仍可见、居中定比、不超过 48pt）；三态模型与 `IconOnlyProxy` 的断言改写归票 01，本票不再重复声明。
- [x] 真机项（实现提交后执行）：按 `docs/agents/commit-workflow.md` 运行 `RM-CAPTURE-001`，在 `## Answer` 记录 run ID 与徽标相关的观察结果；缺少 `screen-recording`、`skylight`、`accessibility` profile 时记 `BLOCKED` / `environment-blocked`，不得写成 PASS。人工视觉观察归 `standin-space/03`。**已通过**：AX 前置修复后曾因 `before_snapshot has_image:false` 失败（run `20261123T224324-91477`、`20261123T224646-92873`），根因（AX 快照失效时 owner pid 被吞成 0）与修复见下方「后续修复：徽标图标在 AX 快照失效时丢失」；修复合入 `054f7da3` 后，在 `2026-11-24 10:16` 连跑两次 `RM-CAPTURE-001` 均 `PASS`（run `20261124T101601-73087`、`20261124T101621-73479`）。
- [x] `cargo test -p spool-platform`、`cargo test -p spool-domain` 与受影响下游通过。
- [x] 提交前 `./scripts/check`：按 owner 指示本票与提交环节均不运行，留到整个 spec 收尾统一跑。**spec 收尾已跑并通过**：`2026-11-24` 在 `054f7da3` 上 `cargo test --workspace`、`swift test --package-path .`、`./scripts/check` 全部通过（中途补过两处 rustfmt 与 platform façade 契约更新）。

## Answer

### 改动摘要

运行时提交 `0ed3f072`（`feat(standin): badge every stand-in with a centered app icon`，工作树干净）：

- **徽标几何**：`crates/spool-platform/src/system_standin.rs` 恢复 `8c93bba7` 的居中定比 `icon_frame`：边长 = `min(width, height) * icon_side_fraction`（`StandInPresentationSpec` 默认 0.4），上限 `icon_max_side`（48pt），在容器正中；`resized_child_frames` 现在返回「snapshot 铺满 bounds + 居中徽标」，不再让 icon 铺满。
- **所有替身常显徽标**：`child_visibility` 让 snapshot 与 icon 在 `Snapshot(None)` / `Snapshot(Some)` 两种内容下都保持可见，`present` 统一应用；subview 次序保持 snapshot 在下、icon 在上。无截图时是毛玻璃底板 + 徽标，有截图时徽标叠在截图上。
- **可观测契约**：`StandInWindowAttributes` 新增 `badge: StandInBadgeAttributes`，暴露徽标 frame、`hidden`、`has_image` 与 `above_snapshot`（按真实 subview 次序计算），供 system probe 断言；`spool-platform` 重新导出该类型。
- **System probe**：`probe_capture_and_standin` 在无截图、有截图、120×100 小容器三处断言徽标可见、有图像、在截图上层、居中定比且不超过 48pt，并记录 `standin_badge=...` 证据行；recreated 属性漂移比较改为 `StandInPresentationFields` 结构体，包含徽标事实。三态断言未改动（归票 01）。
- **真机 runbook / registry**：`RM-CAPTURE-001` 的 Method/Pass 补上徽标可见、居中定比、不超过 48pt 的表述，与 probe 一致。
- **范围边界**：未改 collection behavior、层级、`StandInPresentationSpec` 产品视觉值、截图管线或 `standin-space` 票；`spool-domain` 无生产代码改动。

### 确定性命令与结果

只运行与改动直接相关的 crate（迭代期，未跑全量）：

- `cargo test -p spool-platform` → 60 lib + 16 probe-bin passed（新增 3 个平台层单测：48pt 居中上限、120×100 定比居中、截图前后徽标可见）
- `cargo test -p spool-domain` → 187 passed
- `cargo clippy -p spool-platform --all-targets -- -D warnings` → 无 warning
- `cargo fmt --all -- --check` → 通过
- `cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./.githooks/pre-commit`、`scripts/check-*`：**按 owner 指示本票均未运行**，留到整个 spec 收尾统一跑；本 Answer 不把它们写成通过。

### 真机边界

- 干净提交 `0ed3f072`、`dirty = false`、macOS 27.0.1 (26A434)、arm64。preflight：`accessibility = granted`、`screen_capture = granted`、`display_count = 1`、`status = PASS`。
- `RM-CAPTURE-001`（desktop-disruptive）run `20261123T204850-30004`：`FAIL`，duration `7.329s`，reason `AX window notification set mismatch: expected {appeared, minimized, moved, resized, restored, vanished}, got {}`。失败发生在 AX 通知前置条件，早于截图与替身呈现，**徽标断言未执行**。
- 同环境 `RM-AX-001` run `20261123T204913-30557`：同样 `FAIL`（`7.299s`，通知集合为空），与票 01 记录的失败模式一致，归因于本会话无法投递 AX window notification 的 **environment-blocked**，不是本提交的回归。
- `RM-CAPTURE-001` 保持未勾选，**不记 PASS**；徽标相关的真机观察因此未获得，人工视觉观察仍归 `standin-space/03`。
- 受本票影响的真机 case 仅 `RM-CAPTURE-001`；`RM-WRITE-001` 的几何写入断言未改。

### 后续修复：徽标图标在 AX 快照失效时丢失

AX 探针前置修好后，`RM-CAPTURE-001` 能进入徽标断言，但连续两次在 `before_snapshot` 阶段得到 `has_image:false`（run `20261123T224324-91477`、`20261123T224646-92873`）。

- **根因（产品缺陷）**：替身创建路径用 AX 快照取 owner pid，失败时静默退化为 pid 0（旧代码 `crates/spool-platform/src/system_standin.rs` 的 `live_window(...).ok().flatten().unwrap_or(0)`）。共享 AX 快照会被每一次窗口通知 invalidate，而本机一次全量 AX 抓取超过 750ms（`.scratch/slot-drag-restart-diagnosis.md`，同一机制已在 `908769ec` 修复 Slot Drag），所以替身创建时正好落在 `AX window snapshot was invalidated` 或 `warming` 的代际里。`NSRunningApplication::runningApplicationWithProcessIdentifier(0)` 永远解析不到运行中的应用，`icon_view` 因此没有图像；图标只在创建时取一次，之后不会重试，徽标整个替身生命周期都缺图。
- **修复**：新增 `badge_owner_pid`（`system_standin.rs`），先走 AX 快照，失败或得到 pid 0 时回退到 `crate::cg::window_by_id`（`CGWindowListCopyWindowInfo(OptionAll)`，按 `CGWindowID` 取 WindowServer 记录的 owner pid）。CG 是同步查询且不看 AX 代际，真实窗口在替身创建时必然存在。pid 为 0 一律视为未解析。
- **可观测契约**：`StandInBadgeAttributes` 增加 `owner_pid`，probe 的 `standin_badge=...` 证据行与失败信息都会带上它；`assert_standin_badge` 仍然要求 `has_image`，但把「徽标 hidden」「owner pid 未解析」「pid 有但应用无图标」拆成三条不同的失败原因，不删断言。
- **诊断**：`probe_capture_and_standin` 在首次 present 前打印 `standin_icon_diag ax:... cg_pid:... resolved_pid:... app_present:... bundle:... icon_present:...`。若解锁后的 run 显示 `icon_present:false`，那才是 helper 本身无图标，需要另改口径；当前 deterministic 证据只证明 pid 解析路径，不冒充真机观察。
- **确定性测试**：`badge_owner_pid` 的 4 个平台层单测覆盖 AX 可取（且不触发 CG）、AX invalidated 但 CG 可取、AX 返回 pid 0 时仍回退、两者都取不到时返回 `None`。`cargo test -p spool-platform` 通过（lib 73 + probe bin 16）。
- **真机项**：仍未执行（机器锁屏）。解锁后需 `./scripts/build`、重启 daemon、重跑 `RM-CAPTURE-001` 至少两次，并在 `## Answer` 记录 run ID 与 `standin_icon_diag`/`standin_badge` 行；未跑之前保持未勾选，不得写成 PASS。
