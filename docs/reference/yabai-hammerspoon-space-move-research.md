# macOS 27 第三方窗口跨 managed Space 移动调研

## 元数据

- **调研日期：** 2026-11-18
- **目标环境：** macOS 27.0.1，build `26A434`，Apple Silicon (`arm64`)，SIP enabled
- **工具链：** Xcode 27.1 (`27A9275`)，Rust 1.95.0，Swift 6.4
- **调研范围：** yabai、Hammerspoon、WindowKit、DockDoor、spacekit 的官方源码、release、commit 与 issue；另包括本机只读运行时探测
- **证据标记：**
  - **[源码事实]** 可直接从项目源码或 commit 验证
  - **[本机实测]** 在本次调研环境执行只读命令或运行时探测
  - **[issue 报告]** 项目 issue/PR 中的用户或维护者报告，未经本机复现
  - **[推测]** 尚未由 primary source 或本机实验证明

> 本文没有执行真实窗口移动来“证明”某条路径成功。任务中已有的 `bridge_noop` 与 archived Rust 的 `EXC_BREAKPOINT/SIGTRAP` 在本文中作为已有实测输入引用，不冒充本轮新增实机结果。

## 结论摘要

1. **macOS 27.0.1 上 bridged move 的类、initializer、perform selector 和底层 C++ dispatcher 都仍然存在。** 本机只读探测找到 `SLSBridgedMoveWindowsToManagedSpaceOperation`，确认它响应 `initWithWindows:spaceID:` 与 `performWithWMBridgeDelegate`；同时从已加载的 SkyLight Mach-O symtab 中找到 yabai 使用的 mangled `SLSPerformAsynchronousBridgedWindowManagementOperation` 地址。[本机实测]
2. **当前 Spool 通过 `dlsym` 查找该 C++ dispatcher 的方法是错误的失败点。** 本机 `dlsym` 对 mangled 符号返回 `NULL`，但 Mach-O symtab 中的条目类型为 `n_type=0xe`（`N_SECT`，非外部导出符号），地址真实存在。因此 yabai 使用 Mach-O symtab 扫描、而不是 `dlsym`。[本机实测 + yabai 源码事实]
3. **最可信的 macOS 27.0.1 下一步是：从已加载 SkyLight image 的 symtab 解析 C++ dispatcher，创建 `SLSBridgedMoveWindowsToManagedSpaceOperation`，调用 dispatcher，然后只以 `SLSCopySpacesForWindows` membership 读回判定成功。** yabai 7.1.25 和 Hammerspoon 尚未合并的 PR #3889 都用这条调用形态；后者在 issue 回复中被报告可在精确的 27.0.1 `26A434` 上移动窗口。[源码事实 + issue 报告]
4. **`performWithWMBridgeDelegate` 不能被当作 macOS 27 的已证实首选路径。** 本机确认 selector 存在，WindowKit/DockDoor 当前源码也直接调用它；但 archived Spool 正是在 `alloc/init` 阶段 trap，而目前有 27.0.1 成功报告的 Hammerspoon PR 路线调用的是 C++ dispatcher，不是该 selector。应把 selector 路线降级为隔离子进程中的诊断实验，不能直接放回 daemon。[本机实测 + 源码事实 + 任务已有实测]
5. **Hammerspoon 官方 1.1.1 仍没有 macOS 27 bridged move 修复。** 其当前 `hs.spaces.moveWindowToSpace` 对 14.5+ 仍走 `SLSSpaceSetCompatID` + `SLSSetWindowListWorkspace`；open issue #3903 在 `27.0.1 (26A434)` 上报告返回 `true` 但窗口不动。PR #3889 已实现 Mach-O 符号查找与 bridged operation，但截至调研日仍未合并。[源码事实 + issue 报告]
6. **yabai 在 7.1.25 后没有发布新的 bridged move 适配。** 最新 master 只增加了 Golden Gate/macOS 27 的版本与事件处理；window move 核心分支仍是 7.1.25 的 bridged → 旧 SLS → SA/compat-ID 顺序。另有一个 27.3 beta 2 的 open issue 报告 WindowManager 明确拒绝 bridged operation，说明后续 27.x 仍需运行时可降级，但不能据此判定 27.0.1 已不可用。[源码事实 + issue 报告]
7. **旧 `SLSMoveWindowsToManagedSpace` 与 compat-ID 在 macOS 27/SIP-on 下都不是可靠主路径。** 本机旧 SLS 符号可解析，但现有 Spool probe 的 membership 读回仍然是 `bridge_noop`；Hammerspoon 的 compat-ID 路径也有精确 27.0.1 失效报告。保留它们只适合作为历史版本 fallback/诊断，不能把 dispatch 返回当成成功。[本机实测 + issue 报告]

