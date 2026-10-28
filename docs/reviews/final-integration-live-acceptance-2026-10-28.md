# Spool 本轮最终联合真机验收报告

- 日期：2026-10-28（Asia/Shanghai）
- 工作区：`/Users/W/Workspace/Personal/spool`
- HEAD：`63144523fdb084cc492eb23904b06662b238954e`
- 基线配置 SHA-256：`5aa23c4965b15927748058ee7419e4f8e5c67930dd8117abf76901c88655726f`
- 最终配置 SHA-256：同基线，逐字节 `cmp` 一致
- 最终 Git：仅既有 `M src/manager/windows.rs`
- 归档说明：本文是已执行真机验收的历史归档，不表示本轮重新运行了真机测试；原始报告与轻量证据见 [`docs/reviews/evidence/final-integration-2026-10-28/`](evidence/final-integration-2026-10-28/)。
- 最终 service：PID `59379`，启动时间 `2026-10-28 08:13:28 +0800`，二进制 `/Users/W/Workspace/Personal/spool/target/debug/spool`，`spool ready startup_ms=134`，布局 presentation `ready`

## 总览

| 必测项 | 结论 | 摘要 |
| --- | --- | --- |
| A 完整静态验证 | **PASS** | fmt、workspace tests、clippy、diff、status 全通过 |
| B `window width` 正式 CLI | **PASS** | help 契约、cycle/grow/shrink、100%/下限 no-op、相邻列 x、恢复均通过 |
| C fresh Tabs pin focus memory | **PASS** | pin 后未 `tabs next`，两轮 East→West 均回 remembered second |
| D Column Tabs tooltip | **PASS** | true 显示并切换标题；false 等 8 秒无气泡；frame 不变 |
| E 主 Bar 自定义 | **PASS** | hot reload、视觉/窗口 bounds/tooltip/按下态/拼写错误拒绝均通过 |
| 多显示器 | **UNAVAILABLE** | 只有一台物理 Display |
| 真实 `alt+h/alt+l` 注入 | **未计 PASS（环境限制）** | CGEvent 热键注入不可靠；C 使用同一 typed focus CLI |

## A. 完整静态验证

证据：
- [`logs/A-fmt-check.txt`](evidence/final-integration-2026-10-28/logs/A-fmt-check.txt)：`cargo fmt --all -- --check` exit 0
- [`logs/A-cargo-test-workspace.txt`](evidence/final-integration-2026-10-28/logs/A-cargo-test-workspace.txt)：`cargo test --workspace` exit 0；主 target `2175 passed, 2 ignored`，其余 targets `24 + 10 + 104 + 7` passed，0 failed
- [`logs/A-cargo-clippy-workspace-all-targets.txt`](evidence/final-integration-2026-10-28/logs/A-cargo-clippy-workspace-all-targets.txt)：`cargo clippy --workspace --all-targets -- -D warnings` exit 0
- [`logs/A-git-diff-check.txt`](evidence/final-integration-2026-10-28/logs/A-git-diff-check.txt)：exit 0
- [`logs/FINAL-git-status.txt`](evidence/final-integration-2026-10-28/logs/FINAL-git-status.txt)：只有 ` M src/manager/windows.rs`

## B. `window width` 正式 CLI

### CLI 契约 PASS

构建后：
- [`cli/new-window-width-help.txt`](evidence/final-integration-2026-10-28/cli/new-window-width-help.txt)：显示 `cycle`、`grow`、`shrink`
- [`cli/new-window-width-grow-help.txt`](evidence/final-integration-2026-10-28/cli/new-window-width-grow-help.txt)：说明按 viewport ratio step 增长，100% 停止且不循环
- [`cli/new-window-grow-help.txt`](evidence/final-integration-2026-10-28/cli/new-window-grow-help.txt)：`window grow` 的 axis 只有 `height`
- [`cli/new-window-grow-width-probe.txt`](evidence/final-integration-2026-10-28/cli/new-window-grow-width-probe.txt)：`window grow width` exit 2，`possible values: height`

### 真机数值 PASS

测试窗口 Orca `34310`，列内容宽度 baseline `1283`，右邻 Telegram `28881` baseline x `1287`。每一步均等到 desired=observed、`confirmed=true`。

