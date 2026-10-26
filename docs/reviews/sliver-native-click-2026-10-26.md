# Hotzone 移除后的 visible-sliver 原生点击验收（2026-10-26）

## 结论

**PASS。** 在 `main@d19e99946fee5b1c83dfa4f6bcd271f4f93439c0` 上，通过真实
`CGEventPost(kCGHIDEventTap)` 在 `(1917, 540)` 向 FlClash 窗口 `28937`
的右边缘 5 px visible sliver 发送左键按下与抬起。点击后该窗口从
`state.focused=false` 变为 `state.focused=true`，CGWindowList 实测可见宽度从
**5 px 变为 783 px**；其余 6 个受管窗口仍为 `present=true`，没有发现 Spool
边缘输入拦截。

该结论不是截图 PASS。验收依据是真实 CGEvent 注入，以及 Spool window/layout、
CGWindowList、AX focused-window 和 permission preflight 的结构化 inspect 证据。

## 基线、环境与清理状态

| 项目 | 值 |
| --- | --- |
| 基线 / 开始与结束 HEAD | `d19e99946fee5b1c83dfa4f6bcd271f4f93439c0`（`Merge branch 'wxxxcxx/remove-hotzones'`） |
| hotzone 删除提交 | `78d9bcfba2171112a881d8d2efc130a5deda6697`（`Remove screen-edge hotzones`） |
| 分支 | `main` |
| 目标 | FlClash，window `28937`，pid `53480`，Space 1，display 2 |
| 点击坐标 | `(1917, 540)`，global y-down；位于 5-point 右边缘 sliver，避开菜单栏与 Dock |
| 测试服务 | 直接运行 `./target/debug/spool service run`，pid `23747`，未使用 launchd / LaunchAgent |
| 构建 | `cargo build -p spool` 成功；binary SHA-256 `5a87103e669dfef238ee9c836ffe74775c0bce6cda24f08b9512f99326e89e09` |
| 配置 | config SHA-256 `b137a9ee7c7cef0ba5262cdf02cd0913030ce8d69a8a1d919da86d093b8f662d`，验收前后一致 |
| TCC | `CGPreflightPostEventAccess=true`、`AXIsProcessTrusted=true`、`CGPreflightScreenCaptureAccess=true` |
| SIP | 验收时 `csrutil status` 为 `enabled`，未为测试关闭 SIP |
| 源码清理 | 测试服务已 `SIGTERM`，pid `23747` 不存在；最终 `git status` 仅保留原有 `M src/manager/windows.rs` |
| 配置清理 | 未留下 LaunchAgent；测试配置哈希在验收前后未变 |

真实点击前，当前 source tree 已包含预先存在、未提交的
`src/manager/windows.rs` focus-without-raise 小修，因此用于真机测试的二进制包含
该现场状态。hotzone 删除与 visible-sliver 主路径仍来自 HEAD `d19e999`；该未提交
修改不属于本次文档归档，不应合入本 docs 提交，也未在验收过程中被修改、还原、
暂存或提交。

## 点击前状态

- Display bounds：`(x=0, y=0, w=1920, h=1080)`（global y-down points）。
- Native usable frame：`(x=0, y=0, w=1920, h=1049)`（Cocoa global y-up points）。
- CGWindowList 实际 frame：`(x=1915, y=39, w=783, h=1033)`，窗口只露出右侧
  **5 px**。
- Spool desired / presented / observed frame 一致：
  `(x=1911, y=35, w=791, h=1041)`；realization `confirmed=true`。
- Spool state：`focused=false`、`present=true`、`on_screen=true`。
- 点击点处 layer-0 窗口从前到后为 `28937` FlClash、`28917` Termius、
  `28881` Telegram、`30754` Google Chrome；因此 FlClash 拥有该原生像素。

## 点击与结果

- 工具为编译后的 Swift helper，使用
  `CGEvent(mouseEventSource: ..., mouseType: .leftMouseDown/.leftMouseUp, ...)`
  并调用 `post(tap: .cghidEventTap)`。
