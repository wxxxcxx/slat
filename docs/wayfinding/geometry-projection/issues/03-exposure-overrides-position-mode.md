# 已聚焦窗口的曝光重设条带偏移，压掉位置模式

Id: 03
Type: task
Label: wayfinder:task
Status: resolved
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

## Resolution

用户 2026-10-02 选择选项 1，已实施。

**改动**（`reshuffle_layout_strip`，[layout.rs](../../../../src/ecs/layout.rs)）：新增 `focused` 查询，按"被标记的窗口是不是焦点窗口"分流。

- **是焦点窗口** → 调 `placement_offset(position_mode, …)`，与 `autocenter_window_on_focus` 用同一个函数。位置模式的落位不再被这条路径覆盖。
- **不是焦点窗口** → 保持夹取（把窗口露进屏内）。

两者都与条带当前偏移比较，相等则不写。这样"焦点窗口的落位"只有一个规则，而"把非焦点窗口带回屏内"（重复焦点事件 `b17acff`、Space 过渡后的过期帧）依然成立。

**真机验证**（单显示器 1920×1050，两列各 1262，`position_mode = "center"`）：5 轮 east/west 往返共 10 次，**焦点列每次都居中 329，0 异常**（修复前聚焦第 1 列必偏到 4）。

**测试**：

- `test_repeated_external_focus_reshuffles_already_focused_window` 通过——上游"通知激活的隐藏窗口要恢复"的意图保住。
- `test_reshuffle_clamps_a_stale_frame_into_view` 按新契约改写：该场景改为把过期帧注入到**非焦点**窗口（那才是曝光要守的路径），断言不变；反向验证过——去掉非聚焦分支的夹取即变红。
- 全量 1392 通过 / 0 失败；两套 clippy 与 `fmt --check` 干净。

**遗留**：`strip Position` 仍有多个写者（`focus.rs`、`scroll.rs` 的 peek、`targeted.rs`、`window_geometry.rs`）。本票只消除了这一处冲突，完整收敛（把偏移的写入权收进一个地方）未做。

## 边界

- 不重开 ADR 0014 对条带偏移的裁决（偏移是什么、谁在原则上可写）。
- 不改 `PositionMode` 的五个语义。
- 本票不阻塞任何已完成工作；它记录的是真机验收时发现的既有缺陷。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
修复需附"在旧代码上失败"的测试：两列平铺、`position_mode = center`、交替聚焦，断言**每一列**聚焦后都居中（当前第 1 列会得到 4）。
