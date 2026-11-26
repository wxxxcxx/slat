# 05: 窗口规则安全阀 —— 全局开关、explain 与 undo

Status: ready-for-agent
Blocked by: 04（窗口规则 —— Space 与 Slot 动作、读回提交与有界重试）
Requires: macos-27, accessibility, gui-session, active_multi_space, window_space_write

**解除条件：** spec 的 Q12（kill switch 所在配置/重启语义）与 Q14（恢复入口）拍板后转 `ready-for-agent`。

**用户可见结果：** 用户可以一眼看到某窗口为什么被移动/为什么没动；可以用 `spool rules undo` 把被规则移到别的 Space 的窗口带回可见 Space；可以用 `windowRules.enabled = false` 整体关掉规则。

**依据：** spec 的「安全阀、可观测性与恢复」；ADR-0032（失败向前）、ADR-0033（切换走系统过渡）。

## 要做的

1. `windowRules.enabled`：`false` 时任何规则都不裁决、不应用；默认 `true`。配置仍只在启动时读，改开关需要重启（热重载独立票）。
2. `spool rules explain <window-id>`（daemon RPC）：输出该窗口的 RuleFacts、命中的规则序号/`name`、动作、Decision 与应用状态、最后错误；窗口不存在/未纳管时明确说明。
3. `spool rules undo <window-id>`（daemon RPC）：把窗口移回焦点/可见 Space（走 ADR-0033 的切换或现有移动路径），清除该窗口的 Decision 与 class override；即使 daemon 已重启、Decision 已丢失也能用。
4. 诊断：Applied/Deferred/Failed 各一条，subsystem `com.spool`、category `engine`，带规则序号/`name`、窗口 id、动作、结果/原因；标题不进日志正文。
5. `spool status --windows`：每个窗口条目增加 `rule`（命中的规则）与 `ruleApplication`（Pending/Applied/Deferred/Failed + 原因）。
6. `spool config effective` / `rules list`：显示生效的 `windowRules.enabled` 与规范化后的规则。
7. 文档：说明 `rescue` 与 `rules undo` 的分工——`rescue` 只召回离屏停放的窗口，不处理被规则移到另一个 Space 的窗口。

## 验收

- [ ] `windowRules.enabled = false` 后新窗口完全不经过规则；重启后仍关闭；改回 `true` 后规则恢复。
- [ ] `rules explain` 对 Matched/NoMatch/Deferred/Failed 四种状态都能给出可读输出；NoMatch 明确说「没有规则命中」。
- [ ] `rules undo` 把被规则移到另一 Space 的窗口带回当前可见 Space，并清除 Decision；再执行一次是 no-op 或明确说明。
- [ ] daemon 重启后 `rules undo` 仍能把窗口带回（不依赖会话内 Decision）。
- [ ] 每条 Applied/Deferred/Failed 诊断恰好一条；重复 tick 不重复刷屏（每个 episode 一条）。
- [ ] `spool status --windows` 的规则字段与 `explain` 一致。
- [ ] 诊断正文不出现窗口标题；私有字段按既有诊断约束处理。
- [ ] `cargo test -p spool-daemon`、`-p spool-cli`、`-p spool-ipc` 通过；`cargo fmt --all` 已运行。

## 测试范围

- `spool-daemon`：scripted desktop 驱动 Applied/Deferred/Failed 三种 episode，断言诊断条数与内容；`undo` 的移动与清理。
- `spool-cli`：`rules explain/undo` 的参数校验、缺失窗口、daemon 不可用的错误文本。
- `spool-ipc`：新 RPC 方法的 schema/typeshare（若仓库要求）。
- 不测诊断字符串的完整格式；只测可观察的字段与条数。

## 真机项

- [ ] `RM-RULES-003`（非法规则整份回退）— `agent-safe`，profile `macos-27`
- [ ] `RM-RULES-004`（`rules undo` 把窗口带回可见 Space）— `desktop-disruptive`，profile `macos-27, accessibility, gui-session, active_multi_space, window_space_write`
- [ ] `RM-RULES-006`（`windowRules.enabled = false` 端到端，重启前后各一次）— `desktop-disruptive`，profile `macos-27, accessibility, gui-session, active_multi_space, window_space_write`
