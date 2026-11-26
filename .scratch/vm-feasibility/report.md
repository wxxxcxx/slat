# macOS 客户机能否承载 Spool 的真机测试

> 分支：`wxxxcxx/vm-feasibility`（worktree of `main` `6962bebb`）
> 日期：2026-11-27
> 范围：只做调研，**没有改产品代码、没有改测试脚本、没有下载 ipsw、没有创建或启动任何 VM、没有安装 tart/UTM**。
> 方法：Apple Virtualization framework 官方文档与 API 参考、Tart 官方文档/源码/issue、UTM 官方文档、Cirrus 相关 issue，以及仓库内的 SkyLight / 手势 / 真机回归文档。结论逐条标来源；凭推断的明确标「推断」，没有跑过的明确标「需实测」。

证据标记：

- **[官方文档]** Apple / UTM 官方文档或 API 参考
- **[源码事实]** 可直接从 Tart 源码或本仓库源码验证
- **[issue 报告]** Tart / 相关项目 issue 中的维护者或用户报告，未在本机复现
- **[本机实测]** 本次在宿主上执行的只读检查
- **[推断]** 由架构或同 OS 事实推出，但没有直接来源
- **[需实测]** 必须在客户机里跑一次才能定论

---

## 0. 一句话结论

**值得做一次有边界的 spike，不值得整体迁移。** 单显示器、单 WindowServer、两三个 Space 的 macOS 27 Tart 客户机，最有可能把 SkyLight 读 API、合成 Space 手势和大部分功能性 RM case 跑起来；但多显示器在 Virtualization.framework 里直接不可用，性能和体感数字不可用，屏幕录制权限又没有可靠的无人值守预置路径。第一条要花的钱是外置 SSD（≥128 GB）加一个 macOS 27 镜像（官方示例 25 GB，或 ipsw 约 17 GB），宿主当前只剩 38 GiB，**在宿主本地硬盘上做会很紧，且不可回退到「下载了再说」**。

---

## 1. 两个需要先纠正的前提

在回答四个问题之前，先把任务描述里两处与仓库现状不一致的地方校准，否则会把实验设计错。

### 1.1 Spool 不依赖 `SLSMoveWindow` / `SLSSetWindowTransform` 移动外部窗口

任务把 `SLSMoveWindow` / `SLSSetWindowTransform` 列为 Spool 的依赖。仓库自己的真机调研结论相反：

- `SLSMoveWindow` / `SLSMoveWindowWithGroup` 对**其他应用**的窗口返回 `0` 但窗口不动；这是已记录的假阳性。
- `SLSSetWindowTransform` 对外部窗口返回成功，但 transform 与 bounds 都不变；它只适合代理窗口或自有窗口。
- Spool 当前真正走的跨 Space 移动路径是：从已加载 SkyLight Mach-O 的 symtab 解析 C++ dispatcher，创建 `SLSBridgedMoveWindowsToManagedSpaceOperation`，再以 `SLSCopySpacesForWindows` membership 读回判定成功。

来源：`docs/reference/window-move-without-animation.md:12-14`、`docs/reference/yabai-hammerspoon-space-move-research.md`、`crates/spool-platform/src/window_space_worker/backend.rs:200-250`。

**对 VM 调研的含义：** 客户机里需要验证的不是「`SLSMoveWindow` 能不能动外部窗口」（真机上也不能），而是「bridged operation 的类、initializer、C++ dispatcher 在客户机里能否解析并生效，且 membership 读回是否真实变化」。

### 1.2 合成 Space 手势是在客户机内部注入的，不经过宿主的 IOHID 设备路径

任务把问题 2 描述为「客户机里 IOHID 事件路径是否完整」。实际实现是：

- Spool 在**它所在的 macOS 会话内**构造 `CGEvent`，写 private field `55`（event type）、`110`（HID type）、`123`/`124`/`125`/`129`/`132`，并把序列化的 IOHID queue 放在 field `4205`；每个 `DockControl(30)` 事件后面紧跟一个 `Gesture(29)` companion。
- 这些事件通过 `CGEventPost` 进入客户机自己的 WindowServer，由客户机自己的 Dock 消费。

来源：`crates/spool-platform/src/skylight.rs:230-271`、`.scratch/space-restore-bug/gesture-landing.md`、`docs/adr/0033-space-switch-goes-through-a-system-transition.md`。

**对 VM 调研的含义：** 宿主传给客户机的虚拟键盘/触控板 HID 路径是否完整，**不是**这条手势的前置条件；前置条件是客户机里存在完整的 WindowServer + Dock + IOHIDSystem（完整 macOS 客户机有），以及 Spool 进程拿到 Accessibility。真正的不确定性是 macOS 27 的 Dock 对这段私有 payload 的校验在 VM 里是否一致，以及无头/自动登录会话里 Dock 是否正常。

---

## 2. 决策矩阵