- Down posted at `2026-10-26T13:00:55Z`，up posted at
  `2026-10-26T13:00:56Z`；`CGPreflightPostEventAccess=true`。
- 点击后 Spool state：`focused=true`、`present=true`、`on_screen=true`。
- 原生 AX inventory 对目标应用返回 `inventory.AXFocusedWindow` 的 `status=value`；
  同一目标应用/标题的唯一匹配原生窗口为 id `28937`。
- Spool frame 变为 `(x=1125, y=35, w=791, h=1041)`，desired / presented /
  observed 一致，且 realization `confirmed=true`。
- CGWindowList 实际 frame 变为 `(x=1129, y=39, w=783, h=1033)`，可见宽度
  **783 px**；相比点击前 5 px，窗口被完整揭示。
- CG layer-0 顺序中目标由 index `5` 变为 index `2`，反映 focus/reveal。
- 其他 6 个受管窗口均在点击后保持 `present=true`：`31235` Ghostty、
  `31205` Ghostty、`29569` Orca、`28917` Termius、`28881` Telegram、
  `30754` Google Chrome。

## Hotzone 与源码证据

- `git show --stat 78d9bcf` 显示移除覆盖 config、deck input、ECS mouse、events、
  layout 和 platform input。
- 当前源码搜索未发现运行时 `HotzoneClick` 或 edge-input 分支；唯一命中是回归测试
  名称 `removed_edge_input_setting_is_absent_from_defaults_and_has_no_effect`。
- `src/platform/input.rs` 的 `LeftMouseDown` 路径转发 `Event::MouseDown` 后返回
  `false`，事件没有被吞掉，因此可继续到达原生窗口。
- 完整 service 日志未归档；本轮只保留支撑 PASS 的最小结构化证据，未归档约 1 MB
  native inventory、约 164 KB 日志或无关窗口大文件。

## 原始证据

以下文件均为源证据的逐字节副本，位于
[`evidence/sliver-native-click-2026-10-26/`](evidence/sliver-native-click-2026-10-26/)：

| 文件 | 内容 |
| --- | --- |
| [`summary.json`](evidence/sliver-native-click-2026-10-26/summary.json) | 机器可检查的 verdict、断言、目标前后 frame/focus、权限和环境 |
| [`click-post.json`](evidence/sliver-native-click-2026-10-26/click-post.json) | CGEvent 坐标、tap、时间戳与 preflight |
| [`cgwindows-before.json`](evidence/sliver-native-click-2026-10-26/cgwindows-before.json) | 点击前 CGWindowList 顺序与 frame |
| [`cgwindows-after-final.json`](evidence/sliver-native-click-2026-10-26/cgwindows-after-final.json) | 点击后 CGWindowList 顺序与 frame |
| [`window-28937-spool-before.json`](evidence/sliver-native-click-2026-10-26/window-28937-spool-before.json) | 点击前 Spool window state / geometry |
| [`window-28937-spool-after.json`](evidence/sliver-native-click-2026-10-26/window-28937-spool-after.json) | 点击后 Spool window state / geometry |
| [`layout-before-click.json`](evidence/sliver-native-click-2026-10-26/layout-before-click.json) | 点击前 layout 与 7 个受管窗口 presence |
| [`layout-after.json`](evidence/sliver-native-click-2026-10-26/layout-after.json) | 点击后 layout 与 7 个受管窗口 presence |
| [`native-focus-evidence.json`](evidence/sliver-native-click-2026-10-26/native-focus-evidence.json) | 原生 AX focused-window 与目标匹配证据 |
| [`preflight-final.json`](evidence/sliver-native-click-2026-10-26/preflight-final.json) | TCC / CGEvent / screen-capture preflight |
| [`source-hotzone-search.txt`](evidence/sliver-native-click-2026-10-26/source-hotzone-search.txt) | 当前源码 hotzone/edge-input 搜索输出 |
