# 已聚焦窗口的曝光重设条带偏移，压掉位置模式

Id: 03
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [从状态到桌面布局](../map.md)
Blocked by: none

## Question

`position_mode = "center"` 下聚焦第 1 列时，窗口有时（在真机上稳定复现）停在屏幕左边缘 x=4，而不是居中 x=329。两个写者争同一个条带偏移：位置模式（显式焦点）与 `reshuffle_layout_strip`（已聚焦曝光）。本票决定谁该赢、以及曝光是否应重新推导偏移。

## 复现（2026-10-02，真机，单显示器 1920×1050，4px padding）

两个平铺窗口，Orca（第 1 列，id 103633）、Chrome（第 2 列，id 101617），`position_mode = "center"`：

```
focus west  → Orca  x=4      ← 期望 329
focus east  → Chrome x=329   ✓
focus west  → Orca  x=4      ← 稳定复现，连续 6 次都是 4
```

停在这个状态后不会自愈：反复 `focus west` 每次都重新触发，偏移一直是 4。

## 机制（算术吻合；触发链未直接观测）

**已证实的部分**：

- 观测到的偏移是 **4**，而 viewport 为 `[4, 1916]`。`reshuffle_layout_strip` 的无条件重设若在 Orca 位于 −933 时运行，`clamp_origin_to_viewport(−933, 1262, viewport) = 4`，且 Orca 是第 1 列（`layout_position.x = 0`），于是 `strip_x = 4 − 0 = 4`。**数值精确吻合。**
- Chrome（第 2 列）居中时其自身可见，clamp 是 no-op，偏移保持 −933 —— 与非对称观测一致。
- `reshuffle_layout_strip` 的那行无条件写入在 ADR 0014 之前就存在（`eac688e` 只删掉了它**之后**的边缘不变量钳制）。上游提交 `7a050ab`（2026-05-14）引入了 `already_focused → reshuffle_around` 分支。

**未证实的部分（`[INFERENCE]`）**：

- **触发链未直接观测。** 我尝试用 `RUST_LOG` 捕获 `autocenter_window_on_focus` 与 `reshuffle_layout_strip` 的 trace，未成功取得该进程的输出；因此"焦点事件命中 `triggers.rs:543` 的 `already_focused && !confirms_request` 分支"**是推断，不是观测**。
- 其中一个未解释的环节：`autocenter_window_on_focus` 在 `PostUpdate` 运行，本应在同一帧末把偏移改回 329。它为何没有生效（是 `Added<FocusedMarker>` 未成立、`mouse_held` 非空、还是别的门），未查明。

**harness 不复现**：三种写法（正面聚焦、复刻真机交替序列、注入重复的原生焦点事件）在 `TestHarness` 下全部通过。当前 harness 的焦点 mock 走不到这条真机路径，所以修复不能只靠单测验证——需要真机确认，或先让 harness 能表达"窗口已持有 marker 且仍在屏外时收到原生焦点事件"。

## 不是本轮引入

（见上"已证实的部分"两条。）即：这是既有缺陷，与本轮 Render/Diff/Present/Write 拆分及 02 号票的两处改动无关。

## 待裁决

1. **位置模式优先**：已聚焦曝光只在窗口真的屏外时移动条带，且移动量以"把它完整露出来"为准，**不重新推导偏移**（不写 `strip_x = frame.min.x − layout_position.x`）。这样 `center` 下聚焦第 1 列会居中。
2. **曝光优先（现状）**：保持贴边，承认"点已聚焦窗口 = 把它拉到最近边"是既有语义，与位置模式冲突时曝光赢。
3. **两者分工**：显式焦点（`FocusRequestKind::Explicit`）应用模式；只有非焦点来源的曝光（鼠标点击、手势 settle）贴边。需要区分触发来源，改动最大。

（倾向：1。它最符合 `position_mode` 对用户的承诺，且修的是那句与注释不符的无条件写入。）

## 边界

- 不重开 ADR 0014 对条带偏移的裁决（偏移是什么、谁在原则上可写）。
- 不改 `PositionMode` 的五个语义。
- 本票不阻塞任何已完成工作；它记录的是真机验收时发现的既有缺陷。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
修复需附"在旧代码上失败"的测试：两列平铺、`position_mode = center`、交替聚焦，断言**每一列**聚焦后都居中（当前第 1 列会得到 4）。