| 操作 | intent | effective/observed width | 右邻 x |
| --- | --- | ---: | ---: |
| baseline | `Absolute(1283)` | 1283 | 1287 |
| cycle | `ViewportRatio(0.75)` | 1434 | 1438 |
| cycle | `ViewportRatio(1.0)` | 1912 | 1911 |
| grow at 100% | `ViewportRatio(1.0)` | 1912 no-op | 1911 |
| grow again | `ViewportRatio(1.0)` | 1912 no-op | 1911 |
| shrink 1 | `0.9` | 1721 | 1725 |
| shrink 2 | `0.8001046` | 1530 | 1534 |
| shrink 3 | `0.7002092` | 1339 | 1343 |
| shrink 4 | `0.6003138` | 1148 | 1152 |
| shrink 5 | `0.5004184` | 957 | 961 |
| shrink 6 | `0.4005230` | 766 | 770 |
| shrink 7 | `0.33` | 631 | 635 |
| shrink 8 | `0.33` | 631 no-op | 635 |
| shrink 9 | `0.33` | 631 no-op | 635 |
| restore | `Absolute(1283)` | 1283 | 1287 |

计算 step 为 `0.10 × 1912 = 191.2pt`，实测取整与结果一致。Bar `occupies_layout=false`；列宽是窗口内容宽度。native min 为 608，低于配置下限 631，因此本轮下限由 preset `0.33` 生效，不是 native clamp。

证据：
- 逐步 layout：[`json/B3-to100-*.json`](evidence/final-integration-2026-10-28/json/)、[`json/B3-shrink1..9-*.json`](evidence/final-integration-2026-10-28/json/)
- 恢复：[`json/B3-restored-*.json`](evidence/final-integration-2026-10-28/json/)
- command receipts：[`cli/B3-*.json`](evidence/final-integration-2026-10-28/cli/)

## C. fresh Tabs pin 焦点记忆

场景：
- Orca `34310`：stack 第一项
- Telegram `28881`：stack 第二项，stack 建成时 confirmed focused
- Chrome `30754`：东侧邻列，用于 East

步骤与结果：
1. focus Telegram，确认 `28881 focused=true`。
2. Telegram 叠入 Orca 列，布局为同一 `kind=stack` 列。
3. 执行 `space layout column-mode tabs`，**未执行 `tabs next`**。
4. 第一轮 East 后 focus=`30754`；West 后 focus=`28881`，不是 first `34310`。
5. 第二轮 East/West 同样返回 `28881`，连续两轮稳定。
6. clear mode 后拆 stack，并恢复原列序、宽度和 Orca focus。

真实热键说明：本轮没有把 `alt+h/alt+l` 注入计为 PASS；此前 CGEvent 注入会在当前前台应用中产生 Option 字符副作用，不能可靠证明 Spool 热键收到事件。因此 C 使用与真实绑定相同的 typed `window focus east|west` 路径完成，语义结果仍由两轮 confirmed focus 验证。

证据：
- stack/pin：[`json/C-stack-*.json`](evidence/final-integration-2026-10-28/json/)、[`json/C-pinned-*.json`](evidence/final-integration-2026-10-28/json/)
- 两轮往返：[`json/C-round1-{east,west}-*.json`](evidence/final-integration-2026-10-28/json/)、[`json/C-round2-{east,west}-*.json`](evidence/final-integration-2026-10-28/json/)
- receipts：[`cli/C-*.json`](evidence/final-integration-2026-10-28/cli/)

## D. Column Tabs tooltip 真机

临时配置把 bar 放在可见右边缘并负偏移重叠，不改变列宽/窗口：

- `bar_position=right`
- `bar_offset=-14`
- `tooltip=true/false`
- `hover_color=#00FF00AA`
- `icon_spacing=2`

结果：
- `tooltip=true`：hover 第一 icon 后 3 秒和 8 秒均显示 `Orca`。
- 移到第二 icon 前先移出 bar，旧气泡消失且背景无残留。
- 重新进入第二 icon 后 8 秒显示 `Telegram @ W ϟ`；证明标题替换与旧标题清除。
- `tooltip=false`：第一/第二 icon 各等待 3 秒和 8 秒均无气泡。
- 两次 reload 前后 Orca/Telegram/Chrome 均为 baseline frame；stack 列宽仍 1283，presentation `tooltip` 分别记录 true/false。