| # | 问题 | 结论 | 关键依据 | 最小验证实验 |
| --- | --- | --- | --- | --- |
| 1 | SkyLight 私有 API 在客户机里是否可用、有无能力差异 | **需实测**（符号存在高置信；行为等价未验证） | 客户机是完整 macOS，同一 IPSW 安装 → 同一 SkyLight.framework；移动走 bridged dispatcher，不是 `SLSMoveWindow` | 客户机内跑 `RM-DESKTOP-001`（读）+ `RM-SPACE-002`（bridged move + membership 读回） |
| 2 | 合成 Space 手势能否触发 | **需实测**（机制不受宿主 HID 影响，预计可用） | 手势在客户机内 `CGEventPost`；Dock 消费；只需 Accessibility | `RM-SPACE-001`（切到第二个 Space、读回 current/active、再切回） |
| 3 | TCC / AX 能否预置进镜像 | **需实测**（有条件可行；Screen Recording 的 MDM 预授权不可用） | PPPC 的 `ScreenCapture` 只能拒绝不能授予；macOS 27 的 `Accessibility` 已弃用且用户可改；Tart 部分官方镜像默认 SIP off | SIP-off 客户机写 system TCC.db → 重启跑 `RM-ENV-001`；再重建 probe 重跑，看 grant 是否存活 |
| 4a | 分辨率固定 1920×1080 | **可用** | `VZMacGraphicsDisplayConfiguration` 直接收宽/高/PPI；Tart `tart set --display 1920x1080px` | 客户机 `system_profiler SPDisplaysDataType` + `CGDisplayPixelsWide/High` |
| 4b | 多显示器模拟 | **不可用** | Virtualization.framework 对 macOS 客户机不支持多显示器，配置两个直接报错；Tart issue 仍 open | 尝试配置两个 display，预期得到 `Invalid virtual machine configuration. More than one display is configured.` |
| 4c | `CGWindowList` 是否仍返回真实窗口 | **需实测**（高置信可用） | 同一 WindowServer；`CGWindowListCopyWindowInfo` 是 WindowServer API | 客户机内枚举 helper 窗口的 owner pid / bounds / layer |
| 4d | 截图 / ScreenCaptureKit 是否可用 | **需实测**（功能可能；性能不代表真机） | 依赖 Screen Recording 授权；paravirtual GPU 可能改变 capture 路径 | 授予 SR 后跑 `RM-CAPTURE-001`，比对截图内容与窗口几何 |
| 4e | 性能类数字是否可用 | **不可用** | 无 GPU 直通，客户机 GPU 是 paravirtual（Apple5 family）；宿主调度 + VM 开销 | 不需要实验；即使测也只能作 VM 内相对值，不能进验收 |

下面逐条展开。

### 2.1 Q1：SkyLight 私有 API

**符号层面：高置信存在。** 客户机不是容器或兼容层，而是从同一份 macOS 27 安装的完整系统；`SkyLight.framework`、WindowServer、Dock 都是系统自带组件。Spool 需要的读 API（`SLSCopyManagedDisplaySpaces`、`SLSCopySpacesForWindows`）和写 API（`SLSSetWindowEventShape`、bridged move dispatcher）都来自这同一份镜像。其中 `SLSSetWindowEventShape` 只用在 Spool 自己的 Interaction Overlay 上，且实现是 fail closed：符号不可用或命中测试不对就不产生 overlay（`crates/spool-platform/src/input_shape.rs:1-8`、`GLOSSARY.md:336-340`），因此在客户机里即使它失效，也表现为 overlay 类 case 失败/降级，而不是误吞点击。

**行为层面：不能直接下结论。** 有三个可能的差异来源：

1. **合成路径**：macOS 客户机拿到的是 paravirtual GPU，不是宿主 GPU 直通。Tart 维护者在 issue 里确认客户机 GPU 是 `AppleParavirtGPU`，GPU family 到 Apple5（宿主 Apple9），缺少 `MTLGPUFamilyMetal3` 的部分特性；并直言「I don't think we can hope for a decent Metal performance of GPUs inside the VMs.」来源：[openai/tart#1032](https://github.com/openai/tart/issues/1032)、[openai/tart#501](https://github.com/openai/tart/issues/501)。这会影响动画、模糊、HDR、截图路径的**表现**，但 WindowServer 的几何 API（Space membership、窗口 bounds、event shape）是 CPU 侧状态，理论上不依赖 GPU 特性。
2. **WindowServer 的 Space 管理**：仍是同一套 WindowServer 代码，Space 数量、当前 Space、managed display spaces 都应该正常。没有找到「VM 里 Space 行为不同」的公开报告；这是**推断**，需实测。
3. **bridged move 的上下文**：真机上这条路径依赖 SkyLight 的 C++ dispatcher 在普通进程上下文生效（yabai 7.1.25 / Hammerspoon PR #3889 的证据）。客户机里 Dock/WindowServer 是同一版本，理论上同一路径可用；但「VM 的 WindowServer 是否接受同一 bridge operation」没有公开证据。**需实测。**

**最小验证实验（便宜、可回退）：**

