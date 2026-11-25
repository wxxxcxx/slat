# 研究：macOS 27 上哪条路径能真正切 Space

Status: 完成；真机实测 + 源码对照；产品建议见文末
Date: 2026-11-25
Branch: `wxxxcxx/gesture-land`（基于 main `97ba95d7`）
Host: Darwin 27.0.0（macOS 27），单显示器 `E92F715F-CCDC-44E8-9CFF-F80F7B16005A` 1920x1080
范围：只读诊断 + 真机切 Space 实验；未改系统设置、未动窗口内容、未恢复私有 `SLSManagedDisplaySetCurrentSpace`（ADR-0033）

## 一句话结论

`97ba95d7` 移植的 yabai 手势**字段本身没错，但 macOS 27 不再接受裸 Dock-swipe**：Dock 要求每个 `DockControl` 事件带一段序列化 IOHID payload（CGEvent 字段 `4205`）并配一个 companion `Gesture(29)` 事件，否则静默丢弃。补齐这两样后，同一台机器上手势 **10/10 成功、56–80ms、无动画、无双 Space 合成**。若不想碰这套私有字节布局，公开按键 `Ctrl+Fn+←/→` 也 **10/10 成功**，代价是每步 ~600ms 的系统动画，并依赖「向左/向右移动一个空间」快捷键处于启用状态。

## 方法（可复现）

一次性工具全部在 `/tmp/space-lab/`（不进 `crates/`）：

