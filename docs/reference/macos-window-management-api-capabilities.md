# macOS 窗口管理私有 API 能力调研：Paneru 与 yabai

> 核查日期：2026-11-14。本机 SDK 为 macOS 27.0；本文只做源码、头文件、项目文档与 issue 的静态核查，没有关闭 SIP、注入 Dock、修改真实窗口或做跨版本运行测试。
>
> - Paneru：`karinushka/paneru`，默认分支 `main`，HEAD `ad97c84aa20bf99cfc6db72da9afd1dc36c27874`（2026-11-14，版本 `0.5.3`）。
> - yabai：`asmvik/yabai`（原 `koekeishiya/yabai`），`master`，HEAD `b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1`（2026-11-11，版本基线 `7.1.25`，含未发布提交）。
> - yabai Wiki 快照：`f3908a3346eacd0d689d845990001abf19d09a13`。Wiki 是项目第一方文档，但不是代源码；正文在版本冲突处以源码和 changelog 为准。

## 1. 结论先行

### 1.1 对 Spool 的直接结论

1. **Paneru 没有 scripting addition、Dock 注入、root helper、关闭 SIP 或 arm64e 注入链。** 它直接链接 `SkyLight.framework`，用公开 Accessibility API 加少量未文档化 AX 属性、SkyLight/CGS 私有符号完成工作。源码和 README 只要求 Accessibility；配置文档明确写着 `Disabling System Integrity Protection (SIP) is not required`。
2. **“无动画移动/缩放”的关键不是 SkyLight 写 frame，而是公开 AX setter 加应用级 `AXEnhancedUserInterface` 临时关闭。** Paneru 和 yabai 都采用这个组合；可写不等于不产生动画，也不保证所有应用支持该属性，最终仍应读回 `AXPosition`/`AXSize` 验证。
3. **yabai 的普通 daemon 可以链接并直接调用 SkyLight 私有 API。** 查询、窗口枚举、几何读取、普通 PSN/PID 映射、自有 overlay/proxy 窗口、以及一部分 window-to-Space 写入，都不在 SA payload 内；不能因为“用了私有 API”就推断必须关闭 SIP。
4. **yabai 真正需要 SA 的核心是 Dock 的 universal-owner 权限和 Dock 内部 Space 数据模型。** 跨应用窗口的 opacity、shadow、sticky、layer、PiP 视觉变换、Space 创建/销毁/重排及部分 Space 聚焦路径，在源码结构中由注入 Dock 的 payload 执行。
5. **“关闭 SIP”不是充分条件。** SA 还要安装 payload、以 root 执行 `yabai --load-sa`、通过 `task_for_pid` 注入 Dock；Apple Silicon 还要 `-arm64e_preview_abi`。窗口动画另需 Screen Recording。
6. **当前 yabai HEAD 的 SA 明确不支持 macOS 27。** daemon 的版本表认识 macOS 27，但 SA 自己的 `verify_os_version()` 只接受到 26；Golden Gate 的 offset/patch 仍在 open issue 中，不应把上游 HEAD 的 SA 当作 macOS 27 可用。
7. **2026-11-17 的 Spool 运行时复核补充：** macOS 27.0.1 build 26A434、SIP-on 下 `SLSBridgedMoveWindowsToManagedSpaceOperation` ObjC class 仍存在，但 `__ZL54SLSPerformAsynchronousBridgedWindowManagementOperationP47SLSAsynchronousBridgedWindowManagementOperation` 不可由 `dlsym` 解析；`SLSMoveWindowsToManagedSpace` 符号仍可解析。Spool 因此采用 bridged 优先、旧 SLS 符号 fallback 和 membership 读回提交，不把 dispatch 返回当成功。
8. **当前 yabai 的“无 SA 能力”比旧 Wiki 清单更宽。** 7.1.19 起 `space --focus` 可用合成手势在 SIP-on 下工作；7.1.25 起 `window --space` 可用 `SLSBridgedMoveWindowsToManagedSpaceOperation` 在 SIP-on 下移动窗口。旧 Wiki 中“move/swap space 需要 SIP-off”的泛化结论已部分过期，但 create/destroy/reorder Space 仍是 SA 能力。
9. **2026-12-18 Spool macOS 27.0.1（arm64, SIP-on）原型实测补充：** 不注入 Dock、不关闭 SIP 时，Space 生命周期可通过三条路径完成：`createSpace` 经 `CoreDockSendNotification("com.apple.expose.awake")` 打开 Mission Control 后在 `WindowManager` 的 AX 树按压 `AXIdentifier == "mc.spaces.add"` 按钮并以 `SLSCopyManagedDisplaySpaces` 读回；`destroySpace` 在同一 AX 树定位 `mc.spaces.list` 对应项并执行 `AXRemoveDesktop`（先按普通桌面与最后一个桌面护栏拒绝）；`moveSpace` 直接调用 SkyLight 私有 SPI `SLSMoveManagedSpaceToDisplayIndex` 后轮询读回。三项能力均为 **owner 明确要求** 落地：已知 Mission Control 弹窗闪烁、私有 SPI 与 AX 节点随 macOS 版本演进可能失效，后续若出现稳定公开接口或更低侵入机制应优先替换。

### 1.2 证据与权限边界

| 层级 | 本文定义 | 需要什么 | 证据边界 |
| --- | --- | --- | --- |
| 公开 AX | Apple 公开的 `AXUIElement*`、`AXObserver*`、`AXValue*`、`AXIsProcessTrustedWithOptions` 及公开属性常量 | Accessibility TCC；部分写操作还取决于目标元素自身是否 settable | 只能证明 API 可调用，不能保证应用接受任意 frame |
| 未文档化 AX | 以字符串传入的 `AXEnhancedUserInterface`、`AXFullScreen`、`AXExpose*`、`__fence` 等 | 仍走 AX/TCC，但属 SPI，不保证存在或语义稳定 | 当前 SDK 公开头文件未给出这些名字；需逐应用/逐系统验证 |
| 普通私有 API | 普通进程直接链接/解析 `SkyLight`/CGS/SLS 符号 | Accessibility 通常仍是 daemon 的启动前提；没有 SA 路径 | 符号存在、调用返回成功，都不等于可修改任意第三方窗口 |
| SA / Dock 注入 | payload 在 `Dock.app` 地址空间执行，daemon 通过 Unix socket 发 opcode | root、部分关闭 SIP、`task_for_pid`；Apple Silicon 还要 arm64e preview; 见下 | 多数 payload 函数忽略 `CGError`；client 的 `true` 只表示 socket 往返，不表示动作生效 |
| 关闭 SIP 后仍需额外条件 | 例如动画、PiP、Space topology | SA loaded + OS-specific offsets/patterns + 权限 | “SIP off”本身不会注入 payload，也不会授予 Screen Recording |

**源码里没有证据的项，本文一律写“不确定/需实测”**，尤其是“某个 SLS 符号是否在所有 macOS 版本上对第三方窗口生效”和“某个未文档化 AX 属性是否被特定应用识别”。

### 1.3 快速对比

| 能力 | Paneru | yabai 普通 daemon | yabai SA / SIP-off |
| --- | --- | --- | --- |
| 窗口枚举与 AX ↔ WindowID | AX + SkyLight query + `_AXUIElementGetWindow` | AX + SkyLight query + 私有 AX 桥接 | 不需要 |
| 移动/缩放真实窗口 | AX position/size | AX position/size | SA 可做 WindowServer 移动，但真实 resize 仍主要走 AX |
| 无动画移动/缩放 | AX + 临时关闭 `AXEnhancedUserInterface` | AX + `AX_ENHANCED_UI_WORKAROUND` | 不解决真实 frame resize；proxy 动画走另一条路径 |
| 焦点/激活 | AX raise + 私有 PSN/raw event | AX raise + 私有 PSN；SA 焦点调用默认不启用 | 可改 Dock 内部 front window，但不是当前默认路径 |
| 跨应用层级/透明度/阴影/sticky | 只控制自有 overlay；有窗口亮度写调用 | 读 level/alpha/tag；自有 proxy 可写 | 是，第三方窗口写入主要需要 SA |
| Space 查询 | 是 | 是 | 不需要 |
| Space 聚焦/移动 | Paneru 不切 native Space | 查询、gesture focus、bridged window-to-Space | create/destroy/reorder 及部分聚焦路径需要 SA |
| 窗口动画/屏幕捕获 | 无 | `SLSHWCaptureWindowList` + 自有 proxy | SA 交换原窗口/proxy；另需 Screen Recording |

**读法：** “普通 daemon”只表示当前 yabai 源码没有把调用放进 Dock payload，不代表这些私有调用在任意 macOS 版本、任意窗口所有权下都成功。凡涉及第三方窗口的写操作，仍必须做运行时几何/状态验证。

## 2. Paneru 私有 API 总表

### 2.1 接入与权限模型

