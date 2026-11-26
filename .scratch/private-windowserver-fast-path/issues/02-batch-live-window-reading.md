# 02: 增加批量 live-window 读取并迁移布局热路径

Status: resolved

**需要构建：** 当一趟布局需要多个窗口的实时状态时，系统能力层可以用一次 WindowServer 批量快照补齐几何，再合并现有 AX 语义；批量能力缺失或单项失败时仍按原规则回退，用户看到的布局结果与当前实现一致。

**阻塞于：** 01 - 建立 WindowServerAccess 并打通单窗口 frame 私有读取


- [x] 读数语义接口提供按 WindowID 索引的批量活窗口读取，并为旧实现提供逐窗口默认回退。
- [x] 生产实现用一次 WindowServer 查询读取一组窗口 frame，不再为同一趟布局逐窗口支付单次 WindowServer 查询。
- [x] 批量结果仍包含标题、subrole、可移动、可缩放、最小化、全屏和隐藏状态等现有 AX 语义。
- [x] 一个窗口缺失、读不到或数据非法时，其余窗口继续处理，缺失窗口按现有消失/不可读规则处理。
- [x] 布局热路径改用批量读取后，不改变现有布局结果、写入顺序、收敛判定或四态渲染。
- [x] 测试覆盖批量成功、单项失败、整体回退和旧实现默认路径。
- [x] 现有测试套件全绿，且不删除测试来换取绿灯。

## Answer

- `DesktopReading` 新增 `liveWindows(_:)`，默认实现逐项调用 `window(_:)`，所有既有 fake 与替代实现无需同步重写。
- `SystemDesktop.liveWindows(_:)` 先用一次 `CGWindowListCopyWindowInfo(.optionAll)` 建立事实字典，再用一次 `SLSWindowQueryWindows` / iterator 批量读取 frame，最后对每个窗口复用既有 AX 语义构造 `LiveWindow`。私有结果缺失或单项非法时只回退该窗口的 AX frame。
- `LayoutApplier` 每趟可见树只做一次批量活窗口读取；Known Space 对账也先筛出“在屏且属于 Visible Space”的窗口再批量读取，保持旧实现不在不可见 Space 上做 AX 读取的约束。
- 批量结果允许部分成功：缺失窗口不进入字典，错误 ID、非法几何或与 CG 明显矛盾的单条结果被丢弃，其余窗口继续处理。
- 测试新增批量成功、单项拒绝、单次 backend 调用、旧实现默认回退，以及协调器布局确实经过批量接口。
- 2026-11-14 macOS 27.0.1、SIP-on 真机只读 smoke：`SLSWindowQueryWindows` 一次请求 2 个普通窗口，返回 2 个，frame 与 CG bounds 全部一致。
- `swift test --package-path .`：259 tests / 45 suites，全绿。

未覆盖：最低支持 macOS 14 的批量私有符号矩阵仍需后续真机验收；当前机器只验证了 macOS 27。

## Comments

- 分诊（2026-11-21）：批量私有 frame 读取未随 Rust rewrite 保留；`system_desktop` 的 `live_windows` 现在是一次 CG 元数据查询加逐窗口 AX 事实，而不是 `SLSWindowQueryWindows` 批量 frame。
