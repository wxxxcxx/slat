# 01: 建立 WindowServerAccess 并打通单窗口 frame 私有读取

Status: resolved

**需要构建：** 当 Spool 需要读取一个窗口的实时 frame 时，系统能力层内部可以通过统一的 WindowServer 能力入口优先读取 WindowServer 事实；私有符号缺失、数据非法或读取失败时自动回退现有 AX/CG 路径，引擎行为保持不变。

**阻塞于：** 无（可立即开始）


- [x] 私有符号探测、能力缓存和所有原始 C/CF 类型只存在于系统能力层内部。
- [x] 至少一条真实窗口读取路径使用 WindowServer frame，失败时回退 AX/CG。
- [x] 私有读取成功但数据非法、窗口 ID 不符或目标窗口未变化时，不把结果当作成功事实。
- [x] 能力首次可用、降级和恢复通过诊断报告，且不会逐 tick 刷屏。
- [x] 内部测试替身可以模拟符号存在、符号缺失、空结果、非法数据、no-op 和 AX/CG 回退。
- [x] 引擎源码边界检查确认 Core 不出现 SLS/CGS、dlsym、CFArray 或 WindowServer connection。
- [x] 现有测试套件全绿，且不删除测试来换取绿灯。

## Answer

已在 `SpoolOS` 内部建立 `WindowServerAccess`：

- `LiveWindowServerBackend` 以缓存的 `dlsym` 句柄读取 `SLSMainConnectionID` 与 `SLSGetWindowBounds`；原始 C 指针、`CGRect` 和 `CGError` 不越过 OS 层。
- `SystemDesktop.window(_:)` 先用公开 CG 元数据定位窗口，再优先读取 WindowServer frame；成功时 `WindowEnumerator` 跳过 AX frame 读取，失败、缺失或数据被拒绝时继续走原有 AX/CG 路径。
- frame 会校验请求的窗口 ID、有限坐标、正尺寸、可表示范围，并与同次 CG bounds 做矛盾检查。错误 ID、NaN/无穷大、零尺寸和明显过期几何都会回退。
- 能力首次可用、不可用与恢复各自只诊断一次；逐窗口拒绝只在 debug 启用时报告。
- 新增源码边界测试，确保 `SpoolCore` 不出现 SLS/CGS 符号、`dlsym`、`CFArray` 或 WindowServer connection。
- 2026-11-14 在 macOS 27.0.1、SIP-on、普通非注入进程做只读 smoke：两个现有普通窗口的 `SLSGetWindowBounds` 均为 `error=0`，且与 CG bounds 完全一致（`1367x835`、`1896x1025`）。
- `swift test --package-path .`：257 tests / 45 suites，全绿。

未覆盖：没有自动化调用真实 WindowServer；生产 adapter 由上述只读 smoke 验证，模拟异常由注入 backend 测试覆盖。

## Comments

- 分诊（2026-11-21）：本票的 Swift 实现随 Rust core rewrite 移除。`crates/spool-platform/src/skylight.rs` 现在只加载 `SLSWindowQueryWindows` 等入口，没有 `SLSGetWindowBounds`；单窗口 frame 读取由 `system_desktop` 的 CG + AX 路径承担。
