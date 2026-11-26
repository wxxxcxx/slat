# 02: 黄点最小化真实窗口

**需要构建：** 把 01 画出的黄点接上真实窗口的最小化：能力可用时启用；点击后直接 `AXMinimized = true`（既有 `WindowWriting::minimize`），失败再 `AXPress(AXMinimizeButton)`；进入宽限期，收到 `Minimized`/`Restored` 或超时后收敛。最小化不需要 reveal。

**阻塞于：** 01「替身控件带、悬停显形与红点关闭」

**Status:** ready-for-human

**Requires:** none

**Type:** task

## 验收

- [x] 黄点的能力映射接线：`AXMinimizeButton`（element + `AXPress` + `AXEnabled`）或 `AXMinimized` settable 任一成立即 available；disabled 时置灰不可点；都缺失时隐藏黄点，红/绿按剩余顺序左对齐（复用 01 的布局函数）。
- [x] 点击派发 `StandInControlAction::Minimize`：直接调 `WindowWriting::minimize`（`AXMinimized=true`）；失败时尝试 `AXPress(AXMinimizeButton)`（需要把按钮元素读取/按下封装到 `spool-platform`）；若仍失败且原因指向 app 未激活，可 `activate_application`（不 reveal）后重试一次，仍失败记 Error。不 reveal、不 place 真实窗口。
- [x] 动作前插入 Control Action Grace：宽限期内该窗口的布局写入被丢弃；`Minimized` 或 `Restored` 清除；超时 1.5s 清除并记 `Notice`；清除后 mark dirty。
- [x] 最小化后 `is_layout_writable()` 为 false，既有 reconcile 把窗口移出 Space，`retain_managed_standins` dismiss 替身；hover/menu/pressed/pending/能力缓存一并清理。恢复（`AXWindowDeminiaturized` → `Restored`）后由既有成员对账重新加入；若仍装不下，重新生成替身并重新探测能力。
- [x] 黄点在 hover/按下的视觉与 01 的控件簇一致；value 不额外引入平台视觉常量。
- [x] 确定性测试：能力可用 → 派发一次 minimize 且不触发 focus/activate；禁用/不可用 → 不派发；`Minimized` 后替身 dismiss 与状态清理；超时清除并诊断；宽限期抑制该窗口的 `place/park`；恢复后重新加入/重建替身走既有路径；pointer 路径零 AX 读。
- [x] `cargo test -p spool-domain -p spool-daemon -p spool-platform` 通过；提交前按 AGENTS.md 跑完整确定性套件（本票不跑真机）。
- [ ] 真机行为项（待人工验收）：Chrome / Telegram / Notes 替身上点黄点后真实窗口进入 Dock，替身消失；从 Dock 恢复后窗口回到 Spool 布局（仍装不下则替身重建）；无窗口写抖动、无 Space 误切。未运行前不写 PASS。

## Answer

**实现：**

- `crates/spool-daemon/src/engine_host/standin_controls.rs`：`is_wired` 纳入 Minimize（黄点从 01 的禁用态变为可点）；`dispatch_standin_control` 为 Minimize 走独立分支——不 reveal、不 `place`、不 `activate`，直接 `WindowWriting::minimize`。平台拒绝（`WindowWriteError::Platform`）时经共享的 `activate_in_visible_space(..., Pointer)` 守卫（ADR-0026 的实时 `spaces_of_window` + Visible Space 判据，失败即放弃）再重试一次；`WindowNotFound`/`AccessibilityDenied` 不重试。仍失败按 `standin control action`（action=activate/press）记 Error。`ControlActionGrace` 对 minimize 沿用 1.5s；`Minimized`/`Restored` 事实清除 grace 并 mark dirty（01 已有机制）。抽屉里只保留 close/minimize 共用的 1.5s，全屏的 4s 留给 03。
- `crates/spool-platform/src/system_window_writer.rs`：`minimize` 先写 `AXMinimized=true`，失败再按窗口的 `AXMinimizeButton`；两者都失败时把 attribute 原因与按钮 AX 错误合并为一条 Platform 错误，保留诊断里的 AXError 数字。
- 测试：新增 6 个 daemon 确定性测试（成功派发且零窗口写、disabled/missing 不派发且 missing 隐藏、拒绝后激活重试一次、激活被拒记 Error、超时 Notice、Minimized 后 dismiss/清状态与 Restored 后重建并重探能力）。黄点测试坐标由 `standin_control_cluster` 的命中矩形推导，不再手算 inset。更新 01 的两处断言：控件簇里 minimize 现在为 enabled；`close` 缺失时按钮左移，旧坐标现在落在合法的最小化按钮上（只断言 close 不派发）。

**测试（最终代码树）：**

```shell
cargo fmt --all
cargo test -p spool-domain -p spool-config -p spool-platform -p spool-daemon
# spool-config 35 passed; spool-daemon 321 passed; spool-domain 222 passed;
# spool-platform 100 passed; 另 40 个 bin/doc 测试通过
```

未运行（按 owner 范围）：`swift test`、`./scripts/test-fast|test-contract|test-e2e`、`./scripts/check`、`./scripts/test-system`。

**w-code-review 修复项：**

- 规范轴：测试里的 `YELLOW_LIGHT`/`yellow light` 命名违反 GLOSSARY（替身控件不得称 Traffic Lights），改为 `minimize_control_center` / minimize control 措辞；minimize 重试用 `activate_in_visible_space` 满足 ADR-0026 的激活 Space 不变式，不再直接调 writer；删除为 03 预埋的 Fullscreen 4s 死分支（回到单一 1.5s）；合并 `dispatch_minimize` 重复的错误上报；测试坐标改由纯布局函数推导。
- 规格轴：补 minimize 超时清除 + Notice 诊断的确定性测试；platform 两段式失败不再丢弃 AXPress 的 AXError；重试条件收窄为 `Platform`（window 消失/权限拒绝不激活）。

**真机验证步骤（待人工验收，未运行）：**

1. Chrome / Telegram / Notes 替身：黄点 hover 与红点同款；单击后真实窗口进入 Dock、替身消失、无重新 park 抖动。
2. 从 Dock 恢复：窗口回到 Spool 布局；仍装不下时替身重建，hover 后黄点仍可点。
3. 最小化期间不切 Space、不抢焦点；`standinControls.enabled = false` 时行为与 01 前一致。
