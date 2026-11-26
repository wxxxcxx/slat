# 01: 替身内容统一为截图

**需要构建：** 装上任何被停放的窗口时，Spool 都只在场上立一个带截图的替身，不再出现「只有图标」的第二种替身。容器小到低于最小约束时也照样显示同比例缩放的截图并持续刷新；截图权限被拒或抓取失败时，替身停在毛玻璃底板加应用徽标上，并如实记一条诊断。

**阻塞于：** 无（可立即开始）

**Status:** resolved

**Requires:** none

**Type:** task

- [x] `WindowTileState` 删掉 `IconOnlyProxy`，只剩 Normal、Centered、Snapshot Proxy 三态；装不下且低于最小约束时一律产出 Snapshot Proxy，仍带 `target_aspect_ratio` 与 `best_capture_size`。
- [x] `LayoutEffect` 删掉 `IconProxy`，`prepare_effect` 的代理分支只剩「present 截图内容 + `register_snapshot`」与 `dismiss` 两类。
- [x] `StandInContent` 删掉 `IconOnly` 取值，只保留 `Snapshot(Option<WindowScreenshot>)`；`ManagedStandIns` 中 `PermissionDenied` / `Unavailable` 并入无截图路径（留旧帧或仅徽标）并记诊断，不再 `present(IconOnly)`。
- [x] 任意代理态都注册截图 target；小容器与其余代理态一样按 `snapshotRefreshIntervalMs` 节流，不额外降频。
- [x] 删除 `LayoutConfig.iconOnlyThreshold`、配置解析里的对应字段、README 配置表示例与相关测试；既有 `config.lua` 残留该全局变量时静默忽略，整份配置不回退。
- [x] 确定性测试：低于最小约束的小容器评估为 Snapshot Proxy（不再有 Icon-Only），并带 `target_aspect_ratio` 与 `best_capture_size`；任意代理态都注册截图 target；权限被拒后内容为无截图且记诊断；旧帧在新帧到达前保留。
- [x] 确定性测试：配置里残留 `iconOnlyThreshold` 时其余字段照常生效、配置不回退到默认。
- [x] 更新 `.scratch/rust-core-rewrite/test-ledger.toml`：把删除或改名的 icon-only 测试在同一次提交里登记，并写明可执行替代 evidence。
- [x] 修订 `docs/agents/real-machine-regression.md` 中 `RM-CAPTURE-001` 对 Icon-Only 的**方法/Pass 文字**，改为三态模型（Normal / Centered / Snapshot Proxy）加徽标可见性的表述（本轮 docs 提交已改写 Pass 文案，实现提交后复核与代码一致）；人工视觉观察仍归 `standin-space/03`，本票不做人工签核。
- [x] 改写 System probe 中对 `IconOnlyProxy` 状态的断言（probe 是代码）：匹配三态模型并保留徽标可见性断言。Probe 引用了本票删除的 `IconOnlyProxy`，01 落地后不改它 probe 将无法编译，因此这条归 01 所有。（现有 probe 没有徽标可见性断言；按票 02 第 7 条，徽标相关断言归 02，本票只把状态断言改成三态。）
- [x] `scripts/real-machine-regression` 的 runner registry 里 `four-state` 字样属代码，与 probe 断言一起由票 01/02 的实现顺带改齐；`scripts/check` 的 runbook 逐字比对届时随之更新。本轮 docs 提交不动 runner registry，`RM-WRITE-001` 标题因此保持原文。（已同时改 runner registry 与 runbook 的 `RM-WRITE-001` 标题/Capability/Method/Pass。）
- [x] 真机项（实现提交后执行）：按 `docs/agents/commit-workflow.md` 运行 `RM-CAPTURE-001`，并在 `## Answer` 记录 run ID 与结果；缺少 `screen-recording`、`skylight`、`accessibility` profile 时记 `BLOCKED` / `environment-blocked`，不得写成 PASS。**曾 environment-blocked**：在 `ff8f6fa0` 上运行两次均 `FAIL`（AX 通知集合为空；同环境 `RM-AX-001` 同样 `FAIL`）。AX 前置与徽标修复后，在 `054f7da3` 上 `2026-11-24 10:16` 连跑两次均 `PASS`（run `20261124T101601-73087`、`20261124T101621-73479`）。
- [x] `cargo test -p spool-domain`、`cargo test -p spool-daemon`、`cargo test -p spool-platform` 与受影响下游通过。
- [x] `./scripts/check` / `./.githooks/pre-commit`：按 owner 指示本票与提交环节均不运行，留到整个 spec 收尾统一跑；未写成通过。

## Answer

### 改动摘要

运行时提交 `ff8f6fa0`（`feat(standin): unify stand-in content on snapshots`，工作树干净）：

