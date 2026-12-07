# 01: 我们写窗口帧期间禁用 EUI，写完恢复（并查清 -25208）

**需要构建：** 交换 / 重排 / 最大化 / Monocle 进入以及 park、unpack 这些**我们自己驱动**的窗口帧写入期间，对目标 App 的 `AXEnhancedUserInterface`（EUI）**禁用**，写完**恢复**；应用不再自己补间，写入的位置与尺寸真实到位。

**阻塞于：** 无（这是 #152 票 01 的回归）

**状态：** ready-for-agent

**依据：** owner 2026-12-07 真机报告（交换两个窗口时出现「EUI 效果」；进入 Monocle 时同样；他判断导致位置/尺寸不到位，并要求「逐帧 AX 写期间禁用 EUI、写完再打开」）；ADR-0044 §1、ADR-0046 §5

## 事实（已核实）

- #152 票 01 删除了 `with_enhanced_ui_disabled`：现在 `crates/spool-platform/src/system_window_writer/mod.rs` 的 `write`／`place_frame` 对所有 `TransitionKind` 都走同一套 `size → position → size`，**不再触碰 EUI**（只剩 `probe_enhanced_ui_writable(pid)` 的「学习一次」探针，见 `:72/:100`，实现在 `accessibility/element.rs:104-132`）。
- 之前的实测（一份是 2026-12-06 的手写探针，见 `/tmp/facts-152-perframe.md` 与 `/tmp/facts-145-probe.md`）：读 `AXEnhancedUserInterface` 得到 `true`、`AXUIElementIsAttributeSettable` 报 `settable = true`，但 `AXUIElementSetAttributeValue(app, "AXEnhancedUserInterface", kCFBooleanFalse)` 返回 **`-25208`（`kAXErrorNotImplemented`）**——对 magpie / Obsidian / Orca / Chrome / Ghostty 五个 App 一致。
- `107-160` 行注释明确写着「that attribute cannot be turned off on macOS 27」——这次要**重新验证这个结论是否成立**，因为我方可能用错了元素/时序/值类型。
- 相关参照（本仓已有调研可查）：yabai / Hammerspoon / Amethyst-Silica 都在**写 frame 前**对 app 元素设 EUI=false、写完恢复 true（`docs/reference/wm-animation-techniques.md` 的「共同底座」一节）。

## 任务一：先诊断（不要先改行为）

用一次性探针（不改产品代码）在 owner 的常用 App 上跑一个**矩阵**，逐项记录返回值与「应用是否真的补间」：

1. 元素：`AXUIElementCreateApplication(pid)` 的 app 元素 vs 某个窗口元素 vs 系统级 `AXFocusedApplication`。
2. 值类型：`kCFBooleanFalse` vs `CFBoolean` vs 字符串 `"false"`。
3. 时序：在任何 AX 写之前先设一次；在写之间设；写后立刻读回确认；重复两次。
4. 属性名变体：`AXEnhancedUserInterface`（确认拼写与大小写），以及是否存在新名字（可选：`AXManualAccessibility`）。
5. 判定「应用真的补间了没有」：写一次**大跨度** `AXPosition` 后以 ~120Hz 采样 `CGWindowList` 帧，看中间帧数量（有 = 补间，没有 = 瞬时）。

把结论写进 `/tmp/facts-166-eui.md`：**能不能关**、**用什么元素/时序/值**、**哪些 App 关不掉**、以及「关不掉时应用是否仍会补间」的实测。

## 任务二：按诊断落地

- **能关**（无论用哪种变体）→ 在 `system_window_writer` 的**单一位置**包住我们自己的写入：进入写前设 false、写完恢复 true（含错误路径也恢复）；每 pid 缓存「可关/不可关」，不可关的只出**一次**有界诊断、不再反复尝试。
- **真的关不掉** → 不停在产品里乱试；把结论写进诊断，并做这两件事：(a) 恢复「一次学习 + 一次诊断」的既有做法（不要退回静默）；(b) 给出 n 个候选替代（例如：写后回读并补写、把可见腿完全交给引擎时间线、在替身覆盖期间做不可见腿），由我拍板。
- 无论哪种结论，`Animated` 逐帧写与 `Instant` 腿的**最终位置/尺寸必须到位**（写入后回读核对，偏离有界补写）。

## 验收标准

- [ ] 诊断事实包 `/tmp/facts-166-eui.md`：矩阵 + 补间采样结论 + 「哪些 App 可关/不可关」
- [ ] 实现：写入期间抑制 EUI 的**单一位置**（每 pid 能力缓存、错误路径也恢复、不可关只诊断一次）
- [ ] 确定性测试：抑制包裹在成功/失败路径都恢复；不可关 pid 只诊断一次；不改变写入协议本身
- [ ] 真机项登记为 `待人工验收`：交换/重排/最大化/Monocle 进入后位置与尺寸真实到位、无应用补间造成的错位
- [ ] `cargo test --workspace`、`./scripts/check`、`./scripts/test-e2e` 全绿
