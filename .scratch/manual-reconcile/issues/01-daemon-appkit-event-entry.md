# 01: 锁定 daemon 的 AppKit 事件入口先决条件

Status: resolved

**需要构建：** daemon 以 `.accessory` 的 AppKit 应用运行，使全局与本地鼠标按下、松开监视器都能实际投递手势事件，从而为真实窗口拖动提供可靠的开始与结束信号，同时不在 Dock 或 Cmd+Tab 中出现。

**阻塞于：** 无（可立即开始）


- [x] daemon 使用 `NSApplication.shared.run()` 运行 AppKit 事件循环，并采用 `.accessory` 激活策略；不再以只运行主 `RunLoop` 的方式等待。
- [x] 来自其他应用的全局鼠标按下、松开事件，以及来自 Spool 自身窗口的本地鼠标按下、松开事件，都能到达同一套手势入口。
- [x] 鼠标按下事件携带当时的修饰键状态，鼠标松开事件能结束对应拖动，不会因入口循环错误而丢失。
- [x] `Ctrl+C` 与 `spool quit` 仍走既有退出与窗口复原路径并终止 daemon，AppKit 事件循环不会阻止正常关闭。
- [x] 自动化测试锁定可验证的入口契约；无法自动化的部分用真机记录证明全局与本地按下、松开事件均已投递。
- [x] 开工前与提交前各运行一次 `swift test`，测试声明数不低于 394，且不使用 `--no-verify`。

## Answer

daemon 的 AppKit 入口已经收口为一处可测试契约：`DaemonAppKitEventLoop` 先设置 `.accessory`，再进入
`NSApplication.run()`；`SpoolServer.start()` 只调用这个生产入口。这样既能保证 daemon 不出现在 Dock 与
Cmd+Tab，也不会退回“监视器装上了，但事件端口没挂上”的主 `RunLoop` 等待方式。

鼠标监视器新增 `MouseEventMonitoring` 系统边界。生产实现照旧注册全局与本地各一组
`leftMouseDown` / `leftMouseUp`，四条路径都汇入同一个 `SystemEventSources.onGesture`；按下事件把
`NSEvent.modifierFlags` 随 `.mouseDown` 一起送达，松开事件送达 `.mouseUp`。事件源停止时会摘掉四个监视器。

新增 3 条自动化测试，锁定以下可验证契约：

- `.accessory` 必须先于 AppKit 事件循环启动；
- 全局与本地按下、松开都到达同一手势入口，且按下载荷保留当时的修饰键；
- 停止事件源会摘掉全局与本地共四个监视器。

验证记录：

- 开工前 `swift test`：394 tests / 43 suites / 0 failures。
- 临时真机探针使用生产 `SystemEventSources` 与 `NSApplication.run()`，应用策略为 `.accessory`。合成 HID
  点击自身窗口后记录 `probe.afterLocal=down:,up`；再点击窗口外后记录
  `probe.afterGlobal=down:,up,down:,up`，探针退出码 0。证明真实 AppKit 投递链路能同时收到本地与全局的
  按下、松开事件。
- daemon 运行后 `lsappinfo list` 显示 Spool 的进程类型为 `UIElement`（`.accessory` 对应的不占 Dock /
  Cmd+Tab 形态）。
- 真实 daemon 收到 `Ctrl+C` 后输出 `🛑 Shutting down Spool Daemon...` 与
  `✅ All parked windows restored to screen.`，进程退出；再次启动后执行 `spool quit`，CLI 输出
  `✅ Spool daemon terminated.`，daemon 走同一条复原收尾路径并退出。AppKit 事件循环没有阻塞这两条关闭路径。

证据边界：真机事件由 `CGEvent` 合成 HID 输入，不是人工手按鼠标；它覆盖的是 AppKit 到 Spool 手势入口的
真实投递与路由，不声称验证了物理设备驱动层。提交前全量 `swift test` 与测试声明数记录在提交说明中。

## Comments

### 评审修复

规范轴判断 3 已按系统能力层判据收口：`DaemonAppKitEventLoop`、`SystemEventSources` 与
`MouseEventMonitoring` 的生产 AppKit adapter 从 `SpoolCore/Runtime` 移到 `SpoolOS/Runtime`；
`TilingCoordinator` 只通过 `SpoolOS` 的公开事件源类型接线。测试改为 `@testable import SpoolOS`，
直接钉住两个类型所在的能力层，不保留运行时例外。