| 工具 | 作用 |
| --- | --- |
| `space_lab.swift` | 只读 SLS 读回 + 裸手势 / `Ctrl(+Fn)+方向键` / `Ctrl+数字` 注入 |
| `space_lab27.swift` | macOS 27 payload 手势（移植自 [noswoosh](https://github.com/mmathys/noswoosh) / [iss](https://github.com/joshuarli/iss)） |
| `space_ax.swift` | Hammerspoon 式路径：`CoreDockSendNotification` 开 Mission Control + AXPress 空间缩略图 |
| `luma.swift` | 截图平均亮度，排除 noswoosh 记录的「黑屏落地」 |

读回一律用 `SLSCopyManagedDisplaySpaces`（display 的 `Spaces` 顺序 + `Current Space.id64`）加 `CGWindowListCopyWindowInfo(.optionOnScreenOnly)` 里 `owner=Window Server, layer=24` 的菜单栏窗口：

```shell
/tmp/space-lab/space_lab noop 0                  # 只读状态
/tmp/space-lab/space_lab gesture -1 session      # 现产品路径（yabai 裸手势）
/tmp/space-lab/space_lab27 +1                    # macOS 27 payload 手势
/tmp/space-lab/space_lab chord -1 hid            # 公开按键 Ctrl+Fn+←
/Users/W/Workspace/Personal/spool/.build/product/spool space switch 5133   # 产品命令
```

判定标准：`Current Space.id64` 在 2s 内变成目标；切换后 2s 再读一次，屏上必须只有**一条**属于当前 Space 的菜单栏窗口（双 Space 合成的硬信号，见 `.scratch/space-restore-bug/diagnosis.md`）。

## 实测结果

2026-11-25 11:19–11:32 CST。显示器 Space 顺序 `[1, 3987, 3794, 5133]`（11:30 之后变成 `[1, 3987, 3794]`，见「环境变化」）。

| # | 路径 | 能否切换 | 额外权限 | 用户设置依赖 | 实测耗时 | 双 Space 合成 |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | **现产品**：裸 yabai 手势（字段 55/110/123/124/129/132，phase 1→4，`SessionEventTap`） | ❌ 0/3（另 1 次产品命令同样失败） | Accessibility | 无 | 产品命令 2.057s 超时 | 无（根本没切） |
| 2 | **macOS 27 payload 手势**（+ 字段 `4205` IOHID blob + companion `Gesture(29)`） | ✅ 10/10 单步；4/4 三步 | Accessibility | 无 | 单步 56/59/60/60/64/66/68/71/74/80ms；三步 61/69/74/104ms | 无（每次 1 条菜单栏） |
| 3 | **`Ctrl+Fn+←/→`**（`CGEvent` 键盘，HID 与 Session tap 都行） | ✅ 10/10 单步；4/4 三步 | Accessibility | **是**：「调度中心 → 向左/向右移动一个空间」（本机 79/81 enabled） | 单步 587–631ms；三步 620/621/640/905ms | 无 |
| 4 | **`Ctrl+1..9`** | ❌ 0/2 | Accessibility | 是：「切换到桌面 N」，本机 118–126 全部 `enabled=0` / 缺失 | — | — |
| 5 | **AppleScript**：`key code 123 using {control down}` | ✅ 1/1 | Automation（osascript→System Events）+ Accessibility | 同 3 | `osascript` 416ms 返回，切换已完成 | 未观察到 |
| 6 | **Hammerspoon 做法**（Mission Control + AXPress） | ⚠️ 原版在 27 失效（见下）；改到新 AX 根后 ✅ 1/1 | Accessibility | 无 | MC 可见 228ms；AXPress→切完 649ms | 无 |
| 7 | **AppleScript 驱动 Mission Control** | ✅ 1/1 | Automation + Accessibility | 无 | ~1.2s（含 MC 动画） | 无 |
| 8 | **yabai 当前 master** 的 `space --focus` | 源码与 #1 逐字相同 → 27 上同样会被丢弃 | Accessibility | 无 | — | — |

「双 Space 合成」列：每条成功路径切换后 2s 再采样，屏上都只有一条菜单栏窗口（`187392[1]` / `187394[3987]` / `187329[3794]` 之一），没有出现 `diagnosis.md` 里那对 `[1]`+`[3987]` 并存的画面。

### 1. 现产品手势：字段全对，但 macOS 27 需要额外 payload

我们的 `post_native_space_gesture`（`crates/spool-platform/src/skylight.rs:339`）与 yabai `src/space_manager.c:927-988` **逐项一致**：

| 项 | 我们 | yabai master | 结论 |
| --- | --- | --- | --- |
| `kCGSEventTypeField`(55) | 30 (`kCGSEventDockControl`) | 30 | 一致 |
| `kCGEventGestureHIDType`(110) | 23 (`kIOHIDEventTypeDockSwipe`) | 23 | 一致 |
| `kCGEventGestureSwipeMotion`(123) | 1（水平） | 1 | 一致 |
| `kCGEventGestureSwipeProgress`(124) | `±1.0` | `sign`（±1.0） | 一致 |
| `kCGEventGestureSwipeVelocityX`(129) | `±9999` | `±9999` | 一致 |
| `kCGEventGesturePhase`(132) | 1 然后 4，每步一对 | 1 然后 4，每步一对 | 一致 |
| tap | `kCGSessionEventTap` | `kCGSessionEventTap` | 一致 |
| 空事件预打 | 无 | 无 | 都不需要 |
| `kCGEventSourceUserData` | 未设 | 未设 | 都不是原因 |

所以「我们发错了」这个假设可以排除——**yabai 的裸手势在 macOS 27 上同样不落地**。差异在 27 新增的校验：

> macOS 27 added validation: synthetic Dock swipes must carry a serialized raw IOHID queue payload in CGEvent field 4205, and each DockControl event must be paired with a companion gesture event. Without this the Dock silently ignores the event. — [noswoosh `noswoosh.swift:30-34`](https://github.com/mmathys/noswoosh/blob/main/noswoosh.swift)

补上后（字段 `4205` 里是 28 字节 queue header + 40 字节 `IOHIDFluidTouchGestureData` + 28 字节 `IOHIDVelocityEventData`；每个 `DockControl` 后面紧跟一个 `kCGSEventGesture`=29 的 companion 事件；`progress` 用 `±0.1` 而不是 `±1e-4`）实测 10/10 落地：

```
before: cur=3987 spaces=[1, 3987, 3794, 5133]
posted 27-gesture right=true steps=1
CHANGED after 68ms: cur=3794 ...
after menuBars: [(187329, [3794])]
```

注意 27 路径的两个坑（我们复现时都带上了）：方向相对于「自然滚动」开关（本机未设置 = 默认开，`right=true` 用负 progress/velocity）；`progress` 太小（`1e-4`）会「切过去但黑屏落地」，`0.1` 实测截图平均亮度 21、暗像素 1.5%，正常绘制。

### 2. 公开按键 `Ctrl+Fn+←/→`：可用，但依赖系统快捷键

本机 `defaults` 里 `AppleSymbolicHotKeys` 的实测值：

| id | 含义 | enabled | 录制值 |
| --- | --- | --- | --- |
| 79 | 向左移动一个空间 | **1** | keycode 123（←），修饰 8650752 = Ctrl+Fn |
| 81 | 向右移动一个空间 | **1** | keycode 124（→），修饰 8650752 = Ctrl+Fn |
| 118 | 切换到桌面 1 | **0** | keycode 18（"1"），Ctrl |
| 119–126 | 切换到桌面 2–9 | 缺失 | — |

所以 `Ctrl+←/→` 能用、`Ctrl+1..9` 不能用（实测 0/2，与设置一致）。

一个必须写进代码的细节：**`CGEvent` 只带 `.maskControl` 不会触发**（实测 0/1），必须带 `.maskSecondaryFn`。真实录制里的 fn 位来自方向键本身，但合成事件没人替我们补。`System Events` 会替我们补：同一台机器上 `osascript -e 'tell application "System Events" to key code 123 using {control down}'` 能切，而我们的 `CGEvent`（仅 Ctrl）不能。

产品影响：快捷键被关掉时，合成按键会作为普通按键**漏进前台 app**（`Ctrl+←` 在文本框里是移动光标）。因此必须先用 `CFPreferencesCopyAppValue` 读 `com.apple.symbolichotkeys` → `AppleSymbolicHotKeys.79/81` 的 `enabled` 与 `parameters`，确认启用后按录制值（keycode + modifiers）发送，而不是硬编码 Ctrl+方向键。

### 3. Hammerspoon：不碰私有 SLS，走 Mission Control + Accessibility；但 27 上 AX 根换了进程

`hs.spaces.gotoSpace` 完全不用 `SLSManagedDisplaySetCurrentSpace`，也不用 `SLSShowSpaces/SLSHideSpaces`：

- `extensions/spaces/spaces.lua:754` `gotoSpace` → `openMissionControl()` → `findSpacesSubgroup("mc.spaces.list", screenID)` → `child:performAction("AXPress")`；
- `spaces.lua:98` `openMissionControl` → `_coreDesktopNotification("com.apple.expose.awake")`；
- `extensions/spaces/libspaces.m:246` → `CoreDockSendNotification(message, 0)`（ApplicationServices 导出，实测 `result=0`）。

macOS 27 上 Mission Control 的 AX 树整体从 **Dock** 挪到了 **WindowManager**：

- Dock 进程仍有 `AXIdentifier=mc` 的 group，但 `AXChildren` 为空（`mc` 只剩壳）；所以 Hammerspoon master 的 `gotoSpace` 会停在 `"no display with specified id found"`。
- WindowManager 进程的 application 元素直接挂着 `mc.display`（`AXDisplayID=3`）→ `mc.spaces`（`Spaces Bar`）→ `mc.spaces.list`（AXList）→ 每个 Space 一个 AXButton（`Desktop 1`、`Desktop 2`、…）。

按新根实现后实测可切（649ms，MC 自动关闭）。这条路径只用 Accessibility，终态是系统自己的过渡，但有一次可见的 Mission Control 闪现。

### 4. yabai 当前版本、Dock 事件、其它窗口管理器

- **yabai master**：`space_manager_focus_space`（`space_manager.c:992`）SIP-on 只回退到 `space_manager_focus_space_using_gesture`，和 #1 逐字相同；切换后**没有**额外同步（不刷 application windows、不写 Dock `_currentSpace`）。唯一的收尾是跨显示器时 `CGWarpMouseCursorPosition` + 一对 `CGPostMouseEvent`。
- **Dock 事件 `SLPSPostEventRecordTo`**：yabai 只拿它做**窗口焦点**记录（`src/window_manager.c:1287-1322`），没有任何 Space 切换用法；Hammerspoon 也没有。仓库能力文档同样把 `SLSShowSpaces`/`SLSHideSpaces` 归在「SA payload 才调用」清单（`docs/reference/macos-window-management-api-capabilities.md:205`），yabai 只在注入 Dock 的 payload 里用（`payload.m:581-584`）。所以「Dock 事件触发带过渡的切换」目前没有可用的公开/半公开入口。
- **AeroSpace**：明确不用 native Space，自己模拟虚拟 workspace（README:20-21、:132）。这是产品级选择：不切系统 Space 也能当窗口管理器。
- **Amethyst**：只有「把窗口扔到第 N 个 Space」（README:83-90），不切换当前 Space。
- **Rectangle Pro**：`Next/Previous Space` 是**模拟 macOS 自己的切换快捷键**，文档还要求用户把 App 里的快捷键改成和系统一致——等价于我们的 #3，不是新机制。
- **skhd**：只合成按键（`-k/--key`），切 Space 靠绑定到 `yabai`/AppleScript。
- **AppleScript / System Events**：`key code` 可用（#5）；Dock 没有 Space 脚本接口，UI scripting 现在要指向 `process "WindowManager"`（#7，实测可用）。

### 权限事实

- 实验进程：`CGPreflightPostEventAccess() = true`、`AXIsProcessTrusted() = true`；没有触发任何 Input Monitoring 授权请求。
- 产品 daemon：`spool status` 报 Accessibility ✅ / Screen Recording ✅；`accessibility_granted()` 就是 `AXIsProcessTrusted()`（`crates/spool-platform/src/accessibility.rs:39-41`），失败信息是「手势没落地」而不是 `Unsupported`，说明它确实拿到了授权并把事件发了出去。
- 结论：macOS 27 上这几条路径都不需要 Input Monitoring；合成输入只受 Accessibility（PostEvent）约束。

### 环境变化（如实记录）

11:27 显示器 Spaces 还是 `[1, 3987, 3794, 5133]`（`5133` 里是 Chrome 的一个视频窗口），11:30 再读变成 `[1, 3987, 3794]`——`5133` 这个 Space 消失了。实验只做切换/读回，没有任何写 Space、写窗口、开关 app 的调用；最可能是那个全屏窗口退出了全屏（全屏 Space 随窗口消失）。记录在此，避免后续对比数字时误判。

## 产品建议

**主路径：公开按键 `Ctrl+Fn+←/→`（#3）。**

- 只用公开 `CGEvent` 键盘事件，系统自己完成过渡，不需要任何私有字段/字节布局，跨 macOS 版本没有 payload 版本矩阵。
- 发送前读 `com.apple.symbolichotkeys` 的 79/81：`enabled != 1` → **直接报 `Unsupported`，并告诉用户开哪一项**（「系统设置 → 键盘 → 键盘快捷键 → 调度中心 → 向左/向右移动一个空间」）；启用则按录制的 keycode + modifiers 发送（用户改键也能跟上）。
- 多显示器：这条快捷键作用于**当前带焦点的显示器**，产品需要用 `CGWarpMouseCursorPosition`（yabai 同款）先把指针挪到目标显示器，再发按键，否则会切错屏。
- 读回仍用现有的 `readback_settled`（目标 Space + 无双菜单栏），2s deadline 足够（单步 ~600ms，三步 ~900ms）。
- 失败提示文案（禁用时）：`Space switching needs “Mission Control → Move left/right a space” in Keyboard Shortcuts.`

**可选快路径（不建议现在做）：macOS 27 payload 手势（#2）。** 即时（<100ms）、无动画、终态正确，但要维护一段反编译出来的 IOHID 字节布局、按 OS 版本分支、还要处理「自然滚动方向反转」和「progress 太小会黑屏落地」。它 26→27 已经静默失效过一次；作为默认路径的维护成本高于收益。若将来产品坚持要「即时切换」，应把它做成显式开关 + 落地自检（截图亮度/菜单栏），并保留按键路径作为回退。

**明确不要做的：** 恢复 `SLSManagedDisplaySetCurrentSpace`（ADR-0033，且是双 Space 合成的已知生产者）；也不要指望 `SLSShowSpaces`/`SLSHideSpaces` 在非注入进程里可用——yabai 只在 Dock payload 里调用。

## 复现清单

```shell
# 1) 现产品路径（失败，2.06s）
/Users/W/Workspace/Personal/spool/.build/product/spool space switch 5133

# 2) 裸手势（失败）
/tmp/space-lab/space_lab gesture -1 session

# 3) macOS 27 payload 手势（成功，~60ms）
/tmp/space-lab/space_lab27 +1

# 4) 公开按键（成功，~600ms）
/tmp/space-lab/space_lab chord -1 hid

# 5) Mission Control + AX（成功，~650ms，窗口会闪一下）
/tmp/space-lab/space_ax <space-id>
```

一次性工具与截图都在 `/tmp/space-lab/`，未进入仓库。