证据：
- true：[未归档原图：`screenshots/D-tooltip-true-first-8s.png`](evidence/final-integration-2026-10-28/screenshots/README.md)、[未归档原图：`screenshots/D-tooltip-true-leave-bar.png`](evidence/final-integration-2026-10-28/screenshots/README.md)、[未归档原图：`screenshots/D-tooltip-true-second-reenter-8s.png`](evidence/final-integration-2026-10-28/screenshots/README.md)
- false：[未归档原图：`screenshots/D-tooltip-false-first-8s.png`](evidence/final-integration-2026-10-28/screenshots/README.md)、[未归档原图：`screenshots/D-tooltip-false-second-8s.png`](evidence/final-integration-2026-10-28/screenshots/README.md)
- inspect：[`json/D-tooltip-true-presentation.json`](evidence/final-integration-2026-10-28/json/D-tooltip-true-presentation.json)、[`json/D-tooltip-false-presentation.json`](evidence/final-integration-2026-10-28/json/D-tooltip-false-presentation.json)
- frames：[`json/D-tooltip-*-window-*.json`](evidence/final-integration-2026-10-28/json/)

## E. 顶栏 Bar 自定义

在 `spool.setup { bar = { ... } }` 内一次性 hot reload：

| 字段 | 测试值 | 结果 |
| --- | ---: | --- |
| `collapsed_icon_step` | 20 | 配置通过；相关单测全过；本机无独立多层 collapsed deck，单独像素测量受限 |
| `toolbar_icon_scale` | 1.0 | 截图可见 Mission Control/Show Desktop 符号放大 |
| `hover_color` | `#FF00FFFF` | 窗口 icon hover 为纯品红 |
| `hover_corner_radius` | 0 | 截图呈方形 wash |
| `press_scale` | 0.5 | 按住截图 icon 明显缩小 |
| `selection_fill_opacity` | 1.0 | active fill 可辨；完整绘制路径由相关单测覆盖 |
| `tooltip_delay_ms` | 0 | 从切到 Telegram icon 到新 tooltip bounds 出现约 135ms（含轮询进程启动） |
| `tooltip_background_color` | `#0022FFFF` | tooltip 背景亮蓝 |
| `tooltip_foreground_color` | `#FFFF00FF` | tooltip 文字黄色 |
| `tooltip_corner_radius` | 18 | tooltip 大圆角 |
| `workspace_label_min_width` | 40 | 主 Bar panel 从 baseline `162×31` 变为 `252×31` |
| `workspace_label_max_width` | 80 | 与 min 一并进入 Bar 布局；单数字 Space 下无法独立测出 max 分支 |

主 Bar 截图证据：
- hover：[`screenshots/E-hover-window-icon.png`](evidence/final-integration-2026-10-28/screenshots/E-hover-window-icon.png)
- 按住：[`screenshots/E-press-scale-0.5-held.png`](evidence/final-integration-2026-10-28/screenshots/E-press-scale-0.5-held.png)
- tooltip：[`screenshots/E-typo-old-config-tooltip.png`](evidence/final-integration-2026-10-28/screenshots/E-typo-old-config-tooltip.png)、[`screenshots/E-main-bar-tooltip-sc.png`](evidence/final-integration-2026-10-28/screenshots/E-main-bar-tooltip-sc.png)
- baseline 对比：[`screenshots/E-baseline-bar-hover-center.png`](evidence/final-integration-2026-10-28/screenshots/E-baseline-bar-hover-center.png)
- custom/baseline panel bounds：[`json/E-valid-spool-windows.txt`](evidence/final-integration-2026-10-28/json/E-valid-spool-windows.txt)、[`json/E-baseline-spool-windows.txt`](evidence/final-integration-2026-10-28/json/E-baseline-spool-windows.txt)
- Bar panel 前后：[`screenshots/E-before-bar-pill.png`](evidence/final-integration-2026-10-28/screenshots/E-before-bar-pill.png)、[`screenshots/E-custom-bar-pill.png`](evidence/final-integration-2026-10-28/screenshots/E-custom-bar-pill.png)
- hover 中心裁图：[`screenshots/E-bar-hover-center-crop.png`](evidence/final-integration-2026-10-28/screenshots/E-bar-hover-center-crop.png)
- tabs Bar 窗口：[`screenshots/E-tabs-bar-window.png`](evidence/final-integration-2026-10-28/screenshots/E-tabs-bar-window.png)
- D tooltip 关键裁图：[`screenshots/D-tooltip-icons-crop.png`](evidence/final-integration-2026-10-28/screenshots/D-tooltip-icons-crop.png)、[`screenshots/D-tooltip-bar-crop.png`](evidence/final-integration-2026-10-28/screenshots/D-tooltip-bar-crop.png)
- delay：[`json/E-tooltip-delay-measure.json`](evidence/final-integration-2026-10-28/json/E-tooltip-delay-measure.json)

### 拼写错误拒绝 PASS

