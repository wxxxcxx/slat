# 04: 给窗口写入增加 AXEnhancedUserInterface 作用域保护

**需要构建：** 当 Spool 移动或缩放一个可能启用 enhanced UI 的应用窗口时，系统能力层在写入前临时关闭该应用的 enhanced UI，完成 frame 操作后恢复原值；无论成功、失败还是取消，目标应用都不会被永久改变，用户看到更少的动画和重复重试。

**阻塞于：** 03 - 用 WindowServer frame 验证 place 写入

**状态：** resolved

- [x] 读取应用级 `AXEnhancedUserInterface`；原值为 false 时不执行无意义写入。
- [x] 原值为 true 时写入 false，并通过 readback 判断是否生效。
- [x] setter 返回 not implemented 但 readback 已变化时，按 readback 继续写入流程。
- [x] 属性不可读、不支持或写入后 readback 未变化时，frame 写入继续，不让该属性成为硬依赖。
- [x] 所有成功、抛错和取消路径都恢复原值，并在恢复后再次 readback。
- [x] 同一 pid 的窗口写入按应用串行化，两个窗口不会看到交错的 enhanced UI 状态。
- [x] Core 仍只看到 `WindowWriting` 的语义，不接触 enhanced UI 名称或原值。
- [x] 测试覆盖可用、不支持、setter 报错但生效、恢复失败和并发串行化。
- [x] 现有测试套件全绿，且不删除测试来换取绿灯。

## Answer

- 新增 OS 内部 `AXEnhancedUIScope`，在完整 `place` 协议（三步写入、WindowServer/AX readback、两次 slow path）外层持有 application-level `AXEnhancedUserInterface` 作用域。
- 原值为 false、不可读或 unsupported 时直接执行 frame 操作；只有可读 true 才尝试写 false。
- setter 返回值不作成功依据：写 false 后必须 readback。`kAXErrorNotImplemented` 但 readback 已变成 false 时按生效处理；readback 未变化时记录 debug，但仍继续 frame 操作。
- 所有进入 disable 分支的路径都会尝试恢复 true，并再次 readback；成功帧操作后若恢复未确认，抛出 `EnhancedUIScopeError.restorationUnconfirmed`，同时报告 error 诊断。
- 按 pid 使用独立 `NSLock` 串行化，同一应用的两个窗口不会看到交错的 enhanced UI 状态；不同 pid 不共享锁。
- Core 仍只调用 `WindowWriting.place`，源码没有出现该 AX 属性名。
- 测试覆盖 false、true、not implemented 但 readback 生效、不可读、写后未变化、操作抛错仍恢复、恢复失败和 8 路同 pid 并发串行化。
- 2026-11-14 macOS 27.0.1 只读 smoke：Google Chrome 与 TextEdit 的 application-level 属性均可读，当前值均为 false。没有对真实应用执行写 true/false，避免改变用户辅助功能状态；setter/readback 分支由注入 seam 覆盖。
- `swift test --package-path .`：271 tests / 47 suites，全绿。