- 用宿主编好的 `spool-system-probe`（同架构、同 macOS 27），拷进客户机，先跑只读的 `RM-DESKTOP-001`：确认 `SLSCopyManagedDisplaySpaces` 能列出显示器与 Space、`SLSCopySpacesForWindows` 能读到 helper 窗口归属。
- 再跑 `RM-SPACE-002`：让临时 daemon 管理一个两窗口 Window Chain，向非空目标 Space 发一次 `moveContainerToSpace(follow=false)`，**只以 membership 读回判定成功**。这一步同时验证 bridged dispatcher 与 membership 读回。
- 如果 `RM-SPACE-002` 在客户机里稳定 PASS，Q1 的核心风险就消掉了；如果只读 API 通过、move 失败，则说明客户机的 WindowServer 对 bridge 有额外限制，需要单独定位。

### 2.2 Q2：合成 Space 手势

**机制上不受宿主 HID 影响。** 见 §1.2：手势事件完全在客户机内构造和投递，宿主只提供虚拟显示和输入设备，不参与这段 payload。客户机有完整的 `IOHIDSystem`、WindowServer 和 Dock；`CGEventPost` 的 private field 写入与序列化 IOHID queue 也都在客户机用户态完成。

**剩余的不确定性：**

- macOS 27 的 Dock 对 field `4205` payload 的校验是否与真机一致（同一 OS 版本，理论上一致）。
- 无头/自动登录会话里 Dock 是否正常启动并消费事件。Tart 构建镜像的官方步骤要求开启自动登录；但无头模式仍需要至少一次 GUI 登录来创建/解锁 keychain（见 §4）。
- 手势依赖自然滚动方向的符号；客户机默认设置应与真机一致，但需要在镜像里固定。

**最小验证实验：** 在客户机里建两个 Space，跑 `RM-SPACE-001`。这个 case 只做「切换 → 读回 current/active → 切回」，不涉及跨 Space 移窗，是验证手势路径最便宜的一刀。通过后再跑 `RM-SPACE-002`。

### 2.3 Q3：TCC / AX 预置

这是四个问题里最容易「想当然」的一条，Apple 的官方文档给出了两个硬约束。

**(a) MDM PPPC 不能授予 Screen Recording。** Apple 的 `PrivacyPreferencesPolicyControl.Services` 文档明确写：

> ScreenCapture — "A profile can't grant this access; it can only deny it."