- **三态模型**：`WindowTileState` 删除 `IconOnlyProxy`，只剩 Normal / Centered / Snapshot Proxy；`LayoutEffect` 删除 `IconProxy`。装不下且低于最小约束的容器一律产出 `SnapshotProxy`，仍计算 `target_aspect_ratio`、`best_capture_size` 与离屏停放矩形。
- **统一截图内容**：`prepare_effect` 的代理分支只剩 `present(Snapshot(None)) + register_snapshot` 与 `ParkedRealWindow` 的 `dismiss`；任意代理态都注册截图 target，沿用 `snapshotRefreshIntervalMs`，没有额外降频。
- **无截图路径**：`StandInContent` 只保留 `Snapshot(Option<WindowScreenshot>)`。`PermissionDenied` 与 `Unavailable` 都改为 present `Snapshot(None)`：有旧帧由平台保留，没有旧帧就是毛玻璃底板 + 徽标，不再切换到渲染态。`PermissionDenied` 继续记 Error 诊断；`Unavailable` 沿用既有 Debug 诊断（生产 `is_enabled` 过滤 Debug，这条保持原行为，未引入每 500ms 的 Notice 噪声）。`SnapshotWorkerEvent::Unavailable` 因此移除了无人读取的 `reason` 字段，reason 仍写入诊断字段。
- **配置**：删除 `LayoutConfig.icon_only_threshold`、解析字段与 `default.lua` 对应行；残留的顶层 `iconOnlyThreshold` 按未知全局静默忽略，整份配置不回退。README 配置样例在先前 docs 提交里已无该字段。
- **probe / runbook / 账本**：System probe 的小容器断言改为 Snapshot Proxy（常规容器与小容器都带 ratio/capture size）；runner registry 与 runbook 的 `RM-WRITE-001` 标题/Capability/Method/Pass 改为 three-state；`test-ledger.toml` 登记两个改名测试（旧名→新名）与可执行替代 evidence。
- **范围边界**：徽标几何（居中定比、48pt、可见性）与徽标 probe 断言归票 02，本票未实现；`standin-space` 票未触碰。

### 确定性命令与结果

相关 crate 与下游（迭代期，未跑 workspace 全量）：

- `cargo test -p spool-domain` → 187 passed（`layout::tests` 中两个 icon-only 测试改名为 `snapshot_proxy_uses_the_container_ratio_and_offscreen_anchor`、`a_small_container_proxy_presents_snapshot_content_and_registers_capture`）
- `cargo test -p spool-daemon` → 235 passed（新增 `a_denied_refresh_keeps_the_existing_standin_and_reports_no_new_frame`；`permission_denial_degrades_in_place…` 改为断言 `Snapshot(None)`）
- `cargo test -p spool-config` → 27 passed（新增 `a_leftover_icon_only_threshold_is_ignored_without_reverting_the_config`）
- `cargo test -p spool-platform` → 57 + 16 passed（含 `spool-system-probe` 编译）
- `cargo test -p spool-cli -p spool -p spool-testkit` → 3 + 1 + 18 passed
- `cargo fmt --all -- --check` → 通过；`cargo clippy -p spool-domain -p spool-daemon -p spool-config -p spool-platform --all-targets -- -D warnings` → 无 warning
- `./scripts/check`、`./.githooks/pre-commit`、`cargo test --workspace`、`swift test --package-path .`：**按 owner 指示本票均未运行**，留到整个 spec 收尾统一跑；本 Answer 不把它们写成通过。

测试数量增减：spool-config +1、spool-daemon +1；spool-domain 数量不变（两处改名）。

### 真机边界

- 干净提交 `ff8f6fa0`、`dirty = false`、macOS 27.0.1 (26A434)、arm64。preflight：`accessibility = PASS`、`screen_capture = PASS`，`multi_display` / `active_multi_space` / `display_move_targets` = `BLOCKED`（单显示器）。
- `RM-CAPTURE-001`（desktop-disruptive）run `20261123T201904-13549`：`FAIL`，duration `7.852s`，reason `AX window notification set mismatch: expected {appeared, minimized, moved, resized, restored, vanished}, got {}`。重跑 run `20261123T201934-13941`：同样 `FAIL`（`7.346s`）。
- 归因：同环境 `RM-AX-001` run `20261123T201954-14134` 也在同一 AX 通知前置条件上 `FAIL`（`7.331s`，通知集合为空），失败发生在 `probe_window_writes` 之前、未进入本票改动的三态断言；因此这是本会话无法投递 AX window notification 的 **environment-blocked**，不是本提交的回归。`RM-CAPTURE-001` 保持未勾选，**不记 PASS**。
- 受本票影响的另一个真机 case `RM-WRITE-001`（probe 三态断言已改）本票未执行，登记为 `待人工验收`。
- 人工视觉观察（徽标外观、Space 场景）仍归 `standin-space/03` 与票 02。