## 逐项目证据

### yabai

| 结论 | 证据 | 日期/版本 | 类型 |
|---|---|---|---|
| window-to-Space 的顺序是：bridged C++ dispatcher → 旧 `SLSMoveWindowsToManagedSpace` → scripting addition → compat-ID。 | [`src/space_manager.c` L665-L704](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/space_manager.c#L665-L704) | HEAD `b2dc8b4`，2026-11-11 | [源码事实] |
| bridged 分支只检查 C++ dispatcher 指针是否存在；随后 `objc_getClass` 和 `sel_registerName` 没有显式判空，也没有 `instancesRespondToSelector:` 检查。 | 同上；[`src/yabai.c` L148-L149](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/yabai.c#L148-L149) | HEAD `b2dc8b4` | [源码事实] |
| dispatcher 通过扫描已加载 SkyLight Mach-O 的 `LC_SYMTAB` 查找 mangled 符号，而不是 `dlsym`。 | [`src/misc/macho_dlsym.h` L55-L80](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/misc/macho_dlsym.h#L55-L80) | HEAD `b2dc8b4` | [源码事实] |
| compat-ID 的版本条件是 Monterey 12.7+、Ventura 13.6+、Sonoma 14.5+，以及 `majorVersion >= 15`，所以 macOS 27 会进入 workaround 分支；只有 bridged symbol 缺失时才轮到它。 | [`src/workspace.m` L17-L26](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/workspace.m#L17-L26) | HEAD `b2dc8b4` | [源码事实] |
| 7.1.25 新增 SIP-enabled window-to-Space move；release 日期为 2026-05-08。 | [CHANGELOG 7.1.25](https://github.com/asmvik/yabai/blob/v7.1.25/CHANGELOG.md#7125---2026-05-08)、[v7.1.25 release](https://github.com/asmvik/yabai/releases/tag/v7.1.25) | `v7.1.25`，2026-05-08 | [源码事实] |
| 7.1.25 的改动链使用 Mach-O dispatcher + `SLSBridgedMoveWindowsToManagedSpaceOperation`；原始 issue 明确写的是 Tahoe 26.4 confirmed。 | [#2788](https://github.com/asmvik/yabai/issues/2788)、commit [`ce798b7`](https://github.com/asmvik/yabai/commit/ce798b7aeddac1acbf461c19a5a6af399aa409bc)、[`3002fcf`](https://github.com/asmvik/yabai/commit/3002fcfe9dd50cb050ff50fc09f83edfa1dc0f0ab)、[`07408eb`](https://github.com/asmvik/yabai/commit/07408eb2c51cb2d3899f447949f7b64b4e911b0e) | 2026-05-08 | [源码事实/issue 报告] |
| 7.1.25 后最新 master 增加了 macOS 27/Golden Gate 版本识别与事件分支，但 window move 代码仍是同一套顺序；没有发布新 release。 | commit [`b2dc8b4`](https://github.com/asmvik/yabai/commit/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1) | 2026-11-11 | [源码事实] |
| open issue 报告 macOS 27.3 beta 2 上 `window --space` 退出 0，但 WindowManager 日志写 `Rejecting bridged window management operation SLSBridgedMoveWindowsToManagedSpaceOperation`；同一报告称旧 SLS 返回 error 3。 | [#2853](https://github.com/asmvik/yabai/issues/2853) | 2026-11-17 | [issue 报告] |
| open issue 报告 destination Space 为空时 move 失败；报告环境是 macOS 26.4.1，不是 27.0.1。 | [#2789](https://github.com/asmvik/yabai/issues/2789) | 2026-05-12 创建，2026-10-23 更新 | [issue 报告] |

**解释：** yabai 的“运行时检查”只有 dispatcher 指针和 Objective-C 消息的实际执行；它没有额外的版本 gate、class 判空或 selector 判空。`workspace_use_macos_space_workaround()` 是旧 SLS/SA/compat 分支的 gate，不是 bridged 分支的 gate。[源码事实]

### Hammerspoon

| 结论 | 证据 | 日期/版本 | 类型 |
|---|---|---|---|
| 官方 1.1.1 的 `moveWindowToSpace` 在 Sonoma 14.5+ 使用 compat-ID：`SLSSpaceSetCompatID(..., 0x79616265)` + `SLSSetWindowListWorkspace` + 清回 `0`；更旧系统使用 `SLSMoveWindowsToManagedSpace`。 | [`extensions/spaces/libspaces.m` L142-L202](https://github.com/Hammerspoon/hammerspoon/blob/1469832361b4c3687ec7d589c1b4efe4d3b742ee/extensions/spaces/libspaces.m#L142-L202)、[`private.h` L10-L17](https://github.com/Hammerspoon/hammerspoon/blob/1469832361b4c3687ec7d589c1b4efe4d3b742ee/extensions/spaces/private.h#L10-L17) | 官方 `1.1.1`，2026-02-26 | [源码事实] |
| 该实现会先检查目标/源 Space 类型，再检查窗口当前 Space；目标已经是当前 Space 时直接返回 `true`。它没有运行时 bridged operation 探测，返回前也没有 membership 读回。 | 同上 | `1.1.1` 及当前 master | [源码事实] |
| Sonoma 14.5 compat-ID 修复来自 commit `63c8239`；master 自 2024-08-05 后 `extensions/spaces` 没有新的功能提交。 | [`63c8239`](https://github.com/Hammerspoon/hammerspoon/commit/63c8239c09ca6d32b0582001c9508b49cce859df)、[PR #3638](https://github.com/Hammerspoon/hammerspoon/pull/3638) | 2024-08-05 | [源码事实] |
| 精确 27.0.1 `26A434` + Hammerspoon 1.1.1 的 open issue 报告：`hs.spaces.moveWindowToSpace` 返回 `true`，窗口仍留在原 Space。 | [#3903](https://github.com/Hammerspoon/hammerspoon/issues/3903) | issue 2026-10-07 | [issue 报告] |
| open issue #3698 记录 Sequoia/Tahoe 上相同“返回 true 但不动”问题。 | [#3698](https://github.com/Hammerspoon/hammerspoon/issues/3698) | 2024-10-06 创建，2026-02-24 更新 | [issue 报告] |
| 未合并 PR #3889 新增：扫描已加载 Mach-O 的 symtab、检查 class 和 initializer、`alloc/init` 后调用 `SLSPerformAsynchronousBridgedWindowManagementOperation`；若符号不存在，再保留原有 compat-ID/旧 SLS fallback。 | [PR #3889 head `8cde946`](https://github.com/Hammerspoon/hammerspoon/commit/8cde946e79d7a3e3d9aca366264a09a734b295bb)、[PR diff](https://github.com/Hammerspoon/hammerspoon/pull/3889/files) | 2026-08-16；2026-11-10 更新 | [源码事实] |
| PR 作者报告 bridge 在 Tahoe 26.5/SIP-on 验证；评论者在 26.6.2 验证；#3903 的另一用户称该 patch 在 27.0.1 上可移动 hidden/visible 窗口。 | [PR #3889](https://github.com/Hammerspoon/hammerspoon/pull/3889)、[#3903 comment](https://github.com/Hammerspoon/hammerspoon/issues/3903#issuecomment-6152759021) | 26.5/26.6.2/27.0.1 报告 | [issue 报告，非上游合并验证] |

**判断：** Hammerspoon 的 27.0.1 线索比官方 1.1.1 源码更强，但它仍是未合并 PR + 用户报告，不能写成“Hammerspoon 官方已支持”。

### WindowKit

| 结论 | 证据 | 日期/版本 | 类型 |
|---|---|---|---|
| `ejbills/WindowKit` 当前 `WindowSpaces.move` 查找 `SLSBridgedMoveWindowsToManagedSpaceOperation` 和 `initWithWindows:spaceID:`，但不走 Mach-O C++ dispatcher；它直接执行 `performWithWMBridgeDelegate`。 | [`SkyLightSpace.swift` L117-L140](https://github.com/ejbills/WindowKit/blob/57f3dede3b014fb098dd11dc0973d245cd9bb161/Sources/WindowKit/SystemBridge/SkyLightSpace.swift#L117-L140) | HEAD `57f3ded`，2026-11-16 | [源码事实] |
| 它使用 `class_createInstance` + `method_getImplementation`，而不是 `objc_msgSend` 的 `alloc`/initializer 调用；这可能是避开 `realizeClassWithoutSwift` trap 的候选，但没有 27.0.1 的直接 issue 证明。 | [`WindowStash.swift` L12-L41](https://github.com/ejbills/WindowKit/blob/57f3dede3b014fb098dd11dc0973d245cd9bb161/Sources/WindowKit/SystemBridge/WindowStash.swift#L12-L41)、commit [`5c7a107`](https://github.com/ejbills/WindowKit/commit/5c7a1073a11607a61f257c0a8ee9dcbb4d65e1e3) | 2026-05-08；2026-08-25 重构 | [源码事实 + 推测] |
| 该实现只验证目标 Space 是否在 managed displays 中，并把 operation dispatch 当作已提交；没有在 `WindowSpaces.move` 内等待 membership 读回。 | 同上 | HEAD `57f3ded` | [源码事实] |
| 仓库当前没有关于该 move API 的 open issue；这不等于已验证 macOS 27。 | [WindowKit issues](https://github.com/ejbills/WindowKit/issues) | 截至 2026-11-18 | [项目状态] |

### DockDoor

| 结论 | 证据 | 日期/版本 | 类型 |
|---|---|---|---|
| DockDoor 当前源码直接查找 bridged class、`initWithWindows:spaceID:` 与 `performWithWMBridgeDelegate`，通过 `perform`/`method(for:)` 调用；没有 Mach-O dispatcher 查找。 | [`PrivateApis.swift` L175-L210](https://github.com/ejbills/DockDoor/blob/baf6425a981b09acb79189ec568e7c189b70a0ce/DockDoor/Utilities/PrivateApis.swift#L175-L210)、commit [`f144d36`](https://github.com/ejbills/DockDoor/commit/f144d36) | HEAD `baf6425`，2026-11-10 | [源码事实] |
| `WindowSpaces.move` 先读 target Space，再调用上述函数；返回 `true` 只表示操作被提交，调用方还会更新自己的缓存。 | [`WindowDiscoveryShared.swift` L565-L584](https://github.com/ejbills/DockDoor/blob/baf6425a981b09acb79189ec568e7c189b70a0ce/DockDoor/Utilities/Window%20Management/WindowDiscoveryShared.swift#L565-L584) | 同上 | [源码事实] |
| 仓库要求 Xcode 27 / macOS 27；issue #1729 仍把“把窗口移到当前 Space”当作现有功能请求焦点。 | [`CONTRIBUTING.md` L11](https://github.com/ejbills/DockDoor/blob/baf6425a981b09acb79189ec568e7c189b70a0ce/CONTRIBUTING.md#L11)、[#1729](https://github.com/ejbills/DockDoor/issues/1729) | 2026-11-12 | [源码事实 + issue 报告] |

**限制：** “支持 macOS 27 构建”不是“在 27.0.1 上 bridged move 已验证”的证明。DockDoor 的源码只证明它选择了 selector 路线。

### spacekit

| 结论 | 证据 | 日期/版本 | 类型 |
|---|---|---|---|
| `spacekit` 的 `move.m` 通过 `NSClassFromString`、`instancesRespondToSelector(performWithWMBridgeDelegate)`、`alloc/init` 和 `performWithWMBridgeDelegate` 移动窗口；没有 Mach-O dispatcher。 | [`internal/skylight/move.m` L6-L29](https://github.com/cehbz/spacekit/blob/3da4aed73e922dfad3eced7888c3ad69b2c27845/internal/skylight/move.m#L6-L29) | HEAD `3da4aed`，2026-11-12；move 代码引入于 commit `dc25dbc`，2026-06-12 | [源码事实] |
| 该 README 只声明在 macOS 26.5 验证；没有 macOS 27 验证声明，后续提交也未修改 move 实现。 | [`README.md`](https://github.com/cehbz/spacekit/blob/3da4aed73e922dfad3eced7888c3ad69b2c27845/README.md) | 2026-11-12 | [源码事实] |
| 仓库没有 open issue；这是项目规模/状态事实，不是 27 兼容性证书。 | [spacekit issues API](https://github.com/cehbz/spacekit/issues) | 截至 2026-11-18 | [项目状态] |

## 本机只读运行时复核

在不实例化 move operation、不移动窗口的前提下，本次调研运行了 Objective-C runtime/Mach-O 探测，结果如下。

| 探测项 | 结果 | 解释 |
|---|---|---|
| `dlopen` SkyLight | 成功 | framework 路径可用，实际 image 由 dyld shared cache 提供 |
| `dlsym("__ZL54SLSPerformAsynchronousBridgedWindowManagementOperationP47SLSAsynchronousBridgedWindowManagementOperation")` | `NULL` | C++ dispatcher 不是动态导出符号 |
| `dlsym("SLSMoveWindowsToManagedSpace")` | 非空 | 旧 SLS 入口仍可解析 |
| `NSClassFromString("SLSBridgedMoveWindowsToManagedSpaceOperation")` | 找到 | 27.0.1 的 class 仍存在 |
| `instancesRespondToSelector(initWithWindows:spaceID:)` | 返回 true | initializer selector 存在 |
| `instancesRespondToSelector(performWithWMBridgeDelegate)` | 返回 true | async execute selector 存在 |
| initializer type encoding | `@32@0:8@16Q24` | receiver、selector、object、`uint64_t` 参数形态匹配 |
| perform type encoding | `v16@0:8` | 无参数、无返回值的 async 调用形态 |
| SkyLight Mach-O image | `/System/Library/PrivateFrameworks/SkyLight.framework/Versions/A/SkyLight` | `dlopen` 路径可解析，但磁盘上的主二进制可以是 broken symlink；必须看已加载 image |
| Mach-O symtab 中的 mangled dispatcher | 找到；`n_type=0xe`、`n_sect=1`、`n_desc=0` | `0xe` 为 `N_SECT`，不是外部导出的 `N_EXT` 符号；这解释了 `dlsym` 失败 |

这只是“入口存在且可发现”的证据，不是“调用后一定移动”的证据。

## macOS 27 兼容性判断

| 路径 | macOS 27.0.1 / SIP-on 判断 | 证据边界 |
|---|---|---|
| Mach-O symtab + C++ dispatcher + `SLSBridgedMoveWindowsToManagedSpaceOperation` | **最可信的待验证路径**；入口存在，Hammerspoon PR 有精确 27.0.1 用户成功报告 | 仍需 Spool 自己的 helper 证明；没有 Apple 文档 |
| `performWithWMBridgeDelegate` | class 和 selector 存在，但 archived Spool 在 initializer 阶段 trap；DockDoor/WindowKit 源码使用它不等于 Spool 可用 | 不能从 selector 存在推导出可安全调用 |
| 旧 `SLSMoveWindowsToManagedSpace` | 本机 symbol 存在但现有 Spool 读回仍是 `bridge_noop`；27.3 beta issue 还报告 error 3 | 不能把符号存在当作能力存在 |
| `SLSSpaceSetCompatID` + `SLSSetWindowListWorkspace` | Hammerspoon 1.1.1 在精确 27.0.1 报告 `true` 但不动；不是 27 的可靠 fallback | 主要证据是 14.5–26 的 workaround，已被现代版本报告推翻 |
| yabai scripting addition | 不属于 Spool 的 SIP-on 路径；yabai 自己在 macOS 27 SA/offset 仍需额外维护 | 不能用于 Spool 当前无 SA 架构 |
| 27.3 beta WindowManager gate | #2853 报告 WindowManager 直接拒绝 bridged operation；Apple 27.3 release notes 同时改了 Device Control/Data Access 和 Accessibility 权限呈现 | 不能外推到 27.0.1；也没有证明两者存在因果关系 |
| 私有 entitlement/TCC | `WindowManager.app` 自身持有 `com.apple.private.skylight.windowmanager`；没有 primary source 证明普通调用者需要它，或需要某个 Accessibility entitlement | 未证实；不要把系统 host 的 entitlement 当作调用前提 |

### 不能从源码证明的风险

1. **调用是否真的被 WindowManager 接受，以及接受后的延迟/失败语义。** bridged operation 是异步的；源码只能证明存在一种提交方式，不能证明目标 Space、窗口类型、当前 Space、应用进程状态都满足服务端条件。[本机源码检查 + issue 报告]
2. **`class_createInstance` + direct IMP 是否能绕过 archived Rust 的 `realizeClassWithoutSwift` trap。** 这是 WindowKit 的源码事实，但本机没有完成 instance 级实验；必须当作候选假设。[推测]
3. **Spool 的 caller identity、签名/TCC/entitlement 是否影响结果。** 目前没有 Apple 私有 API 文档或 Spool 实测证据。
4. **27.0.1 成功是否适用于空 Space、隐藏/最小化窗口、非当前 display、multiple display 和窗口生命周期变化。** Hammerspoon PR 的成功报告主要覆盖普通 user Space；issue #2789 仍有空 Space 失败报告（26.4.1）。
5. **未被捕获的 Objective-C exception/SIGTRAP 会直接杀死 daemon。** 不能在主 daemon 进程里以“试一下”方式验证，必须父子进程隔离。

## 与 archived Rust 及当前 Spool 的差异

### archived Rust

- 位置：本地历史 `ff164a41^:archive/src/manager.rs` 附近的 `bridged_window_move_class` / `create_bridged_window_move_operation` / `perform_native_space_intent`。
- 检查方式：`AnyClass::get` 后检查 `initWithWindows:spaceID:` 与 `performWithWMBridgeDelegate`。
- 调用方式：`[class alloc]`，`msg_send![allocated, initWithWindows:..., spaceID:...]`，随后 `msg_send![operation, performWithWMBridgeDelegate]`。
- 已知风险：任务提供的本机实测在 `initWithWindows:spaceID:` 的 `realizeClassWithoutSwift` 处 `EXC_BREAKPOINT/SIGTRAP`。这说明“selector 存在”不等于“这条实例化路径安全”。[任务已有实测；本文未复现]

### 当前 Spool

当前 [`crates/spool-platform/src/skylight.rs`](../../crates/spool-platform/src/skylight.rs) 的顺序是：

1. `dlsym` 查找 mangled `SLSPerformAsynchronousBridgedWindowManagementOperation`；
2. 仅当 dispatcher 非空且 `SLSBridgedMoveWindowsToManagedSpaceOperation` 可找到时，`alloc` + initializer + dispatcher；
3. dispatcher 不存在时，转入 `SLSMoveWindowsToManagedSpace`；
4. system probe 在 dispatch 后等待 `SLSCopySpacesForWindows` 读回；读不到目标 Space 时输出 `bridge_noop`。

关键差异：

| 项目 | archived Rust | 当前 Spool |
|---|---|---|
| 主执行入口 | operation 的 `performWithWMBridgeDelegate` selector | 私有 C++ dispatcher |
| dispatcher 解析 | 没有 | `dlsym` mangled 符号 |
| initializer | `AnyClass::get` + `alloc` + `objc_msgSend` | 同样 `AnyClass::get` + `alloc` + `objc_msgSend` |
| 27.0.1 结果 | 任务实测 trap | dispatcher lookup 失败，落旧 SLS；probe 读回为 `bridge_noop` |
| fallback | 无（直接 selector 路径） | 旧 `SLSMoveWindowsToManagedSpace` |
| 成功判定 | 仅 dispatch | probe 以 membership 读回判定，架构上更正确 |

因此当前 `bridge_noop` 不是 `move_windows_to_space()` 返回了某个名为 `bridge_noop` 的错误，而是 probe 在 `Dispatched` 后没有观察到 membership 变化。这个区分应保留。

## 对 Spool 的最小可验证下一步

### 推荐路径（先 spike，后 production）

1. **隔离一个一次性 child probe，不要把实验直接放进 `spool-daemon`。** 目标是在出现 `EXC_BREAKPOINT/SIGTRAP` 时只杀死子进程，主 daemon 不受影响。
2. **先只读验证三个能力：**
   - 从已加载 SkyLight image 的 `LC_SYMTAB` 找到完整 mangled dispatcher；
   - 找到 class；
   - 找到 initializer method 并核对 type encoding `@32@0:8@16Q24`。
3. **在 child probe 内按两个变体依次测试，且每个变体单独进程：**
   - **Variant A（首选假设）：** `class_createInstance` + `method_getImplementation(init)` 直接调用 + C++ dispatcher；照 WindowKit 的做法绕开 `objc_msgSend` 的 `alloc/init` 路径。该做法只是源码候选，尚未证明能避开 archived trap。
   - **Variant B（yabai 对照）：** `objc_getClass` + `[cls alloc]` + initializer IMP/`objc_msgSend` + C++ dispatcher。用于判断 archived trap 是否来自 `objc_msgSend`/array bridging。
4. **暂时不要以 `performWithWMBridgeDelegate` 作为生产首选。** 若要做 selector 诊断，必须再起一个独立 child process；只有 C++ dispatcher 路线失败且 selector 路线在本机稳定成功时，才讨论把它作为受控 fallback。
5. **每次 dispatch 后只读 membership：** 用 `SLSCopySpacesForWindows(cid, 0x7, [windowID])` 轮询目标 Space；至少等待 2 秒。不能依赖 dispatcher 的返回值或 operation 释放后的瞬时状态。
6. **保留旧 SLS fallback，但按版本/能力降级：** 仅在 bridged 入口不可用或明确的 legacy macOS 上尝试；macOS 27 上不要把 `SLSMoveWindowsToManagedSpace` 的“函数存在”当作“移动成功”。
7. **不要重新引入 compat-ID/SA 作为 27 的默认 fallback：** compat-ID 在 Hammerspoon 27.0.1 已有返回 true 但不动的报告；SA 需要 Spool 不拥有的 Dock 注入体系，且会破坏 SIP-on 架构。
8. **production 接线保持异步语义：** `Dispatched` 只表示已提交，只有全部窗口 membership 读回目标 Space 后才能提交 Spool 容器树；部分移动按现有 ADR 的 `partial`/对账策略处理。

### 推荐验证命令

先跑 Spool 现有探测，确认环境有第二个普通 Space：

```sh
./scripts/build-system-probe
./.build/system-probes/spool-system-probe --case RM-SPACE-002 --json
./scripts/feature-preflight --deep --json
```

在实验期间观察 WindowManager 是否明确拒绝/接受 operation：

```sh
log stream --style compact --predicate \
  'process == "WindowManager" AND eventMessage CONTAINS[c] "bridged window management operation"'
```

child probe 通过后，再跑 Spool 的真实系统与回归门槛：

```sh
cargo test -p spool-platform
./scripts/test-system
./scripts/real-machine-regression run --suite core --json
```

最终提交前按仓库规范运行：

```sh
cargo test --workspace
./scripts/check
./scripts/test-fast
./scripts/test-contract
./scripts/test-e2e
./scripts/test-system
./scripts/build
```

**Pass 条件：** helper 窗口的原 Space 和目标 Space 都能在 membership 读回中观察到；单次 dispatch 失败、超过 timeout、或 helper 只发生瞬时变化，都不能记为 PASS。

## 来源清单

### Apple 官方

- [macOS 27.3 Golden Gate Beta 2 Release Notes](https://developer.apple.com/documentation/macos-release-notes/macos_27_3-release-notes)（Apple，访问于 2026-11-18；未提及 bridged window operation）
- [Updates to Device Control and Data Access, and Full Disk Access in macOS](https://developer.apple.com/news/?id=oqng0zjk)（Apple，2026-11-16；只能说明 27.3 beta 2 的权限呈现变化，不能证明 27.0.1 bridge gate）

### yabai

- 仓库：[asmvik/yabai](https://github.com/asmvik/yabai)
- 最新 master：[`b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1`](https://github.com/asmvik/yabai/commit/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1)，2026-11-11
- [v7.1.25 release](https://github.com/asmvik/yabai/releases/tag/v7.1.25)，2026-05-08
- [`src/space_manager.c`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/space_manager.c#L665-L704)
- [`src/yabai.c`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/yabai.c#L148-L149)
- [`src/misc/macho_dlsym.h`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/misc/macho_dlsym.h#L55-L80)
- [`src/workspace.m`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/workspace.m#L17-L26)
- commits：[`ce798b7`](https://github.com/asmvik/yabai/commit/ce798b7aeddac1acbf461c19a5a6af399aa409bc)（2026-05-08）、[`3002fcf`](https://github.com/asmvik/yabai/commit/3002fcfe9dd50cb050ff50fc09f83edfa1dc0f0ab)（2026-05-08）、[`07408eb`](https://github.com/asmvik/yabai/commit/07408eb2c51cb2d3899f447949f7b64b4e911b0e)（2026-05-08）
- issues：[#2788](https://github.com/asmvik/yabai/issues/2788)（closed，2026-05-08）、[#2789](https://github.com/asmvik/yabai/issues/2789)（open，2026-05-12）、[#2853](https://github.com/asmvik/yabai/issues/2853)（open，2026-11-17）

### Hammerspoon

- 仓库：[Hammerspoon](https://github.com/Hammerspoon/hammerspoon)
- release：`1.1.1`，2026-02-26，commit [`1469832`](https://github.com/Hammerspoon/hammerspoon/commit/1469832361b4c3687ec7d589c1b4efe4d3b742ee)
- [`extensions/spaces/libspaces.m`](https://github.com/Hammerspoon/hammerspoon/blob/1469832361b4c3687ec7d589c1b4efe4d3b742ee/extensions/spaces/libspaces.m#L142-L202)
- [`extensions/spaces/private.h`](https://github.com/Hammerspoon/hammerspoon/blob/1469832361b4c3687ec7d589c1b4efe4d3b742ee/extensions/spaces/private.h#L10-L17)
- compat-ID 修复：[commit `63c8239`](https://github.com/Hammerspoon/hammerspoon/commit/63c8239c09ca6d32b0582001c9508b49cce859df)（2024-08-05）、[PR #3638](https://github.com/Hammerspoon/hammerspoon/pull/3638)
- 27.0.1 失效报告：[issue #3903](https://github.com/Hammerspoon/hammerspoon/issues/3903)（2026-10-07）
- 长期失效报告：[issue #3698](https://github.com/Hammerspoon/hammerspoon/issues/3698)（2024-10-06）
- Mach-O/dispatcher 修复：[PR #3889](https://github.com/Hammerspoon/hammerspoon/pull/3889)（2026-08-16；head `8cde946`；截至 2026-11-18 未合并）

### WindowKit

- 仓库：[ejbills/WindowKit](https://github.com/ejbills/WindowKit)
- 最新 master：`57f3dede3b014fb098dd11dc0973d245cd9bb161`（2026-11-16）
- [`SkyLightSpace.swift`](https://github.com/ejbills/WindowKit/blob/57f3dede3b014fb098dd11dc0973d245cd9bb161/Sources/WindowKit/SystemBridge/SkyLightSpace.swift#L117-L140)
- [`WindowStash.swift`](https://github.com/ejbills/WindowKit/blob/57f3dede3b014fb098dd11dc0973d245cd9bb161/Sources/WindowKit/SystemBridge/WindowStash.swift#L12-L41)
- move API 引入：[commit `5c7a107`](https://github.com/ejbills/WindowKit/commit/5c7a1073a11607a61f257c0a8ee9dcbb4d65e1e3)（2026-05-08）
- shared operation helper：[commit `2265e93`](https://github.com/ejbills/WindowKit/commit/2265e93b6b491220123a8798e620057788f2d13a)（2026-08-25）

### DockDoor

- 仓库：[ejbills/DockDoor](https://github.com/ejbills/DockDoor)
- 最新 master：`baf6425a981b09acb79189ec568e7c189b70a0ce`（2026-11-10）
- [`PrivateApis.swift`](https://github.com/ejbills/DockDoor/blob/baf6425a981b09acb79189ec568e7c189b70a0ce/DockDoor/Utilities/PrivateApis.swift#L175-L210)
- [`WindowDiscoveryShared.swift`](https://github.com/ejbills/DockDoor/blob/baf6425a981b09acb79189ec568e7c189b70a0ce/DockDoor/Utilities/Window%20Management/WindowDiscoveryShared.swift#L565-L584)
- [`CONTRIBUTING.md`](https://github.com/ejbills/DockDoor/blob/baf6425a981b09acb79189ec568e7c189b70a0ce/CONTRIBUTING.md#L11)
- 相关 open issue：[#1729](https://github.com/ejbills/DockDoor/issues/1729)（2026-11-12）

### spacekit

- 仓库：[cehbz/spacekit](https://github.com/cehbz/spacekit)
- 最新 master：`3da4aed73e922dfad3eced7888c3ad69b2c27845`（2026-11-12）
- [`internal/skylight/move.m`](https://github.com/cehbz/spacekit/blob/3da4aed73e922dfad3eced7888c3ad69b2c27845/internal/skylight/move.m#L6-L29)
- 引入提交：[`dc25dbc`](https://github.com/cehbz/spacekit/commit/dc25dbc5627ee403c6ff3393a27f495bfa551463)（2026-06-12；commit message 明确写 verified on 26.5）
- [`README.md`](https://github.com/cehbz/spacekit/blob/3da4aed73e922dfad3eced7888c3ad69b2c27845/README.md)

### Spool 本地来源

- [`crates/spool-platform/src/skylight.rs`](../../crates/spool-platform/src/skylight.rs)（当前代码）
- [`docs/adr/0013-window-space-moves-commit-after-membership-readback.md`](../../docs/adr/0013-window-space-moves-commit-after-membership-readback.md)
- [`docs/reference/macos-window-management-api-capabilities.md`](macos-window-management-api-capabilities.md)
- [`docs/agents/real-machine-regression.md`](../../docs/agents/real-machine-regression.md) 的 RM-SPACE-002
- 本机历史 commit `ff164a41` 的父提交中的 `archive/src/manager.rs`（archived Rust 的 selector 路线）

## 相关但未证实的线索

- **WindowManager.app 自身 entitlement：** 本机 `codesign` 显示它有 `com.apple.private.skylight.windowmanager` 等私有权限。这只是系统 host 的配置；没有证据表明第三方调用者需要复制该 entitlement。[本机实测 + 未证实]
- **Accessibility/TCC：** Spool 仍可能需要 Accessibility 才能读窗口/做其他操作；但没有 primary source 证明本 bridged move 需要某个新的 Accessibility entitlement 或新的 27.3 `System & App Protection Override` 项目。[未证实]
- **空 Space、多个 display、fullscreen/Split View：** yabai #2789 是 26.4.1 的空 Space 失败报告；WindowKit/spacekit 源码主要约束为 user Space；这些条件不应从当前 27.0.1 的单窗口 probe 外推。[issue 报告/源码事实]
- **27.3 beta 的 WindowManager rejection：** 这是比 Spool 目标版本更晚的 OS 报告。它可能表示 Apple 后续收紧了调用者检查，也可能只是 beta regression；Apple release notes 没有直接说明该 bridge。[未证实]