向 `bar` 加入 `toolbar_icon_scal = 1.0` 后，candidate reload 失败：
- ERROR：`deserialize error: unknown field \`toolbar_icon_scal\``
- 日志：[`logs/E-typo-reload.jsonl`](evidence/final-integration-2026-10-28/logs/E-typo-reload.jsonl)
- 旧配置继续生效：品红 hover 与蓝底黄字 18pt 圆角 tooltip 仍可见
- 错误前后三窗 frame 完全一致
- 移除 typo 后 reload revision 7 成功

### 布局零位移 PASS

custom hot reload 前后，三窗 frame 逐项相同：
- Orca `34310`: `x=4 y=35 w=1283 h=1041`
- Telegram `28881`: `x=4 y=35 w=1283 h=1041`（当时同列 stack）
- Chrome `30754`: `x=1287 y=35 w=1262 h=1041`

证据：[`json/E-before-*.json`](evidence/final-integration-2026-10-28/json/)、[`json/E-after-*.json`](evidence/final-integration-2026-10-28/json/)、[`json/E-typo-*.json`](evidence/final-integration-2026-10-28/json/)。

## 恢复与服务健康

- baseline 配置逐字节恢复，SHA 与备份一致，`cmp_exit=0`
- 原始布局 signature 恢复：
  - `Orca 34310`: column 1，`Absolute(1283)`，effective 1283，frame `x=4`
  - `Telegram 28881`: column 2，`Absolute(942)`，effective 942，frame `x=1287`
  - `Chrome 30754`: column 3，`InheritConfig`，effective 1262，frame `x=1911`
- 三列均 `single`，`mode_override=null`，focus 为 Orca `34310`
- 三个窗口 desired=observed、`confirmed=true`
- 最终 service 从持久 PTY 运行，PID `59379`；`lsof` txt 指向 `target/debug/spool`
- 最终干净日志：`state/spool/log/spool.log`（未归档完整日志；对应最近 300 行已归档）
- 最近 300 行：`DEBUG=300, ERROR/PANIC=0`
- 启动日志：`spool ready startup_ms=134`，`config loaded revision=2`

说明：`spool service restart` 被现有 LaunchAgent 的 `migration_required` 保护拒绝；未迁移、未修改 LaunchAgent。按任务许可，TERM 旧 direct `service run` 后使用同一二进制在持久 PTY 中重启。测试 typo 时预期产生的 ERROR 位于旧用户日志；最终干净日志目录从新 service 启动开始，最近 300 行无 ERROR/panic。

## 限制

- 只有一台物理 Display，多显示器测试 UNAVAILABLE。
- 真实 `alt+h/alt+l` CGEvent 注入不可靠，未计入 PASS；C 使用同一 typed focus CLI。
- `collapsed_icon_step` 与 `selection_fill_opacity` 缺少完全隔离的端到端视觉场景；已由完整 workspace 单测覆盖，并有 Bar hot reload/截图辅助。
- 主 Bar 的 hover/press 使用真实 CGEvent 鼠标和 WindowServer/ScreenCaptureKit 证据；tooltip delay 数值包含轮询子进程启动开销，是上界而非精确帧调度值。

## 关键文件

- 报告：[`REPORT.md`](evidence/final-integration-2026-10-28/REPORT.md)
- 基线配置：`config/init.lua.baseline`（未归档；完整文件可能含个人配置，SHA 见上文）
- CLI help：[`cli/new-window-width-help.txt`](evidence/final-integration-2026-10-28/cli/new-window-width-help.txt)、[`cli/new-window-width-grow-help.txt`](evidence/final-integration-2026-10-28/cli/new-window-width-grow-help.txt)、[`cli/new-window-grow-help.txt`](evidence/final-integration-2026-10-28/cli/new-window-grow-help.txt)
- 最终布局：[`json/FINAL-layout-after-restart.json`](evidence/final-integration-2026-10-28/json/FINAL-layout-after-restart.json)、[`json/FINAL-presentation-after-restart.json`](evidence/final-integration-2026-10-28/json/FINAL-presentation-after-restart.json)
- 最终窗口：[`json/FINAL-after-restart-window-34310.json`](evidence/final-integration-2026-10-28/json/FINAL-after-restart-window-34310.json) 等
- 最终截图：[未归档原图：`screenshots/FINAL-desktop.png`](evidence/final-integration-2026-10-28/screenshots/README.md)
- 最近 300 行日志：[`logs/FINAL-last-300.jsonl`](evidence/final-integration-2026-10-28/logs/FINAL-last-300.jsonl)