Paneru 在 `src/manager/skylight.rs` 用 `#[link(name = "SkyLight", kind = "framework")]` 直接链接私有框架；`build.rs` 把 SDK 内的 `PrivateFrameworks` 和 Carbon framework 目录加入链接搜索路径。它没有 `dlopen`，只有可选的 `SLSWindowIteratorGetCornerRadii` 通过 `dlsym(RTLD_DEFAULT, ...)` 探测。README 说明安装后要授予 Accessibility；配置文档说明不需要关闭 SIP。仓库中没有 SA、`task_for_pid` 注入、root helper 或 entitlements 文件；`app_launcher` 的 ad-hoc `codesign` 只给生成的启动 wrapper 签名，用于稳定 TCC 身份，不是私有 API 的权限开关。

- 链接与构建：[`src/manager/skylight.rs:11`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/skylight.rs#L11)、[`build.rs:56`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/build.rs#L56)、[`Cargo.toml:60`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/Cargo.toml#L60)。
- Accessibility 请求与检查：[`src/manager.rs:915`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L915)。
- SIP 边界：[`CONFIGURATION.md:512`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/CONFIGURATION.md#L512)。
- Paneru 自己也说明架构参考了 yabai 的未文档化函数用法：[`README.md:59`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/README.md#L59)。
- 无 entitlements 的 bundle 描述：[`assets/Info.plist:1`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/assets/Info.plist#L1)；ad-hoc wrapper 签名：[`src/platform/app_launcher.rs:158`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/platform/app_launcher.rs#L158)。源码还记录了 ad-hoc cdhash 变化导致 TCC 条目失效的运维问题：[`src/manager.rs:953`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L953)。

### 2.2 符号与调用点

下表的“权限”指源码显式或文档显式支持的最低要求；“普通 SPI”仍可能因目标窗口所有权和系统版本失败。

| 符号 / SPI | 能力 | 调用位置 | 调用上下文、返回值与权限特征 | SA / SIP |
| --- | --- | --- | --- | --- |
| `_AXUIElementGetWindow` | AX 元素到 CGWindowID | [`src/manager/windows.rs:345`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/windows.rs#L345)、[`src/manager/app.rs:459`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/app.rs#L459) | 窗口发现、AX 通知解析和 brute-force 中调用；返回非零 AX/OSStatus 或零 ID 即失败；需要 Accessibility | 否 |
| `AXUIElementRef + 0x10`（私有对象布局） | 直接从 AX 对象读 pid | [`src/manager/windows.rs:962`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/windows.rs#L962) | 不是函数；把 AX 指针偏移 0x10 后读 `pid_t`，失败时 pid 为 0；依赖未文档化对象布局，但没有证据表明它单独增加权限 | 否 |
| `_AXUIElementCreateWithRemoteToken` | 为 inactive Space 的窗口构造 AX 元素 | [`src/manager.rs:818`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L818) | 构造 0x14 字节 token（pid、magic `0x636f636f`、element id），枚举 `0..0x7fff`；返回 AX 元素或 null；最多并发 2 个扫描、总预算 250 ms；需要 AX | 否 |
| `AXEnhancedUserInterface`（读取） | 查询应用是否启用 enhanced UI | [`src/manager/windows.rs:181`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/windows.rs#L181) | 对 `AXUIElementCreateApplication(pid)` 读取；属性不存在/无值时缓存为 absent；Accessibility 权限下仍有应用差异 | 否 |
| `AXEnhancedUserInterface`（写入） | 临时抑制应用驱动的移动/缩放动画 | [`src/manager/windows.rs:204`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/windows.rs#L204)、[`src/manager/windows.rs:548`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/windows.rs#L548) | position/size 前写 `false`，操作结束写回 `true`；使用 per-PID 计数、错误后读回验证；属性是未文档化 AX 字符串 | 否 |
| `AXFullScreen` | 读取窗口全屏状态 | [`src/util.rs:193`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/util.rs#L193) | 公开 `AXUIElementCopyAttributeValue` 加未文档化属性名；读取失败按 `false` 处理 | 否 |
| `AXExposeShowAllWindows`、`AXExposeShowFrontWindows`、`AXExposeShowDesktop`、`AXExposeExit` | 检测 Mission Control / Show Desktop | [`src/platform/mission_control.rs:52`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/platform/mission_control.rs#L52)、[`src/platform/mission_control.rs:114`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/platform/mission_control.rs#L114) | 对 Dock 的 `AXUIElementCreateApplication(pid)` 注册 AXObserver；只观测，不触发；未文档化通知名 | 否 |
| `SLSMainConnectionID` | 取得 WindowServer 主连接 | [`src/manager.rs:223`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L223)、[`src/platform/notify.rs:36`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/platform/notify.rs#L36) | daemon 启动时取得一次；返回值不是错误码，后续 SLS 调用都用它 | 否 |
| `SLSRegisterConnectionNotifyProc` | 订阅 Space / 窗口生命周期通知 | [`src/platform/notify.rs:44`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/platform/notify.rs#L44) | 注册 SpaceCreated/CurrentChanged/Destroyed/SpaceWindowDestroyed；返回 OSStatus，失败终止注册 | 否 |
| `SLSSpaceGetType` | 判断 Space 类型（用户/fullscreen/system） | [`src/manager.rs:413`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L413)、[`src/platform/notify.rs:94`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/platform/notify.rs#L94) | 当前 Space fullscreen 判断和通知过滤；直接返回整数 | 否 |
| `SLSManagedDisplayGetCurrentSpace` | 查显示器当前 Space | [`src/manager.rs:418`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L418) | 以 display UUID 查 Space ID；无显式 error，失败时只能看返回值 | 否 |
| `SLSCopyManagedDisplaySpaces` | 枚举 display → Space 列表 | [`src/manager.rs:246`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L246) | 返回 retained CFArray；代码把 null 映射为 `PermissionDenied`，但这不是 TCC 的唯一解释 | 否 |
| `SLSGetSpaceManagementMode` | 检查 “Displays have separate Spaces” | [`src/manager.rs:986`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L986) | 返回 `1` 表示 separate Spaces；初始化前置条件 | 否 |
| `SLSCopyActiveMenuBarDisplayIdentifier` | 查当前菜单栏显示器 UUID | [`src/manager.rs:310`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L310) | 返回 retained CFString/null；用于 active display | 否 |
| `SLSGetDisplayMenubarHeight` | 查菜单栏高度 | [`src/manager.rs:381`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L381) | 返回 CGError；值写进 `u32`，失败后仍可能使用零值 | 否 |
| `CGDisplayCreateUUIDFromDisplayID`、`CGDisplayGetDisplayIDFromUUID` | CGDisplayID ↔ ColorSync UUID | [`src/manager/display.rs:55`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/display.rs#L55) | 在 Paneru 的 SkyLight block 中声明；本地 SDK 的公开 `ColorSync.tbd` 有符号但公开头文件未给出声明，按未文档化 SPI 处理 | 否 |
| `_SLPSGetFrontProcess` | 查前台 ProcessSerialNumber | [`src/manager/app.rs:382`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/app.rs#L382) | 返回 OSStatus；仅用于 `is_frontmost` 比较 | 否 |
| `SLSGetConnectionIDForPSN` | PSN → WindowServer connection | [`src/manager.rs:327`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L327) | 返回 CGError；connection 为 0 视为未找到 | 否 |
| `SLSGetWindowOwner`、`SLSConnectionGetPID` | window → owner connection → pid | [`src/manager.rs:616`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L616) | 两条 CGError 链；代码只在都成功且 pid 非零时返回 owner | 否 |
| `SLSCopyAssociatedWindows` | 查主窗口关联的 child/tab 窗口 | [`src/manager.rs:355`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L355) | 返回 retained CFArray；用于 WebKit/原生 tab 发现 | 否 |
| `SLSCopyWindowsWithOptionsAndTags` | 按 Space/owner 枚举窗口 | [`src/manager.rs:667`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L667) | 返回 retained CFArray/null；`options` 为 `0x2` 或 `0x7`（含 minimized） | 否 |
| `SLSWindowQueryWindows`、`SLSWindowQueryResultCopyWindows` | 把 window ID 数组变成查询结果/迭代器 | [`src/manager.rs:629`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L629)、[`src/manager.rs:702`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L702) | 返回 retained CFType；null 视为 NotFound | 否 |
| `SLSWindowIteratorAdvance`、`SLSWindowIteratorGetParentID`、`SLSWindowIteratorGetWindowID`、`SLSWindowIteratorGetTags`、`SLSWindowIteratorGetAttributes` | 迭代窗口并过滤 candidate | [`src/manager.rs:649`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L649) | `Advance` 是 bool；其余返回整数/ID；tag/attribute 是未文档化位图，源码只用已知掩码 | 否 |
| `SLSWindowIsOrderedIn` | 判断窗口是否在窗口列表内 | [`src/manager.rs:536`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L536) | 返回 OSStatus，同时写 `u8`；用于关闭/无序窗口判定 | 否 |
| `SLSFindWindowAndOwner` | 屏幕点 → window + owner | [`src/manager.rs:486`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L486) | 返回 OSStatus；必要时用排除参数重试；用于鼠标命中测试 | 否 |
| `SLSGetCurrentCursorLocation` | 读全局鼠标位置 | [`src/manager.rs:549`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L549) | 返回 CGError；只读 | 否 |
| `_SLPSSetFrontProcessWithOptions` | 把目标进程及其窗口置前 | [`src/manager/windows.rs:936`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/windows.rs#L936) | 返回 CGError，但调用处忽略；`CPS_USER_GENERATED` 为 `0x200` | 否 |
| `SLPSPostEventRecordTo` | 向目标进程投递 raw key-window event | [`src/manager/windows.rs:646`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/windows.rs#L646)、[`src/manager/windows.rs:905`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/windows.rs#L905) | 手写 0xf8 字节事件；返回 CGError，调用处忽略；macOS 14 有已知 SIGABRT，Paneru 直接跳过该路径，见 [issue #123](https://github.com/karinushka/paneru/issues/123) | 否 |
| `SLSSetWindowListBrightness` | 调整窗口列表亮度/遮暗 | [`src/manager.rs:586`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs#L586) | 返回 CGError，但只记 debug；不保证每个 OS 都支持；配置/README 未要求 SIP-off | 否 |
| `SLSWindowIteratorGetCornerRadii` | 读窗口圆角 | [`src/manager/windows.rs:997`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/windows.rs#L997) | `dlsym(RTLD_DEFAULT, ...)` 可选探测；源码注释称仅 macOS 26.x 存在，其他版本返回 null 并降级 | 否 |

### 2.3 Paneru 的依赖分层

- **只靠链接/加载 SkyLight 即可尝试**：本表中的 `SLSMainConnectionID`、`SLSRegisterConnectionNotifyProc`、`SLS*` 查询/枚举迭代器、`SLSFindWindowAndOwner`、`SLSGetCurrentCursorLocation`、`SLSSetWindowListBrightness`，以及自有 overlay/proxy 相关调用；不需要 SA。符号不存在或权限/所有权限制时仍会失败。
- **依赖 Accessibility**：`AXUIElement*` 的所有调用、`AXEnhancedUserInterface`、`AXFullScreen`、`AXExpose*` 通知、`_AXUIElementGetWindow`、`_AXUIElementCreateWithRemoteToken`；Paneru 在启动时主动请求 AX 权限。
- **依赖注入 / 签名特权 / 关闭 SIP**：**未发现**。Paneru 没有 SA payload，也没有 `task_for_pid`、Mach 注入、privileged helper 或 SIP 检查。代码签名只影响 TCC 条目的稳定匹配；源码没有发现 entitlement 要求。
- **不确定/需实测**：`SLSSetWindowListBrightness` 等普通 SLS 写调用在 macOS 27、全屏 Space、无动画/Stage Manager 等状态下的成功率和副作用；源码未做能力探测。
- **Screen Recording**：Paneru 的 README 未要求该权限；它的窗口枚举使用 WindowServer metadata，不使用 `SLSHWCaptureWindowList`。

### 2.4 公开 AX 与“声明但未调用”

Paneru 通过 `AXUIElementCopyAttributeValue`、`AXUIElementSetAttributeValue`、`AXUIElementPerformAction` 读写 `AXPosition`、`AXSize`、`AXRole`、`AXSubrole`、`AXTitle`、`AXIdentifier`、`AXFocusedWindow`、`AXWindows`、`AXMinimized`，并执行 `kAXRaiseAction`。这些函数本身是公开 AX；Paneru 把它们和私有 SLS 声明放在同一个 `unsafe extern` 块并不改变它们的 ABI 类别。调用点见 [`src/manager/windows.rs:839`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/windows.rs#L839)、[`src/util.rs:162`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/util.rs#L162)。

`skylight.rs` 中以下四项虽然声明过，但当前调用点被注释掉，不能算 Paneru 的实际能力：[`SLSGetWindowBounds`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/skylight.rs#L50)、[`SLSMoveWindow`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/skylight.rs#L58)、[`SLSCopyManagedDisplayForWindow`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/skylight.rs#L71)、[`SLSCopyBestManagedDisplayForRect`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/skylight.rs#L87)。当前 Paneru 的真实几何写入仍是 AX：`set_ax_position` 和 `set_ax_size` 位于 [`src/manager/windows.rs:596`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/windows.rs#L596) 和 [`src/manager/windows.rs:621`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/windows.rs#L621)。

Paneru 没有 Space 创建/删除/重排实现；项目 issue 仍把 native Space 支持列为 open 需求：[issue #326](https://github.com/karinushka/paneru/issues/326)。Paneru 也没有对第三方窗口设置长期 sub-level 的实现；它只用 `NSWindow` 创建自己的浮动 overlay，见 [`src/overlay.rs:213`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/overlay.rs#L213)。项目对 always-on-top 的讨论见 [issue #88](https://github.com/karinushka/paneru/issues/88)。

## 3. yabai 私有 API / SA API 总表

### 3.1 运行层级

| 层级 | 代码位置 | 能力边界 |
| --- | --- | --- |
| 普通 daemon | [`src/yabai.c:261`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/yabai.c#L261) | 主进程拒绝 root，启动时要求 Accessibility 和 separate Spaces；直接链接 `Carbon`、`Cocoa`、`CoreServices`、`CoreVideo`、`SkyLight`；可读私有元数据，也可操作自己创建的 proxy/overlay |
| Dock SA payload | [`src/osax/payload.m:44`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L44) | 在 Dock 地址空间执行，修改 Dock 私有 Space 模型和对第三方窗口的 WindowServer 属性 |
| SA client | [`src/sa.m:301`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/sa.m#L301) | 检查 `CSR_ALLOW_UNRESTRICTED_FS` 与 `CSR_ALLOW_TASK_FOR_PID`；root-only；Unix socket 发送 opcode |
| injection loader | [`src/osax/loader.m:121`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/loader.m#L121) | 定位 Dock pid，`task_for_pid`，`mach_vm_allocate/write/protect`，远程线程调用 `dlopen(payload)` |
| arm64e 条件 | [`src/sa.m:317`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/sa.m#L317)、[`makefile:30`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/makefile#L30) | SA payload 编译为 `x86_64` + `arm64e`；Apple Silicon load 前检查 `kern.bootargs` 中是否有 `-arm64e_preview_abi` |

官方 Wiki 的 SA 安装说明明确写“Mach APIs 注入 Dock，需要 root”，并要求 sudoers 免密执行 `yabai --load-sa`：[Wiki: Configure scripting addition](https://github.com/asmvik/yabai/wiki/Installing-yabai-(latest-release)#configure-scripting-addition)。

### 3.2 daemon 侧（不经过 SA）的私有符号

“普通”不等于“公开”或“保证支持”；这里的判据是当前源码把调用放在 daemon 而不是 payload 中。除特别注明外，yabai 启动时已经要求 Accessibility。

| 符号（逐个） | 能力 | 调用位置 | 上下文、返回与边界 | SA 依赖 |
| --- | --- | --- | --- | --- |
| `_AXUIElementGetWindow` | AX 元素 → CGWindowID | [`src/misc/helpers.h:499`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/misc/helpers.h#L499) | 失败时把 `wid` 留为 0；不检查 AXError | 否 |
| `_AXUIElementCreateWithRemoteToken` | inactive Space 的 AX 元素发现 | [`src/window_manager.c:1668`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L1668) | 与 Paneru 相同的 `0x14` token 和 `0..0x7fff` element id 扫描；需要 AX | 否 |
| `SLSMainConnectionID`、`SLSNewConnection`、`SLSReleaseConnection` | 取得/创建/释放 WindowServer 连接 | [`src/yabai.c:143`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/yabai.c#L143)、[`src/window_manager.c:607`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L607) | `SLSMainConnectionID` 返回整数；`SLSNewConnection`/`ReleaseConnection` 返回 CGError；动画 proxy 使用独立 connection | 否 |
| `SLSRegisterConnectionNotifyProc` | 订阅 Space/窗口通知 | [`src/yabai.c:311`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/yabai.c#L311) | 注册 1204、1327、1328、808、1202、804 等事件；返回 CGError；具体 payload 的 ABI 是未文档化整数/结构 | 否 |
| `SLSRequestNotificationsForWindows` | 为窗口列表请求通知 | [`src/event_loop.c:33`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/event_loop.c#L33) | 返回 CGError；列表由上层传入 | 否 |
| `_SLPSGetFrontProcess` | 查前台 PSN | [`src/application.c:106`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/application.c#L106)、[`src/window_manager.c:1344`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L1344) | 返回 OSStatus；调用处未检查 | 否 |
| `SLSGetConnectionIDForPSN` | PSN → connection | [`src/application.c:135`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/application.c#L135) | 返回 CGError；用于 application 初始化 | 否 |
| `SLSGetWindowOwner`、`SLSGetConnectionPSN`、`SLSConnectionGetPID` | window/connection → owner/PSN/pid | [`src/window.c:135`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L135)、[`src/window_manager.c:938`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L938) | 返回 CGError；这三者用于发现、聚焦和窗口归属 | 否 |
| `SLSCopyWindowsWithOptionsAndTags` | 按 Space/owner 枚举窗口 | [`src/space.c:25`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/space.c#L25)、[`src/process_manager.c:113`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/process_manager.c#L113) | retained CFArray/null；`options` 包含 minimized 时不同 | 否 |
| `SLSWindowQueryWindows`、`SLSWindowQueryResultCopyWindows`、`SLSWindowIteratorGetCount`、`SLSWindowIteratorAdvance`、`SLSWindowIteratorGetParentID`、`SLSWindowIteratorGetWindowID`、`SLSWindowIteratorGetTags`、`SLSWindowIteratorGetAttributes`、`SLSWindowIteratorGetLevel` | query/iterator、父窗口、tag、attribute、level | [`src/space.c:31`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/space.c#L31)、[`src/window.c:878`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L878)、[`src/window.c:930`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L930) | 指针返回和 bool 迭代结果需 null/空数组处理；`GetCount` 指示记录数；类型为未文档化 CF 容器 | 否 |
| `SLSCopyAssociatedWindows` | 查关联 windows | [`src/window_manager.c:841`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L841)、[`src/event_loop.c:1371`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/event_loop.c#L1371) | retained CFArray/null；用于窗口树和事件关联 | 否 |
| `SLSCopyWindowProperty` | 读 `kCGSWindowTitle` | [`src/window.c:713`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L713) | 返回 `CFTypeRef`；调用处不检查 CGError，只在 value 非 null 时使用 | 否 |
| `SLSCopySpacesForWindows` | window → Space membership，并据此判断 sticky | [`src/window.c:67`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L67)、[`src/window.c:843`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L843) | retained CFArray；selector `0x7`；空数组不等于 API 错误 | 否 |
| `SLSWindowIsOrderedIn` | 判断窗口是否 in window list | [`src/window.c:668`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L668)、[`src/window_manager.c:2459`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L2459) | 返回 CGError 并写 uint8；用于 scratchpad 可见/无序判断 | 否 |
| `SLSGetWindowBounds`、`SLSGetWindowLevel`、`SLSGetWindowSubLevel`、`SLSGetWindowAlpha` | 读第三方窗口几何、层级、alpha | [`src/window.c:31`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L31)、[`src/window.c:865`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L865)、[`src/window.c:899`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L899)、[`src/window.c:954`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L954) | 前三个是 CGError/out-param；`GetWindowSubLevel` 新系统优先走原始 Mach；alpha 为 float | 否 |
| `CGSGetConnectionPortById`、`mig_get_special_reply_port` | 原始 Mach IPC 读取 sub-level | [`src/yabai.c:148`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/yabai.c#L148)、[`src/window.c:930`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L930) | `macho_find_symbol()` 在 SkyLight 中找 `_CGSGetConnectionPortById`；`mach_msg` 返回值未检查 | 否 |
| `SLSFindWindowAndOwner` | 屏幕点 → window/owner | [`src/window_manager.c:950`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L950) | 返回 OSStatus；多次过滤重试；用于鼠标/焦点 | 否 |
| `SLSGetCurrentCursorLocation` | 读 cursor | [`src/display_manager.c:235`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/display_manager.c#L235)、[`src/window_manager.c:981`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L981) | 返回 CGError；只读 | 否 |
| `SLSCopyManagedDisplays`、`SLSManagedDisplayGetCurrentSpace`、`SLSCopyManagedDisplayForWindow`、`SLSCopyBestManagedDisplayForRect`、`SLSCopyManagedDisplayForSpace`、`SLSCopyManagedDisplaySpaces`、`SLSSpaceGetType`、`SLSSpaceCopyName`、`SLSGetSpaceManagementMode` | display/Space metadata | [`src/display.c:184`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/display.c#L184)、[`src/space.c:5`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/space.c#L5)、[`src/display_manager.c:172`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/display_manager.c#L172) | 多数返回 retained CF/String 或 CGError；Space type 直接返回 int；初始化检查 management mode | 否 |
| `CGDisplayCreateUUIDFromDisplayID`、`CGDisplayGetDisplayIDFromUUID` | ColorSync display UUID 映射 | [`src/display.c:103`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/display.c#L103)、[`src/window.c:42`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L42) | 未文档化 C SPI；没有错误码包装 | 否 |
| `SLSCopyActiveMenuBarDisplayIdentifier`、`SLSSetActiveMenuBarDisplayIdentifier`、`SLSCopyBestManagedDisplayForPoint`、`SLSManagedDisplayIsAnimating`、`SLSGetMenuBarAutohideEnabled`、`SLSGetRevealedMenuBarBounds`、`SLSGetDisplayMenubarHeight`、`SLSGetDockRectWithReason`、`CoreDockGetAutoHideEnabled`、`CoreDockGetOrientationAndPinning`、`SLSSetMenuBarInsetAndAlpha` | 菜单栏、Dock、active display 的读写 | [`src/display_manager.c:93`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/display_manager.c#L93)、[`src/display_manager.c:297`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/display_manager.c#L297)、[`src/window_manager.c:796`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L796) | 返回 CFString/CGError/bool/int；`SLSGetRevealedMenuBarBounds` 在 arm64 上被源码注释为 broken，改用 display bounds + menubar height；menubar alpha 写是普通 daemon 路径 | 否 |
| `SLSSpaceSetFrontPSN` | 指定 Space 的前台 PSN | [`src/event_loop.c:371`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/event_loop.c#L371)、[`src/window_manager.c:2116`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L2116) | 返回 CGError；在 `skip_window_focus_animation` 的 SIP-on 合成手势路径中使用 | 否 |
| `SLSProcessAssignToSpace`、`SLSProcessAssignToAllSpaces` | 把进程分配到 Space/所有 Space | [`src/space_manager.c:1074`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/space_manager.c#L1074) | 返回 CGError；源码无 SA gate；具体版本是否持续生效未做运行测试 | 否 / 需实测 |
| `SLSMoveWindowsToManagedSpace` | 把窗口列表移动到指定 Space | [`src/space_manager.c:665`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/space_manager.c#L665) | 返回 void；普通路径在旧系统可直接使用；现代系统优先 bridged operation | 否，见下一行 |
| `SLSPerformAsynchronousBridgedWindowManagementOperation` + `SLSBridgedMoveWindowsToManagedSpaceOperation` + `initWithWindows:spaceID:` | SIP-on 的异步 window-to-Space 移动 | [`src/yabai.c:149`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/yabai.c#L149)、[`src/space_manager.c:667`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/space_manager.c#L667) | 运行时解析 mangled `__ZL54...` 符号和 ObjC class；异步操作没有完成回执；7.1.25 changelog 与 [issue #2788](https://github.com/asmvik/yabai/issues/2788) 记录 macOS 26.4+ SIP-on 可用 | 否 |
| `SLSSpaceSetCompatID`、`SLSSetWindowListWorkspace` | 旧兼容 Space 移动 fallback | [`src/space_manager.c:679`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/space_manager.c#L679) | 在 SA 移动失败后设置/清除 compat ID；返回 CGError 未检查；是否为有效能力需按 OS 实测 | 否 / 需实测 |
| `SLSNewWindowWithOpaqueShapeAndContext`、`SLSReleaseWindow`、`SLSSetWindowShape`、`SLSSetWindowOpacity`、`SLSSetWindowAlpha`、`SLSSetWindowResolution`、`SLSSetWindowLevel`、`SLSSetWindowSubLevel`、`SLSOrderWindow`、`SLWindowContextCreate`、`CGRegionCreateEmptyRegion`、`CGSNewRegionWithRect`、`SLSWindowSetShadowProperties` | 创建/绘制/排序 yabai 自己的 feedback/proxy 窗口 | [`src/view.c:12`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/view.c#L12)、[`src/window_manager.c:463`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L463) | 这些调用针对 yabai 新建的窗口，不能据此证明能改第三方窗口；大多返回 CGError/指针，代码多处不检查 | 否 |
| `SLSDisableUpdate`、`SLSReenableUpdate`、`SLSTransactionCreate`、`SLSTransactionCommit`、`SLSTransactionSetWindowTransform`、`SLSTransactionSetWindowAlpha`、`SLSTransactionOrderWindowGroup`、`SLSTransactionSetWindowSystemAlpha` | 自有 proxy 的批量动画 | [`src/window_manager.c:556`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L556)、[`src/window_manager.c:698`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L698) | transaction 提交返回 CGError；动画仍需 SA 接管原窗口的 proxy/alpha 交换 | 部分需要 |
| `SLSHWCaptureWindowList` | 从 WindowServer 捕获窗口图像 | [`src/window_manager.c:521`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L521) | 返回 retained CFArray 图像；README 和 man page 要求动画开启时授予 Screen Recording | 功能还依赖 SA |
| `CoreDockSendNotification` | 触发 Mission Control / Show Desktop | [`src/space_manager.c:247`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/space_manager.c#L247)、[`src/window_manager.c:2403`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L2403) | 返回 CGError；先做 Space focus，再发通知；源码未把它列为 SA gate | 否 / 需实测 |

### 3.3 SA payload 的 opcode 与私有原语

`src/sa.h` 定义了 19 个 socket opcode；`payload.m` 在 Dock 中执行对应函数。client 的 `bool` 返回值来自 [`src/sa.m:422`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/sa.m#L422)：只要 socket 连上、`send` 成功并收到一个字节就返回 `true`；**它不表示 payload 的动作成功**。

| opcode | 能力 | payload 中的一个或多个符号/私有 ABI | 证据与限制 |
| --- | --- | --- | --- |
| `SPACE_FOCUS` | 聚焦指定 Space | `SLSCopyManagedDisplayForSpace`、`SLSManagedDisplayGetCurrentSpace`、`SLSShowSpaces`、`SLSHideSpaces`、`SLSManagedDisplaySetCurrentSpace`、`dock.spaces` 的 `currentSpaceForDisplayUUID:` / `currentSpaceforDisplayUUID:` | [`payload.m:560`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L560)；需要 `dock.spaces`；Space 创建/切换的 Dock 私有模型会随版本变 |
| `SPACE_CREATE` | 创建 Space | 版本化 pattern 扫出的 `add_space_fp`；`Dock.ManagedSpace` / `ManagedSpace` | [`payload.m:542`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L542)、[`payload.m:267`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L267)；OS offset/pattern 决定能否工作 |
| `SPACE_DESTROY` | 删除 Space | `remove_space_fp`、`SLSCopyManagedDisplayForSpace`、`SLSManagedDisplayGetCurrentSpace` | [`payload.m:515`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L515)；需先通过 SA handshake |
| `SPACE_MOVE` | 重排/跨显示移动 Space | `move_space_fp`、`SLSShowSpaces`、`SLSHideSpaces`、`SLSManagedDisplaySetCurrentSpace`、`DPDesktopPictureManager` 的 `moveSpace:toDisplay:displayUUID:` | [`payload.m:460`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L460)；需要 Dock 私有 `dock.spaces`、`DPDesktopPictureManager` 和 pattern 命中 |
| `WINDOW_MOVE` | 用 WindowServer 移动窗口组并重新关联 Space | `SLSMoveWindowWithGroup`、`SLSReassociateWindowsSpacesByGeometry` | [`payload.m:632`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L632)；主要用于拖动；不负责改变应用内容尺寸 |
| `WINDOW_OPACITY` / `WINDOW_OPACITY_FADE` | 改真实窗口 alpha，可做 fade | `SLSGetWindowAlpha`、`SLSSetWindowAlpha` | [`payload.m:650`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L650)、[`payload.m:714`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L714)；文档明确要求部分关闭 SIP |
| `WINDOW_LAYER` | 改第三方窗口 sub-level/层级 | `SLSSetWindowSubLevel` + `CGWindowLevelForKey` | [`payload.m:749`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L749)；这是“置顶/置底”能力，不是普通 AX raise |
| `WINDOW_STICKY` | 让窗口跨 Space sticky | `SLSSetWindowTags`、`SLSClearWindowTags`，tag `1 << 11` | [`payload.m:761`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L761)；文档明确 SIP-off |
| `WINDOW_SHADOW` | 开关窗口阴影 | `SLSSetWindowTags`、`SLSClearWindowTags`，tag `1 << 3` | [`payload.m:795`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L795)；文档明确 SIP-off |
| `WINDOW_FOCUS` | Dock 内部 `setFrontWindow` | pattern 扫出的 `set_front_window_fp`，以及 `SLSGetWindowOwner` / `SLSGetConnectionPSN` | [`payload.m:778`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L778)；**当前 active daemon 路径把该调用放在 `#if 1` 的 `#else` 分支，默认不用 SA 焦点**，见 [`window_manager.c:1324`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L1324) |
| `WINDOW_SCALE` | PiP/视觉缩放 | `SLSGetWindowBounds`、`SLSGetWindowTransform`、`SLSSetWindowTransform` | [`payload.m:595`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L595)；只是 WindowServer transform，不是应用内容重排 |
| `WINDOW_SWAP_PROXY_IN` / `WINDOW_SWAP_PROXY_OUT` | 切换 proxy 与原窗口的 alpha/order | `SLSTransactionCreate`、`SLSTransactionOrderWindowGroup`、`SLSTransactionSetWindowSystemAlpha`、`SLSTransactionCommit` | [`payload.m:812`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L812)、[`payload.m:834`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L834)；window animation 需要此路径 |
| `WINDOW_ORDER` / `WINDOW_ORDER_IN` | 第三方窗口相对排序/整组置前 | `SLSOrderWindow`、`SLSTransactionCreate`、`SLSTransactionOrderWindowGroup`、`SLSTransactionCommit` | [`payload.m:856`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L856)、[`payload.m:871`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L871)；用于 raise/lower/stack/scratchpad |
| `WINDOW_LIST_TO_SPACE` / `WINDOW_TO_SPACE` | SA 版 window-to-Space 移动 | `SLSMoveWindowsToManagedSpace` | [`payload.m:906`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L906)、[`payload.m:919`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L919)；现代路径优先 bridged operation，SA 是 fallback |
| `ANIM_TIME`（不是独立 opcode） | 关闭 Dock Space 切换动画 | 在 Dock 镜像内扫描 `animation_time_addr`，`vm_protect` 后覆盖指令 | [`payload.m:378`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m#L378)；完全依赖版本 pattern，不能移植为普通进程权限 |

SA handshake 会检查 `OSAX_ATTRIB_ALL`，payload 只有在 Dock Spaces、DPPM、add/remove/move space、set front window、animation patch 等探测都成功时才报告完整能力：[`src/sa.m:270`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/sa.m#L270)、[`src/osax/common.h:7`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/common.h#L7)。

### 3.4 公开 AX、未文档化 AX 与私有 AX ABI

| 分类 | 符号/属性 | 调用位置 | 说明 |
| --- | --- | --- | --- |
| 公开 AX 函数 | `AXIsProcessTrustedWithOptions`、`AXUIElementCreateApplication`、`AXUIElementCreateSystemWide`、`AXUIElementCopyAttributeValue`、`AXUIElementSetAttributeValue`、`AXUIElementIsAttributeSettable`、`AXUIElementPerformAction`、`AXUIElementSetMessagingTimeout`、`AXUIElementCopyElementAtPosition`、`AXValueCreate`、`AXValueGetValue`、`AXObserverCreate`、`AXObserverAddNotification`、`AXObserverRemoveNotification`、`AXObserverGetRunLoopSource` | [`src/misc/helpers.h:489`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/misc/helpers.h#L489)、[`src/window.c:7`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L7)、[`src/application.c:45`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/application.c#L45) | 这些是 `window_manager_move_window`、`resize`、`focus_with_raise`、fullscreen/minimize 的主路径 |
| 公开 AX 常量 | `kAXPositionAttribute`、`kAXSizeAttribute`、`kAXMinimizedAttribute`、`kAXFullscreenAttribute` 以外的 role/subrole/title/focused/windows 常量 | 同上 | 当前 yabai 还自定义了 `kAXFullscreenAttribute`，见下一行；属性是否 settable 仍需运行时探测 |
| 未文档化 AX 属性 | `AXEnhancedUserInterface` | 读取/写回：[`src/misc/helpers.h:511`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/misc/helpers.h#L511)、宏：[`src/misc/helpers.h:524`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/misc/helpers.h#L524) | 用于无动画 move/resize；不是 SA-only，但仍需 AX |
| 未文档化 AX 属性 | `AXFullScreen` | 定义于 [`src/window.h:4`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.h#L4)，读取/写入：[`src/window.c:830`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L830)、[`src/window_manager.c:2313`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L2313) | `AXFullScreen` 与 SDK 中的 `kAXFullScreenButtonAttribute` 不是同一属性 |
| 未文档化 AX 通知 | `AXExposeShowAllWindows`、`AXExposeShowFrontWindows`、`AXExposeShowDesktop`、`AXExposeExit` | [`src/mission_control.c:46`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/mission_control.c#L46)、[`src/mission_control.c:73`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/mission_control.c#L73) | 对 Dock 建 AXObserver；只用于检测 Mission Control 状态 |
| 未文档化 AX 属性 | `__fence` | [`src/event_loop.c:359`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/event_loop.c#L359) | `skip_window_focus_animation` 的 SIP-on 路径用它触发应用同步/栅栏；用途和版本兼容性不确定 |
| 未文档化 AX 函数 | `_AXUIElementGetWindow`、`_AXUIElementCreateWithRemoteToken` | 见 3.2 表 | 私有入口；后者用于 inactive Space 的 AX 元素重建 |
| 未文档化 AX 对象布局 | 直接从 `AXUIElementRef` 的 `+0x10` 读取 pid | [`src/misc/helpers.h:506`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/misc/helpers.h#L506) | 不是 API；ABI 变动会破坏兼容性，不能当跨版本保证 |

### 3.5 明确的四类结论

- **(a) 普通 daemon：可直接尝试的公开 AX / 私有 API**：窗口枚举与 ID 映射、几何/alpha/level 读取、display/Space 查询、自有 proxy/feedback 窗口、AX frame 写、AX focus/raise、`SLSSetMenuBarInsetAndAlpha`、`SLSProcessAssignToSpace` 以及 modern bridged window-to-Space。
- **(b) SA payload 才调用的私有 API**：`SLSMoveWindowWithGroup`、`SLSReassociateWindowsSpacesByGeometry`、第三方窗口的 `SLSSetWindowAlpha`、`SLSSetWindowSubLevel`、`SLSSetWindowTags` / `SLSClearWindowTags`、`SLSSetWindowTransform`、`SLSShowSpaces` / `SLSHideSpaces`、`SLSManagedDisplaySetCurrentSpace`、Dock 内部 `add_space_fp` / `remove_space_fp` / `move_space_fp` / `set_front_window_fp` 和 animation-time patch。
- **(c) README/Wiki 明确要求部分关闭 SIP 的功能**：Space 创建/销毁/重排、窗口阴影、透明度、动画、scratchpad、跨应用层级、sticky、PiP；当前源码还说明 move window between Spaces 已有 SA-free 的例外路径。
- **(d) 仅关闭 SIP 仍需要的附加条件**：SA 安装并 loaded、root 注入、Apple Silicon `-arm64e_preview_abi`、OS 版本 pattern、动画所需的 Screen Recording、源码构建的 codesign。

### 3.6 声明但未使用的 extern

当前 HEAD 的 `src/misc/extern.h` 还声明了以下四个符号，但没有任何业务调用：`SLSNewWindow`、`SLSSetWindowBackgroundBlurRadiusStyle`、`SLSMoveWindow`、`SLSTransactionOrderWindow`。它们不应计入当前 yabai 的实际能力清单；完整声明表见 [`src/misc/extern.h:1`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/misc/extern.h#L1)。

## 4. 按能力分类的跨项目对比

本表的逐项源码链接在前两节的符号表中；这里只做能力归纳，不把“代码路径不经过 SA”写成“所有 macOS 版本都保证成功”。

| 能力 | 公开 AX 方案 | 普通私有 API 方案 | 是否需要 SA / 关闭 SIP | Paneru 用法 | yabai 用法 | 限制 / 证据 |
| --- | --- | --- | --- | --- | --- | --- |
| 窗口枚举 / AX ↔ WindowID 映射 | `AXWindows`、`AXFocusedWindow`；WindowID 没有公开纯 AX 映射 | `_AXUIElementGetWindow`；`SLSCopyWindowsWithOptionsAndTags` + query iterator | 不需要 SA | `_AXUIElementGetWindow` + SkyLight query，inactive Space 用 remote token 扫描 | 同样的 AX 映射；daemon 侧 query/iterator | 私有 iterator 的 tag/attribute 是位图；remote-token 扫描代价高，需限流 |
| 窗口几何读 | `AXPosition`、`AXSize` | `SLSGetWindowBounds`（yabai 实际使用；Paneru 仅声明未调用）及 iterator 的几何读取思路 | 不需要 SA | 主要读 AX；`SLSGetWindowBounds` 仅声明未调用 | `SLSGetWindowBounds` 读取第三方窗口；AX frame 用于 settable/实际写入 | 私有读可绕过目标应用，但不能证明写权限；坐标/尺寸单位是 point |
| 窗口移动 | `AXUIElementSetAttributeValue(AXPosition)` | yabai SA 使用 `SLSMoveWindowWithGroup`；`SLSMoveWindow` 在两者中都仅声明/注释，未作为当前路径 | 普通移动不需要；第三方 WindowServer 移动的 SA 路径需要 | 只用 AX position；不是 SLS move | 普通 `window_manager_move_window` 用 AX；鼠标拖动先尝试 SA `SLSMoveWindowWithGroup`，失败回退 AX | SA opcode 的 `true` 只是 socket 层；移动后需重新查真实 frame |
| 窗口真实缩放 | `AXSize`、`AXUIElementIsAttributeSettable` | 没有已证实的通用第三方私有替代 | 不需要 SA | AX size；`AXEnhancedUserInterface` 抑制动画，分阶段重试受约束 resize | AX size；`window_manager_set_window_frame` 按 size → position → size 写，并用 EUI macro | 应用 min/max、可见屏幕约束和异步事件会让一次写入不等效 |
| 无动画移动/缩放 | 纯公开 AX 没有 `no-animation` 参数；源码用 `AXEnhancedUserInterface` | 无额外 SA；需要未文档化 AX 属性 | 不需要 SA；但属未文档化 AX | `disable_enhanced_ui` 后 `AXPosition`/`AXSize`，最后恢复；macOS 14 跳过 raw key event | 主要布局 frame/resize 路径的 `AX_ENHANCED_UI_WORKAROUND` 包住 AX setters；拖动 fallback 直调 `window_manager_move_window` 时没有该 macro；raw key event 走 `_SLPSSetFrontProcessWithOptions`/`SLPSPostEventRecordTo` | “抑制动画”不是 API 契约；属性可能 unsupported，必须在目标应用/OS 上实测 |
| 焦点 / 应用激活 | `AXRaiseAction`、focused/main 属性；AppKit `NSRunningApplication.activate` | `_SLPSSetFrontProcessWithOptions`、`SLPSPostEventRecordTo`；SA 的 `setFrontWindow` | 普通 AX/PSN 路径不需要 SA；SA 焦点当前实际调用被编译掉 | AX raise + private PSN event + raw key event；Sonoma 有崩溃 workaround | AX raise + private PSN event；SA payload 另有 Dock `setFrontWindow` 但默认不走 | 焦点成功与窗口真正成为 key window 是两件事；raw 0xf8 event 无稳定 ABI |
| 层级 / 置顶 / 置底 | `AXRaiseAction` 只能相对 raise，不能保证跨应用长期 sub-level | `SLSOrderWindow`、`SLSSetWindowLevel`、`SLSSetWindowSubLevel` | 对第三方窗口的层级控制需要 SA + SIP-off；自有 overlay/proxy 不需要 | 只有自有 `NSWindow` overlay；没有第三方 sub-level 命令 | SA 的 `WINDOW_LAYER` 和 `WINDOW_ORDER`；普通 daemon 用 SLS 操作自己的 feedback/proxy | yabai 文档明确 `sub-layer` 需 SIP-off；Paneru 配置也承认无 SIP 时层级控制有限 |
| 窗口透明度 / 阴影 / sticky | 公开 AX 没有统一且可靠的 alpha/shadow/sticky setter | `SLSSetWindowAlpha`、`SLSWindowSetShadowProperties`、`SLSSetWindowTags`、`SLSClearWindowTags`；`SLSCopySpacesForWindows` 可读 sticky | 第三方窗口的写需要 SA + SIP-off；读 sticky 不需要 | `SLSSetWindowListBrightness` 做 dim；无 alpha/shadow/sticky 写 | SA 改真实 alpha/shadow/sticky；daemon 读 alpha、shadow tags、Space membership | 同一个 `SLSSetWindowAlpha` 在自有 proxy 上无需 SA、在第三方窗口上由 SA 使用；所有权/调用 connection 决定权限 |
| 窗口 tag / 私有属性 | `AXTitle`、`AXRole`、`AXSubrole`、`AXIdentifier` 等 | `SLSCopyWindowProperty(kCGSWindowTitle)`；iterator 的 tags/attributes/level | 读不需要 SA；tag 写若用于第三方窗口需 SA | AX role/subrole/title/identifier；SkyLight tags 只读辅助 | 私有 title、tags/attributes/level；`sls_window_disable_shadow` 仅用于自身 proxy | `kCGSWindowTitle` 和 tag 位图不是公开契约；不要用它们替代稳定业务身份 |
| Space 查询 | AX 没有完整 Space 拓扑 API | `SLSCopyManagedDisplaySpaces`、`SLSManagedDisplayGetCurrentSpace`、`SLSCopySpacesForWindows`、`SLSCopyManagedDisplayForSpace` | 不需要 SA | 用 SLS 查 display/Space/current Space；只在活动 Space 内管理 | 广泛用 SLS 查询 display/Space membership | 字典键存在 `id64`/display identifier 等版本差异；查询成功不等于写入权限 |
| Space 聚焦 / 切换 | 不适用 | `SLSSpaceSetFrontPSN` + 高速度 `CGEvent` swipe 字段；SA 用 `SLSShowSpaces`/`SLSHideSpaces`/`SLSManagedDisplaySetCurrentSpace` | `space --focus` 可在 SIP-on 用合成手势；`display --space` 仍走 SA；SA 版本另有 Dock payload | Paneru 无 native Space 切换；issue #326 仍 open | `space_manager_focus_space` 先 SA，失败回退 `space_manager_focus_space_using_gesture`；`display --space` 和 `space --switch` 仍直接要求 SA | 手势路径含未文档化 `CGEvent` 字段，可能抢占 key focus/误切换；issue #2825 记录 sticky/PiP 冲突 |
| Space 创建 / 销毁 / 重排 | 不适用 | 普通 SLS 没有可靠通用写入；SA 用 Dock pattern 和私有 ObjC | 需要 SA + SIP-off | 未实现 | `add_space_fp`、`remove_space_fp`、`move_space_fp`、`dock.spaces`、`DPDesktopPictureManager` | OS 版本 pattern/offset 极不稳定；macOS 27 当前上游 SA gate 直接拒绝 |
| 窗口移动到其他 Space | 不适用 | 旧 `SLSMoveWindowsToManagedSpace`；新 `SLSPerformAsynchronousBridgedWindowManagementOperation` + `SLSBridgedMoveWindowsToManagedSpaceOperation` | 旧路径视版本；bridged 路径 7.1.25+ 在 macOS 26.4 记录为 SIP-on 可用；SA 是 fallback | 未实现 | `space_manager_move_window_to_space` 先 bridged，再 SLS，再 SA/compat fallback | 异步操作没有完成回调；窗口到空 Space、全屏 Space、版本差异仍需实测 |
| Mission Control / Show Desktop | AX observer; Dock 通知是未文档化 | `CoreDockSendNotification`；`AXExpose*` observer | 观测不需要 SA；触发路径源码未标 SA，但受 Space focus 前置影响 | 只观测 Dock AX 通知，不主动触发 | Mission Control observer + `CoreDockSendNotification` | Show desktop/Mission Control 的 Dock 字符串是 SPI；开启 Space 动画可能与同步状态冲突 |
| 显示器 / 菜单栏 / Dock | `NSScreen`、公开 CG 显示 API | `SLSCopyManagedDisplays`、`SLSGetDisplayMenubarHeight`、`SLSGetDockRectWithReason`、`SLSSetMenuBarInsetAndAlpha`、CoreDock 查询 | 基本读写不需要 SA；具体符号的跨版本可用性未全测 | 查 active menubar display、menu height、Space list；有自有 overlay | 查/设 active menubar、menu alpha、dock rect、animating 状态 | `SLSGetRevealedMenuBarBounds` 在 arm64 被源码标记 broken；私有 display 字典随 OS 变化 |
| 屏幕捕获 / 窗口动画 | ScreenCaptureKit / CG capture 公开替代；AX 不提供 | `SLSHWCaptureWindowList` + proxy window + transactions | 需要 Screen Recording；yabai 的动画功能还需要 SA/SIP-off | 无 | 捕获窗口图像、创建 proxy、SA 交换原始窗口/proxy、patch Dock animation-time | 动画是“截图事务”不是真实 resize；多显示/空格/窗口遮挡会有 glitch |
| Picture-in-Picture / scratchpad | 不适用 | SA `SLSSetWindowTransform`、`SLSSetWindowTags`、`SLSOrderWindow` | 需要 SA + SIP-off | 未实现 | `window_manager_toggle_window_pip` 用 `scripting_addition_scale_window`；scratchpad 用 tags/order | 不是通用窗口缩放；动画/层级副作用和应用限制大 |

## 5. 无需关闭 SIP 能做什么

### 5.1 作为基线仍可用

- **Paneru 的全部已实现窗口管理路径**：ACCESSIBILITY 下的窗口枚举、AX 几何读写、无动画尝试、焦点/raise、Space 读取、Mission Control 侦测、菜单栏/display 查询和自有 overlay。前提是目标应用支持对应 AX 属性；源码没有 SA 或 SIP-off 依赖。
- **yabai daemon 侧的查询与普通 AX 操作**：窗口发现、AX/WindowID 映射、query/iterator、Space membership、display UUID、窗口 title/role/subrole、level/alpha 读、`AXPosition`/`AXSize` 真实几何写入、`AXRaise`、`AXFullScreen`（未文档化属性）和焦点 PSN 路径。
- **yabai 的自有窗口/动画基础**：创建、绘制、排序、alpha/transform 自有 proxy/feedback 窗口的 SkyLight 调用；这些不能直接等同为控制第三方窗口。
- **yabai `space --focus` 的 SIP-on 回退**：`space_manager_focus_space_using_gesture` 用 `CGEvent` 的未文档化 gesture 字段（[`src/space_manager.c:927`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/space_manager.c#L927)）；不需要 SA，但有焦点抢占和 sticky/PiP 误切换风险。
- **yabai `window --space` 的新 bridged 路径**：当前源码先检测 `SLSPerformAsynchronousBridgedWindowManagementOperation` 和 `SLSBridgedMoveWindowsToManagedSpaceOperation`；项目 changelog/issue #2788 记录 macOS 26.4+ SIP-on 可用。它不是公开 API，也没有同步完成语义。
- **无动画的非 SA 方案**：公开 `AXPosition`/`AXSize`，在外层临时写 `AXEnhancedUserInterface=false` 再恢复。结论只到“Paneru/yabai 这样实现”，不到“所有应用都无动画”。

### 5.2 仍需逐版本实测

- `SLSSetWindowListBrightness` 在目标 OS 上是否总是返回成功；Paneru 忽略失败并继续自己的状态。
- `SLSSpaceSetCompatID` / `SLSSetWindowListWorkspace` 是否在特定 macOS 上能完成 window-to-Space 移动；源码把它们作为 fallback 而非保证。
- `SLSProcessAssignToSpace`/`SLSProcessAssignToAllSpaces` 是否对目标应用和 Space 状态稳定生效。
- `space --focus` 手势对多显示器、输入法、Sticky/PiP、全屏 Space 的副作用。
- `AXEnhancedUserInterface` 在 Electron、原生 AppKit、LSUIElement、跨 Space 窗口上的支持率。

## 6. 关闭 SIP / SA 后才能做什么

### 6.1 需要 SA 的第三方窗口能力

- **Space 拓扑写**：创建、销毁、交换和重排 Space；操作 `Dock.app` 的私有 Space 数据结构。
- **跨应用层级**：置顶/置底、指定 sub-level、raise/lower 到指定窗口前后。
- **跨应用视觉属性**：透明度、fade、阴影、sticky、tag bit 操作。
- **PiP 视觉缩放**：`SLSSetWindowTransform` 对第三方窗口做显示层缩放，而不是让应用重新布局。
- **窗口动画**：截图、proxy window、WindowServer transaction、Dock 内动画时间 patch；同时需要 Screen Recording。
- **scratchpad**：依赖 sticky/tag/order/移动组合，文档明确要求 SIP-off。
- **部分 Space 聚焦路径**：`display --space` 和 `space --switch` 仍直接调用 SA（[`src/display_manager.c:483`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/display_manager.c#L483)、[`src/space_manager.c:1011`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/space_manager.c#L1011)）；`space --focus` 已有 SIP-on 手势回退，不等于所有聚焦命令都无需 SA（issue [#2795](https://github.com/asmvik/yabai/issues/2795)）。

### 6.2 仅关闭 SIP 仍不够

1. **安装 SA**：`make` 生成 loader/payload，安装到 `/Library/ScriptingAdditions/yabai.osax`；`yabai --load-sa` 必须以 root 执行（[`src/sa.m:202`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/sa.m#L202)、[`src/sa.m:369`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/sa.m#L369)）。
2. **SIP 放宽类型**：源码检查 `CSR_ALLOW_UNRESTRICTED_FS` 与 `CSR_ALLOW_TASK_FOR_PID`；Wiki 还要求 Apple Silicon macOS 13+ 关闭 NVRAM protection。Intel 和 Apple Silicon 的命令不同。
3. **Apple Silicon arm64e**：payload/loader 编成 `arm64e`；load 前检查 `-arm64e_preview_abi`，缺失直接失败。仅 `csrutil` 放宽不够。
4. **注入成功**：loader 必须取得 Dock task port，写入/保护远程内存并远程执行 `dlopen`。Dock 更新或重启后需要重新 `--load-sa`。
5. **签名/权限稳定性**：yabai README 要求从源码构建的二进制 codesign，否则 Accessibility/Automation 授权可能在重建后失效；installer 用二进制 SHA-256 给 sudoers 规则绑定（[`README.md:61`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/README.md#L61)、[`scripts/install.sh:85`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/scripts/install.sh#L85)）。源码没有发现对 SA payload 额外签名的显式校验，**SA payload 是否必须单独签名：不确定/需实测**。
6. **macOS 版本 pattern**：SA 通过硬编码 offset/pattern 定位 Dock 私有函数和数据；当前 HEAD 的 `verify_os_version()` 接受 12–26（Intel 还接受 11），不接受 27。macOS 27 的 SA offset 仍是 open issue，不能把“SIP 已关闭”当成可用。

## 7. 版本差异与不确定性

### 7.1 已发现的版本差异

1. **旧 Wiki vs 当前 yabai 源码/changelog**：Wiki 的 [Disabling System Integrity Protection](https://github.com/asmvik/yabai/wiki/Disabling-System-Integrity-Protection) 把 “move/swap/create/destroy space” 一起列为 SIP-off 功能。当前 [`CHANGELOG.md:12`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/CHANGELOG.md#L12) 的 `7.1.25` 明确说 window-to-Space move 在 SIP enabled 下恢复，源码新增 bridged operation 路径；这不改变 create/destroy/reorder 仍依赖 SA 的结论。
2. **Space focus**：旧文档只描述 SA；当前源码在 `space_manager_focus_space` 中先 SA、失败时合成 gesture（[`src/space_manager.c:985`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/space_manager.c#L985)），[`CHANGELOG.md:41`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/CHANGELOG.md#L41) 的 `7.1.19` 及 issue [#2780](https://github.com/asmvik/yabai/issues/2780) 记录 SIP-on 可用。但 `display --space` 和 `space --switch` 没有同一 fallback。
3. **macOS 27 的 yabai SA**：daemon 的 `workspace.h` 认识 `goldengate=27`，但 payload 的 `verify_os_version()` 只接受 11–26，且 open issue #2802 说明上游尚未合入 27 offsets。不要把 daemon 支持 macOS 27 误读为 SA 支持 macOS 27。
4. **Paneru 的 raw event**：当前源码在 macOS 14 上跳过 `SLPSPostEventRecordTo` 的 `make_key_window`，这是 [issue #123](https://github.com/karinushka/paneru/issues/123) 的直接修复；yabai 也有同类 raw event 代码，但当前源码没有相同的版本 guard，不能据此推断 yabai 在 Sonoma 安全。
5. **历史 Spool 研究文件**：`archive/docs/research/sip-on-private-api-2026-09-17.md`、`macos-window-capability-matrix.md`、`macos-window-control-backends.md`、`macos-window-properties.md`、`MACOS_PRIVATE_SPACES_API_PROJECTS.md` 只用作查找线索。它们所测的 yabai 快照和本 HEAD 不同；本文以本文件顶部的两个 commit 为准。

### 7.2 必须标成“不确定/需实测”的项

- **每个 SLS/CGS 符号的逐版本权限矩阵**：源码只给出调用点和项目文档，不是每个符号都做了运行时测试。尤其 `SLSSetWindowListBrightness`、`SLSProcessAssignToSpace`、`SLSSpaceSetCompatID`、`SLSSetWindowListWorkspace`。
- **未文档化 AX 属性在第三方应用上的行为**：`AXEnhancedUserInterface`、`AXFullScreen`、`AXExpose*`、`__fence` 都可能出现 unsupported、no value、延迟或应用特定语义。
- **SA payload 的签名要求**：README 要求主 yabai 二进制 codesign；源码没有看到 SA payload 的签名校验。单独签名的必要性、notarization/ hardened runtime 的影响尚未验证。
- **bridged window-to-Space 操作在 macOS 12–25 的可用性**：当前仓库只有 26.4 的 issue/changelog 断言；不能外推到所有版本。
- **Space focus 手势的完整副作用**：源码注释和 issue #2825 表明它会和 Sticky/PiP、key focus、Mission Control 交互；本文没有做运行复现。
- **Paneru 在 macOS 27 的具体 private API 行为**：源码有 macOS 27 的权限文案，但没有逐符号运行矩阵。

## 8. 源码索引

### 8.1 Paneru（`ad97c84aa20bf99cfc6db72da9afd1dc36c27874`）

- [`src/manager/skylight.rs`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/skylight.rs)：私有 SkyLight 声明、公共 AX 声明、`dlsym` 可选 corner-radius。
- [`src/manager/windows.rs`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager/windows.rs)：`AXEnhancedUserInterface`、remote token、focus、AX frame、corner radii。
- [`src/manager.rs`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/manager.rs)：窗口/display/Space 枚举、brute force、权限检查、brightness。
- [`src/platform/notify.rs`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/platform/notify.rs)：SkyLight connection notifications。
- [`src/platform/mission_control.rs`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/src/platform/mission_control.rs)：Dock AX expose notifications。
- [`build.rs`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/build.rs)：PrivateFrameworks 搜索路径与 `dynamic_lookup`。
- [`README.md`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/README.md)、[`CONFIGURATION.md`](https://github.com/karinushka/paneru/blob/ad97c84aa20bf99cfc6db72da9afd1dc36c27874/CONFIGURATION.md)：Accessibility 与 SIP 边界。
- 一手 issue：[#123](https://github.com/karinushka/paneru/issues/123)、[#326](https://github.com/karinushka/paneru/issues/326)、[#88](https://github.com/karinushka/paneru/issues/88)。

### 8.2 yabai 源码（`b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1`）

- [`src/misc/extern.h`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/misc/extern.h)：daemon/SA 共享的私有 C 声明。
- [`src/window_manager.c`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c)：AX frame、focus、SA 调用、proxy animation。
- [`src/window.c`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c)：窗口枚举、私有属性、Space membership、level/alpha/sub-level。
- [`src/space_manager.c`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/space_manager.c)：bridged move、SA fallback、Space focus/create/destroy/move。
- [`src/display_manager.c`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/display_manager.c)：display/menu bar/dock/active display。
- [`src/sa.m`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/sa.m)、[`src/sa.h`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/sa.h)：SA 根权限、CSR 检查、socket client。
- [`src/osax/payload.m`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/payload.m)、[`src/osax/common.h`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/common.h)：Dock payload、opcode、私有 pattern、Space/tag/animation。
- [`src/osax/loader.m`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/osax/loader.m)：`task_for_pid` 和 Mach 注入。
- [`src/misc/macho_dlsym.h`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/misc/macho_dlsym.h)：运行时解析 SkyLight 非导出符号。
- [`src/misc/helpers.h`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/misc/helpers.h)：AX 权限、`AXEnhancedUserInterface`、pid 偏移、shadow helper。
- [`src/mission_control.c`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/mission_control.c)：未文档化 AX expose 通知。
- [`makefile`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/makefile)、[`doc/yabai.asciidoc`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/doc/yabai.asciidoc)、[`CHANGELOG.md`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/CHANGELOG.md)：编译架构、SIP/Screen Recording 文档、版本历史。
- 一手 issue：[#1863](https://github.com/asmvik/yabai/issues/1863)、[#2788](https://github.com/asmvik/yabai/issues/2788)、[#2780](https://github.com/asmvik/yabai/issues/2780)、[#2781](https://github.com/asmvik/yabai/issues/2781)、[#2795](https://github.com/asmvik/yabai/issues/2795)、[#2802](https://github.com/asmvik/yabai/issues/2802)、[#2825](https://github.com/asmvik/yabai/issues/2825)。

### 8.3 Apple 公共契约

- [`AXUIElement.h`](https://developer.apple.com/documentation/applicationservices/axuielement)：`AXUIElementCopyAttributeValue`、`AXUIElementSetAttributeValue`、`AXUIElementIsAttributeSettable`、`AXUIElementPerformAction`、AXObserver API。
- [`AXAttributeConstants.h`](https://developer.apple.com/documentation/applicationservices/carbon_accessibility/attributes)：公开 AX 属性常量（当前 SDK 中可找到 `kAXIdentifierAttribute`，但没有 `AXEnhancedUserInterface`、`AXFullScreen`、`AXExpose*`）。
- [`AXIsProcessTrustedWithOptions`](https://developer.apple.com/documentation/applicationservices/1459186-axisprocesstrustedwithoptions)：Accessibility TCC 入口。
- macOS SDK 的 `ColorSync.tbd` 导出 `CGDisplayCreateUUIDFromDisplayID` / `CGDisplayGetDisplayIDFromUUID`，但未在公开头文件给出声明；本文按未文档化辅助 API 处理。