也就是说，即使你有 MDM，`ScreenCapture` 也只能拒绝，不能自动授予。Spool 的 `RM-CAPTURE-001`、`RM-VISUAL-003`、`RM-STAGE-001`、`RM-PERF-003` 都依赖 Screen Recording，**这条路径在 macOS 27 上不能靠 PPPC 预置**。来源：[Apple PPPC Services](https://developer.apple.com/documentation/devicemanagement/privacypreferencespolicycontrol/services-data.dictionary)。

**(b) macOS 27 的 Accessibility PPPC 已弃用，用户可覆盖。** 同一份文档写：

> Accessibility — "Deprecated. In macOS 27.0, applying it shows a non-blocking notification for each app, and the user can change the setting in System Settings. Replace with the `Privacy` key in the `com.apple.configuration.app.settings` declarative configuration."

这意味着即使在 macOS 26 及以前 PPPC 能授予 Accessibility，到了 macOS 27 也不再是静默、不可覆盖的预置方式。新的 declarative `Privacy` key 是否能自动授予 Accessibility、是否对 ScreenCapture 也受限，需要另查；**未验证**。

**(c) PPPC 本身要求 user-approved MDM。** Apple 的 PPPC payload 文档标注 `Requires user-approved MDM → macOS`、`Allow manual install → N/A`。所以「把 profile 丢进镜像」不是受支持路径；要么有 MDM 服务器并完成 user-approved 注册，要么走别的路。来源：[Apple PPPC](https://developer.apple.com/documentation/devicemanagement/privacypreferencespolicycontrol)。

**(d) 直接改 TCC.db 需要 SIP off。** TCC 的授权记录在用户级和系统级数据库里；Accessibility / ScreenCapture 这类系统级服务在 `/Library/Application Support/com.apple.TCC/TCC.db`（这是安全社区广泛记录的事实，Apple 未把它作为公开 API 文档化；**未验证**）。该文件受 SIP 保护，root 也不能直接写：Apple 对 SIP 的官方描述是「restricts components to read-only in specific critical file system locations」，政策适用于「every process running on the system」，包括有管理员权限的进程。来源：[Apple Platform Security — SIP](https://support.apple.com/guide/security/system-integrity-protection-secb7ea06b49/web)。`tccutil` 只提供 reset，不提供授权（[tccutil man page](https://www.manpagez.com/man/1/tccutil/)）。

**(e) 但 Tart 的部分官方镜像默认 SIP off。** Tart issue #1115 里，报告者在 `macos-tahoe-vanilla:26.0` 上发现「it was disabled by default」；维护者确认可以用 `tart run --recovery` 进入恢复模式，再用 `csrutil enable` / `csrutil disable` 切换，并且「tested enabling SIP with `csrutil enable` and rebooting the VM」。该 issue 的收尾方向是「We could probably address this by not disabling the SIP on `-vanilla` images.」来源：[openai/tart#1115](https://github.com/openai/tart/issues/1115)。

**结论：** 在 **SIP off 的 Tart 客户机**上，直接写 system TCC.db 预置 Accessibility + ScreenCapture 是技术上可行的；代价是：

- 客户机与真机的 SIP 状态不同（真机验收环境是 SIP on），这是一个保真度偏差；
- 官方镜像正在往「不再默认关 SIP」的方向走，这条路径可能收窄；
- 授权记录绑定 code requirement（对 ad-hoc/未签名二进制可能是 cdhash 或路径）。**重建 probe 后授权是否还成立，必须实测**；
- 镜像克隆会复制 TCC.db 文件本身，所以数据库层面的 grant 会保留；但「保留的记录对新二进制是否有效」是另一回事。

**最小验证实验：**

1. 在 SIP-off 的 macOS 27 客户机里，向 system TCC.db 写入 probe 的 Accessibility + ScreenCapture 授权，重启。
2. 跑 `RM-ENV-001`，确认两项权限都读到 granted。
3. 在宿主重建 probe（cdhash 变化），覆盖客户机里的二进制，再跑一次 `RM-ENV-001`：
   - 若仍 granted → 授权按路径/稳定身份匹配，CI 可复用；
   - 若变回未授权 → 需要给 probe 一个稳定签名身份（自签名证书 / 固定 designated requirement），或每次跑前重新写 TCC.db。

如果第 3 步失败且不想维护签名，退路是「golden image 里手工授权一次 + 每次用 clone 而不是重建二进制」。这会把 CI 的构建产物限制在镜像里预置的那一版，不适合按 commit 验证。

### 2.4 Q4：辅助问题

**分辨率 1920×1080：可用。** `VZMacGraphicsDisplayConfiguration(widthInPixels:heightInPixels:pixelsPerInch:)` 直接接受宽、高、PPI（[Apple 文档](https://developer.apple.com/documentation/virtualization/vzmacgraphicsdisplayconfiguration)）。Tart 的 `tart set` 支持 `--display 1920x1080px`（[Set.swift](https://github.com/openai/tart/blob/main/Sources/tart/Commands/Set.swift)），默认是 1024×768（[Quick Start](https://tart.run/quick-start/)）。需要实测的是缩放/Retina 行为：用 `px` 固定像素，确认客户机报告 1920×1080 且 backing scale 为 1，避免 Spool 的 point/pixel 断言偏移。

**多显示器：不可用。** Tart 维护者在 issue #590 里实测并引用 UTM 文档：

> "Virtualization.Framework does not support multiple displays for macOS guests"
> 两个 display 放在一个 device configuration 里会报 `Error: Invalid virtual machine configuration. More than one display is configured.`；拆成两个 graphics device 则在启动时失败。

issue 至今 open，标签 `not possible atm`；2024 年的 #896 仍回复「Unfortunately, multiple displays are not supported at the moment.」来源：[openai/tart#590](https://github.com/openai/tart/issues/590)、[openai/tart#896](https://github.com/openai/tart/issues/896)、[UTM macOS guest 文档](https://docs.getutm.app/guest-support/macos/)。

**这意味着所有 `multi-display` profile 的 case 在 VZ 客户机里无法执行**：`RM-DISPLAY-001/003/004/005`、`RM-FOCUS-002`、`RM-DISPLAY-002`。不是「结果不好」，而是环境不成立，应按 `BLOCKED` 处理。

**`CGWindowList`：需实测，高置信可用。** 它是 WindowServer 的窗口清单 API，客户机有完整 WindowServer；窗口的 owner pid、bounds、layer 都应正常。风险在于 paravirtual GPU 下某些合成层（如模糊、HDR）可能不同，但这不影响枚举本身。验证方法：客户机内枚举 helper 窗口，比对 owner pid、bounds、layer。

**截图 / ScreenCaptureKit：需实测。** 功能上，ScreenCaptureKit 依赖 WindowServer 和 Screen Recording 授权；客户机有 WindowServer，授权问题见 Q3。表现上，paravirtual GPU 可能改变 capture 的像素格式、色彩空间或帧率；`RM-CAPTURE-001` 验证的是替身生命周期与截图内容，功能层面可能通过，但**截图保真度/视觉材质不能代表真机**。`RM-VISUAL-*` 仍然必须真机人眼判断。

**性能数字：不可用。** 理由不是「VM 一定慢」，而是「不可比」：

- 没有 GPU 直通，客户机是 `AppleParavirtGPU` + Apple5 family，Metal 特性不完整；Tart 维护者明确不指望 VM 里有像样的 Metal 性能（#1032）。
- 宿主调度、虚拟显示、虚拟 HID 都会引入额外抖动；输入延迟（`RM-PERF-002`）和 Engine Loop cadence（`RM-PERF-003`）的数字不能外推到真机。
- `RM-PERF-001`（idle/change/scale）和任何「WindowServer CPU / wakeups」基线都必须在真机上采。

因此性能类 case 应明确留真机；VM 里即使跑，也只能作为「VM 内回归」，不能写成真机通过。

**无头运行：有条件可用。** Tart 的 `tart run --no-graphics` 存在（"Don't open a UI window."），另有 `--vnc` / `--vnc-experimental`（[Run.swift](https://github.com/openai/tart/blob/main/Sources/tart/Commands/Run.swift)）。但 macOS 15 起，Virtualization.framework 在 VM 启动时需要解锁的 `login.keychain`；Tart FAQ 的结论是「connect via Screen Sharing and sign in once」，issue #1146 的维护者更直接：「the only solution left is to Log in via GUI at least once.」此外 Sequoia/Tahoe 镜像还会弹 Local Network 权限提示，需要 GUI 确认，可能阻塞完全无人值守的首次启动。来源：[Tart FAQ](https://tart.run/faq/)、[openai/tart#1146](https://github.com/openai/tart/issues/1146)。这些都可以通过「golden image 里登录一次 + 自动登录 + 预先批准提示」烘进镜像，但**不能假设 clone 出来就能零人工启动**。

另外，`--no-graphics` 只是不打开宿主窗口；VZ 的 VM 配置里仍有虚拟显示，**推断**客户机的 WindowServer 与 Dock 照常启动。验证方法是客户机内 `CGWindowListCopyWindowInfo` 能看到菜单栏/桌面层窗口，且 `SLSCopyManagedDisplaySpaces` 能读到一块显示器。如果这一点不成立，所有 RM case 都无从谈起，应作为第一个 smoke test。

---

## 3. 方案对比：Tart vs UTM vs 自建 VZ

| 维度 | Tart | UTM | 自建 Virtualization.framework |
| --- | --- | --- | --- |
| 搭建成本 | **低**：`brew install`，OCI 镜像 `tart clone`，全 CLI、可脚本化 | **中**：GUI 向导 + `utmctl`；macOS 客户机走 Apple 后端 | **高**：自己写 host app、entitlement、安装/启动/恢复流程 |
| 磁盘 | 官方示例镜像下载 25 GB；`tart create` 默认 50 GB 稀疏盘；APFS clone 近零增量；macOS 27 支持 stacked overlay | IPSW + qcow2；快照额外占空间 | IPSW + 稀疏盘；可用 DiskImageKit overlay，但要自己接 |
| 能否无头 | `--no-graphics`；需一次 GUI 登录/解锁 keychain；Local Network 提示可能阻塞首次启动 | GUI 应用为主；`utmctl` 可启动，但无头支持不如 Tart 明确 | 完全可控（不挂 `VZVirtualMachineView`），但客户机仍需 GUI 会话 |
| 快照重置 | `tart clone`（APFS 秒级）；`tart suspend`/resume；macOS 27 `--stacked` clone | 官方表：macOS 27 客户机支持 snapshots / save states / disposable mode（更早客户机不支持）；QEMU 后端另有快照 | `saveMachineStateTo` / restore（Apple 示例）；磁盘 overlay 需自建 |
| TCC 预置 | 部分官方镜像默认 SIP off → 可改 system TCC.db；PPPC 需 user-approved MDM，且不能授予 ScreenCapture | 同 VZ；SIP 可用 recovery + `csrutil` 切换（需实测）；TCC 同上 | 同 VZ；控制力最强，但所有脚本/镜像流程都要自己维护 |
| 多显示器 | 不支持 | 不支持（Apple 后端） | 不支持 |
| GPU / Metal | paravirtual，Apple5 family，特性受限 | 同 VZ | 同 VZ |
| 维护 / 生态 | OCI 镜像、CI 集成、社区活跃 | GUI、更新频繁、Apple 后端限制多 | 全自担，但可按需裁剪 |
| 适合本任务 | **首选试验载体**：最快验证「客户机能否跑 RM」 | 备选：需要 GUI 观察或 QEMU 后端时 | 只有在前两者被证明可行、且要产品化时才值得 |

补充事实：

- 本报告抓取时 GitHub 上的 Tart 仓库页面是 `openai/tart`；官方文档仍在 `tart.run`。
- `tart clone --stacked` 需要 macOS 27+ 和带 DiskImageKit 支持的 Tart 构建；适合「一次基础镜像 + 每次跑用 overlay 重置」。
- `tart suspend` 是把运行中的 VM 暂停（向 `tart run` 进程发 `SIGUSR1`），不是「回到干净基线」的快照；干净重置用 clone。
- UTM 的官方表按客户机版本列出 Apple 后端仍缺失的特性：clipboard sharing 需客户机 15+、dynamic display resolution 需 14+、save states 需 14+、snapshots/disposable 需 27+。我们的客户机是 27，理论上都满足。

---

## 4. 磁盘与时间预算

### 4.1 本机实测（只读）

| 检查 | 结果 |
| --- | --- |
| `sw_vers` | macOS 27.0.1，build `26A434` |
| `sysctl hw.optional.arm64` | `1` |
| `sysctl hw.memsize` | `25,769,803,776`（24 GiB） |
| `df -h /` | 460 GiB 总，**38 GiB 可用**，26% 使用 |
| `which tart` | 未安装 |
| `/Applications` 中的 UTM | 未安装 |
| `softwareupdate --list-full-installers` | 最新完整安装器：**macOS 27 Golden Gate 27.0.1，`26A434`，17,955,378 KiB ≈ 17.1 GiB**；另有 27.2.1 / 27.2 / 27.0 与 Tahoe 26.x |

### 4.2 占用估算

| 项 | 估算 | 依据 |
| --- | --- | --- |
| macOS 27 完整安装器 | 17.1 GiB | 本机 `softwareupdate` 实测 |
| ipsw（从 Apple 下载） | 约 15–17 GiB | 任务给的是 ~15 GB；与安装器同量级，**未单独验证** |
| Tart 官方示例镜像下载 | 25 GB | [Tart README](https://github.com/openai/tart) |
| `tart create` 默认虚拟磁盘 | 50 GB（稀疏，按实际写入增长） | [Create.swift](https://github.com/openai/tart/blob/main/Sources/tart/Commands/Create.swift) |
| 一台可跑 case 的客户机实际占用 | 约 25–40 GB | 推断：系统 + 工具链 + 构建产物 |
| 克隆 / 快照 | APFS clone 近零增量；stacked overlay 随写入增长 | [Tart FAQ](https://tart.run/faq/) |
| 工具链（CLT + Rust + 仓库） | 约 2–5 GB | 推断；若只拷宿主编好的二进制，可降到 ~0 |

**结论：** 宿主只有 38 GiB 可用。若「下载 ipsw + 安装客户机」同时发生，17 GiB ipsw + 25–40 GB 磁盘已经超了；若拉 25 GB 官方镜像再解出磁盘，也很紧。**建议外置 SSD ≥128 GB，把 Tart 的镜像缓存和 VM 都放外置盘。** 24 GiB 内存跑一台 4–8 GiB 的客户机没问题，但同时跑两台不现实。

### 4.3 时间与人工步骤

以下是估计值（标「推断」），不是实测：

| 步骤 | 估计 |
| --- | --- |
| 安装 Tart | 1–2 分钟 |
| `tart clone` 25 GB 镜像 | 5–40 分钟，取决于带宽 |
| 或下载 ipsw 17 GB | 15–40 分钟 |
| 在 VM 里安装 macOS | 15–40 分钟 |
| 首次 GUI 登录 + 自动登录 + 解锁 keychain | 5–15 分钟（必须人工一次） |
| 安装 CLT + Rust（或改拷宿主二进制） | 10–20 分钟（拷二进制约 1 分钟） |
| 创建 2–3 个 Space + 授予 AX/SR | 5–10 分钟（手工） |
| 构建 Spool | 5–10 分钟 |
| 跑一个 case | 1–2 分钟 |

**从零到「能跑一个 case」的人工步骤约 10–13 个**：装 Tart → 拉镜像/建 VM → 启动 → 登录 → 设自动登录 → 解锁 keychain → 创建 Space → 授权 AX →（授权 SR）→ 装工具链/拷二进制 → 构建 → 跑 case。若做一份预置好的 golden image，后续每次 clone 只需 2–4 步（clone → 启动 → 跑 case → 清理）。

---

## 5. 分层建议

### 5.1 哪些层能搬进 VM

| 层 | 能否进 VM | 说明 |
| --- | --- | --- |
| 单元 / 确定性集成测试 | 不需要 VM | 宿主已经能跑；VM 不增加证据 |
| 单显示器、功能性 RM（WindowServer / AX / SkyLight / Space） | **可以**（需先过 TCC 与 Space 预置） | 这是 VM 的主要价值：隔离、可 clone 重置、不扰动用户桌面 |
| 依赖 Screen Recording 的功能 RM | **有条件**（SR 授权是瓶颈） | `RM-CAPTURE-001` 功能可跑，视觉保真度不代表真机 |
| 多显示器 RM | **不可以** | VZ 不支持 macOS 客户机多显示器 |
| 性能 / 延迟 / cadence | **不可以** | 不可比，不能进验收 |
| 人眼/体感/物理输入 | **不可以** | `human-required` 保持真机 |
| 真实应用（Chrome/Electron/TextEdit）生命周期 | 可以尝试，但收益低 | GPU/合成差异会影响结论；`RM-APP-001` 建议留真机 |
| Stage Manager / 权限拒绝边界 | 不建议 | 强依赖 System Settings 与人类观察；`RM-STAGE-001`、`RM-FAIL-001` 留真机 |

**具体 case 归类（按 `scripts/real-machine-regression list --json`）：**

- **可在 VM 里跑（功能层，单显示器）：** `RM-ENV-001`、`RM-EVT-001`、`RM-AX-001`、`RM-DESKTOP-001`、`RM-WRITE-001`、`RM-CAPTURE-001`（需先解决 SR 授权）、`RM-PROFILE-001`、`RM-INPUT-001`、`RM-INPUT-002`（只取功能断言，不取延迟数字）、`RM-FOCUS-001`、`RM-RECON-001`、`RM-RESTORE-001`、`RM-SPACE-001`、`RM-SPACE-002`、`RM-RULES-001`、`RM-RULES-002`、`RM-RULES-003`、`RM-RULES-004`、`RM-RULES-005`、`RM-RULES-006`、`RM-CLEANUP-001`。`RM-RULES-003` 本来就不需要 GUI；`RM-CAPTURE-001` 能不能进 VM 完全取决于 §2.3 的 SR 实验。
- **必须留真机：** `RM-PERF-001`、`RM-PERF-002`、`RM-PERF-003`（性能/延迟/cadence）；`RM-DISPLAY-001`、`RM-DISPLAY-003`、`RM-DISPLAY-004`、`RM-DISPLAY-005`、`RM-FOCUS-002`（多显示器）；`RM-VISUAL-001`、`RM-VISUAL-002`、`RM-VISUAL-003`、`RM-VISUAL-004`、`RM-STAGE-001`、`RM-FAIL-001`、`RM-DISPLAY-002`（human-required）。
- **可尝试但要有保留：** `RM-APP-001`、`RM-RESCUE-001`（当前 runner 是 `unverified`；VM 里跑通也不能替代真机证据）。

### 5.2 若要做，第一步做什么（便宜、可回退）

**不要在这台只剩 38 GiB 的机器上直接开跑。** 第一步按这个顺序：

1. **准备外置 SSD（≥128 GB）**，把 Tart 缓存、VM、ipsw 都放外置盘。这是唯一需要花钱的一步，也是最容易回退的一步（拔掉即可）。
2. **安装 Tart**（`brew install`，可卸载），**不下载 ipsw**，先看是否有可用的 macOS 27 基础镜像；如果没有，再单独申请下载 ipsw（约 17 GB）。
3. **起一台单显示器、两三个 Space 的客户机**：首次 GUI 登录一次，设自动登录，创建 2–3 个 Space，授予 probe Accessibility（先手工）。
4. **把宿主编好的 `spool-system-probe` 拷进客户机**（`tart run --dir` 或 SSH），**不在客户机里装 Rust/Xcode**，先跑：
   - `RM-ENV-001`（环境与权限）
   - `RM-SPACE-001`（手势）
   - `RM-SPACE-002`（bridged move + membership 读回）
5. **决策门：**
   - 若 `RM-SPACE-001/002` 稳定 PASS → 继续验证 SR 授权与 clone 重置，再考虑把 `core` 的功能性子集搬进 VM。
   - 若只读 API 通过、手势或 move 失败 → 停止扩张，记录「VM 只可用于只读环境检查」，真机回归保持现状。
6. **同时做 Q3 的关键实验**：在 SIP-off 客户机里写 TCC.db 授予 AX+SR → 重启 → `RM-ENV-001` → 重建 probe 再跑，确认授权是否跟随新二进制。这一步决定 VM 能不能进 CI，而不只是手工实验。

**回退成本：** 删掉 VM 目录和外置盘上的缓存即可；宿主不装任何系统级组件（Tart 是普通 app/CLI），不动 TCC、不动显示器配置、不切宿主 Space。这是 VM 方案相对真机回归最大的优势。

---

## 6. 风险与未验证清单

| 风险 | 影响 | 状态 |
| --- | --- | --- |
| 多显示器在 VZ macOS 客户机不可用 | `multi-display` 全部 case 无法进 VM | **已由 issue 证据确认**（#590/#896） |
| Screen Recording 不能由 PPPC 授予 | `RM-CAPTURE-001` 等无法无人值守 | **Apple 官方文档确认** |
| macOS 27 Accessibility PPPC 弃用且用户可改 | 不能用 profile 静默预置 AX | **Apple 官方文档确认** |
| 直接改 system TCC.db 需要 SIP off | 与真机 SIP-on 保真度不同；官方镜像可能不再默认关 SIP | **issue 证据 + 需实测** |
| TCC grant 是否随 probe 重建失效 | 决定 CI 能否按 commit 构建 | **需实测** |
| 客户机无头启动需要一次 GUI 登录/解锁 keychain | 首次启动可能阻塞自动化 | **Tart FAQ / #1146 确认** |
| 手势 payload 在 VM Dock 中是否被接受 | 影响 `RM-SPACE-001/002` | **需实测** |
| bridged move 在 VM WindowServer 中是否生效 | 影响跨 Space 移动类 case | **需实测** |
| ScreenCaptureKit / 截图在 paravirtual GPU 下的保真度 | 视觉类证据不可比 | **需实测** |
| 客户机构建版本与仓库证据 build 不一致 | 证据不可直接对比 | 可控：用 `26A434` 安装器 |
| Space 创建需要 Mission Control 手工操作（或私有 API，未验证） | 每次 clone 后需预置 | 可控：烘进 golden image |
| 本地磁盘只有 38 GiB | 无法同时容纳 ipsw + VM | **本机实测** |
| VM 授权/许可条款 | 需确认 macOS EULA 对 Apple 硬件上 VM 数量的限制 | **未验证**，建议做前查当前 EULA |

---

## 7. 来源

**Apple 官方**

- [Running macOS in a virtual machine on Apple silicon](https://developer.apple.com/documentation/virtualization/running-macos-in-a-virtual-machine-on-apple-silicon) — macOS 客户机安装、`VZMacGraphicsDeviceConfiguration`、save/restore、provisioning options。
- [Installing macOS on a Virtual Machine](https://developer.apple.com/documentation/virtualization/installing-macos-on-a-virtual-machine) — restore image、`VZMacPlatformConfiguration`、安装约束。
- [VZMacGraphicsDeviceConfiguration](https://developer.apple.com/documentation/virtualization/vzmacgraphicsdeviceconfiguration) — `displays` 数组（未文档化多显示器上限）。
- [VZMacGraphicsDisplayConfiguration](https://developer.apple.com/documentation/virtualization/vzmacgraphicsdisplayconfiguration) — `widthInPixels` / `heightInPixels` / `pixelsPerInch`。
- [Privacy Preferences Policy Control](https://developer.apple.com/documentation/devicemanagement/privacypreferencespolicycontrol) — PPPC 需 user-approved MDM，manual install N/A。
- [PrivacyPreferencesPolicyControl.Services](https://developer.apple.com/documentation/devicemanagement/privacypreferencespolicycontrol/services-data.dictionary) — `ScreenCapture` 只能拒绝不能授予；`Accessibility` 在 macOS 27 弃用且用户可覆盖。
- [System Integrity Protection](https://support.apple.com/guide/security/system-integrity-protection-secb7ea06b49/web) — SIP 对所有进程生效，管理员权限不能覆盖。

**Tart / Cirrus**

- [Tart README](https://github.com/openai/tart) — Apple silicon、Virtualization.framework、25 GB 示例镜像。
- [Tart Quick Start](https://tart.run/quick-start/) — `tart clone` / `tart create` / `tart set` / 默认 1024×768。
- [Tart FAQ](https://tart.run/faq/) — macOS 15+ keychain、stacked clone（macOS 27+）、nested virtualization 仅 Linux。
- [Run.swift](https://github.com/openai/tart/blob/main/Sources/tart/Commands/Run.swift) — `--no-graphics`、`--recovery`、`--vnc-experimental`、`--suspendable`。
- [Create.swift](https://github.com/openai/tart/blob/main/Sources/tart/Commands/Create.swift) — 默认磁盘 50 GB。
- [Set.swift](https://github.com/openai/tart/blob/main/Sources/tart/Commands/Set.swift) — `--display 1920x1080px`。
- [Suspend.swift](https://github.com/openai/tart/blob/main/Sources/tart/Commands/Suspend.swift) — `tart suspend`（SIGUSR1）。
- [openai/tart#590](https://github.com/openai/tart/issues/590) — VZ 不支持 macOS 客户机多显示器；精确报错。
- [openai/tart#896](https://github.com/openai/tart/issues/896) — 多分辨率/多显示器仍不支持。
- [openai/tart#501](https://github.com/openai/tart/issues/501) — `AppleParavirtGPU`、Metal workload 限制、Apple 回复「currently not supported」。
- [openai/tart#1032](https://github.com/openai/tart/issues/1032) — 无 GPU 直通；客户机 Apple5 vs 宿主 Apple9；维护者对 Metal 性能的判断。
- [openai/tart#1115](https://github.com/openai/tart/issues/1115) — 部分镜像默认 SIP off；`tart run --recovery` + `csrutil` 可切换。
- [openai/tart#1146](https://github.com/openai/tart/issues/1146) — 无头启动需要 GUI 登录一次；Local Network 提示阻塞自动化。

**UTM**

- [UTM — macOS guest support](https://docs.getutm.app/guest-support/macos/) — Apple 后端；clipboard 15+、dynamic resolution 14+、save states 14+、snapshots/disposable 27+。

**本仓库**

- `crates/spool-platform/src/skylight.rs:230-271` — private CGEvent fields、`DockControl(30)` / `Gesture(29)`、field `4205` IOHID payload。
- `crates/spool-platform/src/window_space_worker/backend.rs:200-250` — `SLSBridgedMoveWindowsToManagedSpaceOperation`、dispatcher、legacy fallback。
- `docs/reference/window-move-without-animation.md:12-14` — `SLSMoveWindow` / `SLSSetWindowTransform` 对外部窗口是假阳性。
- `docs/reference/yabai-hammerspoon-space-move-research.md` — macOS 27 bridged move 调研。
- `.scratch/space-restore-bug/gesture-landing.md` — 手势在真机 10/10 落地与 payload 布局。
- `docs/agents/real-machine-regression.md` — 环境 profile（`multi-space`、`multi-display`、`screen-recording` 等）与 case 定义。
- `scripts/real-machine-regression` — case registry 与执行契约。

**本机只读检查**

- `sw_vers`、`sysctl hw.optional.arm64 hw.memsize`、`df -h /`、`which tart`、`ls /Applications | grep -i utm`、`softwareupdate --list-full-installers`（只列不装）。

---

## 8. 一句话结论（复述）

**值得做一次有边界的 spike，不值得整体迁移：单显示器 + 两三个 Space 的 macOS 27 Tart 客户机最可能承载功能型 RM，但多显示器、性能/体感、以及无人值守的 Screen Recording 授权仍然是硬边界；第一条要花的是外置 SSD（≥128 GB）+ 一个约 17–25 GB 的 macOS 27 镜像，宿主当前 38 GiB 可用空间不够稳妥。**
