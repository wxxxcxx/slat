# 诊断：daemon quit 后「别的 Space 的窗口叠在当前 Space 上」

Status: root-caused；实现已落（手势路径，无私有降级）；真机复验待 owner 安排
Date: 2026-11-25

> **2026-11-26 注：** CLI 入口已合并为 `spool status --windows`；RPC 方法 `dump` 保留。下文命令拼写为当时记录。
Branch: `wxxxcxx/space-restore-bug`
范围：只读诊断 + `switch_space` 实现。诊断阶段未启动 daemon、未写桌面。

## 一句话结论

不是窗口被搬到了当前 Space（SLS 归属仍是 #3987），而是 **WindowServer 的「显示器当前显示哪些 Space」集合里同时留下了 #1 和 #3987**，合成时把两个 Space 的整条窗口列表（含各自菜单栏）一起画了出来。

最可能的触发点：`crates/spool-platform/src/skylight.rs:225-249` 的 `switch_space()` 只调用了私有 `SLSManagedDisplaySetCurrentSpace`，**没有配套的 `SLSShowSpaces` / `SLSHideSpaces`**，也就是跳过了 WindowServer 的 Space 显示集合切换。yabai 唯一已知可用的 `SPACE_FOCUS` 序列是 `SLSShowSpaces(dest)` → `SLSHideSpaces(source)` → `SLSManagedDisplaySetCurrentSpace`（payload.m:581-584，commit b2dc8b4）。

## 实测事实（只读 SLS/CG 探针）

探针：`/tmp/spool-space-probe/probe.swift`、`onscreen_spaces.swift`（`CGWindowListCopyWindowInfo` + `SLSCopySpacesForWindows` + `SLSCopyManagedDisplaySpaces`，无任何写入）。

### 归属没有变

2026-11-25 10:21:26 CST，当前 Space = #1，显示器 Spaces = `[1, 3987, 3794]`：

```
id=186123 owner=Ghostty spaces=[3987] rect=12,43 1057x1025
id=183472 owner=Ghostty spaces=[3987] rect=1081,43 827x557
id=182429 owner=Ghostty spaces=[3987] rect=1081,613 827x456
```

三扇 Ghostty 的 Space 归属仍是 #3987。**不是 restore 把它们写到了当前 Space。**

### 「叠在一起」时它们出现在 on-screen 列表里

- 10:10:36（`alt+1` 之前）：三扇窗口 `onscreen=nil`，**不在** `.optionOnScreenOnly` 列表里。
- 10:13:35.99：owner 按 `alt+1`（`hotkey_action switchSpace`），10:13:36.19 返回 `switched`。
- 10:14–10:21（切换之后）：三扇窗口 `onscreen=true`，**在** `.optionOnScreenOnly` 里；同一时刻还在屏上的是：

```
onscreen id=187392 owner=Window Server layer=24 spaces=[1]     rect=0,0 1920x30
onscreen id=187394 owner=Window Server layer=24 spaces=[3987]  rect=0,0 1920x30
onscreen id=169999 owner=WindowManager layer=-2147483624 spaces=[1]
onscreen id=182343 owner=WindowManager layer=-2147483624 spaces=[3987]
onscreen id=191679 owner=spool layer=3 spaces=[3987] rect=0,0 1920x1080
onscreen id=191650 owner=spool layer=3 spaces=[1]    rect=0,0 1920x1080
```

两条 **WindowServer 菜单栏窗口**（layer 24，各自 `spaces=[1]` 与 `spaces=[3987]`）同时在屏，说明被合成的是**两个完整的 Space**，不是某个游离窗口。`spool dump` 的 `onscreen` 用的就是这份 `OptionOnScreenOnly` 快照（`crates/spool-platform/src/cg.rs:22-29`、`window_snapshot.rs:293`、`crates/spool-daemon/src/engine_host.rs:2348-2351`），所以事发时 dump 的 `onscreen=True visible=False` 正是这个状态。

### quit 本身不是触发器

`/tmp/spool-daemon.log`（pid 60766，09:39:54–10:06:13）：

```
10:06:12.283 shutdown_restore_started
10:06:13.075 "restore window enumeration failed" reason="AX window snapshot was invalidated is unavailable"
10:06:13.077 shutdown_restore_completed unrestored=0
```

`graceful_restore` 枚举失败、没有写入任何窗口；pid 60766 整个生命周期内也没有任何 `switchSpace` 调用。10:06:17 的截图拍到的是**已经存在的显示层叠加**，不是退出路径写出来的。10:13 的 `alt+1` 复现是干净的对照：切换前后同一批窗口在 onScreenOnly 里出现/消失。

## 调用链与写入时序

```
hotkey alt+1
  crates/spool-daemon/src/hotkey_router.rs:44-45   HotkeyCommand::SwitchSpace → RPC switchSpace
  crates/spool-daemon/src/lib.rs:1056-1064         parse target → engine.switch_space_target
  crates/spool-daemon/src/engine_host.rs:1497      switch_space_target
  crates/spool-daemon/src/engine_host.rs:1517-1519 self.desktop.switch_space(...)
  crates/spool-platform/src/system_desktop.rs:561-567
  crates/spool-platform/src/skylight.rs:225-249    SLSManagedDisplaySetCurrentSpace + 50ms×2s 轮询
```

`SLSManagedDisplaySetCurrentSpace` 返回后，轮询只要 `SLSCopyManagedDisplaySpaces` 报出目标 Space 就返回（日志实测 hotkey→result ≈ 196ms）。**之后同一命令栈立刻发生**：

- `engine_host.rs:1522-1524` 更新引擎当前 Space、adopt 窗口集合；
- `engine_host.rs:1527` → `apply_layout_for`（`engine_host.rs:3256-3276`）：写真实窗口（AXPosition/AXSize，`system_window_writer.rs:64-91`）、替身 `orderFrontRegardless`（`system_standin.rs:568`）、交互 overlay `orderFrontRegardless`（`system_interaction.rs:311-349` → `overlay.rs:642-644`）；
- `engine_host.rs:1528-1530` 刷新把手、保留/同步替身；
- `engine_host.rs:1531-1548` `try_activate_focused_container` → `writer.activate`（`system_window_writer.rs:114-136`）→ `NSRunningApplication.activateWithOptions(empty)` + AXRaise/AXMain/AXFocused（`appkit.rs:122-156`）。

`moveContainerToSpace --follow` 同样在 `engine_host.rs:1952-1976` 私有 set 后立即 `writer.activate`；失败回滚 `restore_follow_source`（`engine_host.rs:2015-2036`）会再 set 一次。也就是说：私有 set 之后 ~100–200ms 内就有一批窗口写入和激活，**没有任何「等 WindowServer 显示集合稳定」的收口**。

## 机制清单（逐条对照代码）

1. **`canJoinAllSpaces` / `moveToActiveSpace`**：仓库未使用。`presentation.rs:73-85` 只映射 `transient` / `ignoresCycle` / `canJoinAllSpaces`，所有产品 spec 的 `can_join_all_spaces` 都是 false，`moveToActiveSpace` 根本没有映射。排除。
2. **私有 set-current 跳过 Space 显示集合切换**：**命中**。yabai 的 `do_space_focus`（`payload.m:581-584`）在 `SLSManagedDisplaySetCurrentSpace` 前后必做 `SLSShowSpaces(dest)` / `SLSHideSpaces(source)`，并同步 Dock 的 `_currentSpace` ivar；我们只做第三步。`SLSManagedDisplaySetCurrentSpace` 改的是「当前」指针，显示器的 shown-Space 集合仍由 Show/Hide 维护，源 Space 没有被移出集合 → 两个 Space 的窗口列表一起参与合成。
3. **overlay / 面板 affinity**：overlay 是 per-Space、`transient + ignoresCycle`、无 `canJoinAllSpaces`（`overlay.rs:393-395`、`system_interaction.rs:311-349`）。切走后 3987 的 overlay 仍 `order_in` 并在屏（`onscreen id=191679 spaces=[3987]`），因为 order-out 只在 `ensure_overlay(space)` 被调用时发生，而它只对可见 Space 调用；设计依赖 macOS 自己隐藏（`engine_host.rs:3349-3352` 注释）。它会成为 3987 留在合成里的一个 on-screen 窗口（放大器/共因候选），但它只画自己的透明面板，不能解释**别人的**窗口。
4. **全屏 Space 残留**：09:41 绿点菜单测试把 FlClash 2776 送进原生全屏 Space #5073，quit 时还在 retire 5073 的 overlay。私有切换若与全屏过渡交错会加重，但本次 `alt+1` 复现不需要它。加重项。
5. **AX activate 切 Space**：已不是问题。`ActivateAllWindows` 已移除（`appkit.rs:122-137`，ADR-0026），且激活前有 Visible Space 守卫（`engine_host.rs:1565-1614`）。
6. **`graceful_restore` / `orphan_rescue` 无 Space 作用域**：真实但**不是本 bug**。`restore.rs:167-299` 的候选来自 `known_spaces.rs:781-821` 的全 Space 投影，`tests.rs:8664` 还钉着「恢复每个 Known Space 的 parked 窗口」；quit 时因枚举失败没有写。这是独立的跨 Space 写入风险，建议单独开 ticket，不要和本 bug 一起改。

## 为什么「别人的」窗口会被画到当前 Space

合成单位是显示器的 shown-Space 集合，不是单个窗口的归属。我们没有移动、也没有裁剪任何窗口（SLS 归属仍是 #3987）；源 Space 没有从集合里移除，于是 WindowServer 继续把它的整条窗口列表画出来——包括它自己的菜单栏窗口（`187394 spaces=[3987]`）和 WindowManager 窗口（`182343`）。Mission Control / 手势走一次**真实过渡**会重建这个集合，所以能恢复正常，与 owner 观察一致。

## 修复候选与取舍

### A. 私有路径补齐 Show/Hide（首选）

`skylight::switch_space` 里先读 `managed_display_spaces()` 得到源 Space，然后按 yabai 顺序：

```
SLSShowSpaces([dest]) → SLSHideSpaces([source]) → SLSManagedDisplaySetCurrentSpace(dest)
```

- 优点：对准真实机制；不需要系统快捷键；延迟基本不变。
- 风险：这两个符号在 `docs/reference/macos-window-management-api-capabilities.md:171,205,229` 里归在 SA payload 路径，**macOS 27 SIP-on 下从普通 daemon 调用是否生效未实测**；必须 dlsym 可选、失败回退并记诊断。顺序/失败语义要定义清楚（Show 成功而 Hide 失败会正好制造本 bug）。Dock 的 `_currentSpace` 仍不更新（SA-only），Mission Control 可能短期不同步。

### B. 改走系统过渡

用 CGEvent 合成系统 Space 快捷键（Ctrl+←/→ 或「切换到桌面 N」），让系统完成完整过渡。

- 优点：系统自己维护 shown 集合、Dock 模型和动画，终态正确。
- 风险：依赖用户系统快捷键配置；只能逐 Space 跳；慢（300–500ms+）；可能被全屏 App / 输入法吞掉；仍要靠 SLS readback 确认。

### C. 混合：私有快路径 + 只读一致性检测 + 归一化

切换后检测：枚举 `CGWindowList(.optionOnScreenOnly)`，对窗口读 `SLSCopySpacesForWindows`；最硬的信号是**两条不同 Space 的 WindowServer 菜单栏窗口（owner=`Window Server`, layer=24）同时在屏**（本次实测 `187392[1]` + `187394[3987]`），其次是「不属于任何 Visible Space 的窗口在屏」。判定不一致就归一化（优先 A 的 Show/Hide，回退一次真实过渡）。

- 优点：保留快路径，能自愈历史残留。
- 风险：必须过滤 Finder / Notification Center / sticky 等多 Space 窗口（实测它们的 `spaces` 是多值），检测本身要几条 SLS 读；归一化对用户可见。

### D. 先落地的低风险时序硬化

切换后不要立刻写窗口 / order overlay / activate：等一次「显示集合一致」重读（或固定的 ~150–250ms + 重读 `displays()`）再继续。它只避免在过渡窗口里叠加写入，不修复 shown 集合本身，适合和 A/C 同一提交。

**建议（已被 owner 裁决取代）**：A + C（检测/回退），B 作为回退；真机先验证 Show/Hide 符号可用性和调用后的 onScreenOnly 结果。D 作为同提交的时序硬化。

## 实现（owner 裁决之后）

owner 的裁决：**不保留私有 `SLSManagedDisplaySetCurrentSpace` 降级**——它就是根因，静默降级等于把制造双 Space 合成的路径留在产品里。因此实现改为：

- `crates/spool-platform/src/skylight.rs`：`switch_space()` 只走手势路径（默认非动画 `post_native_space_gesture`；`Ctrl+Fn+←/→` 动画路径已实现但暂无配置入口）。
- 私有 setter 的符号解析与调用一并删除；手势无法推导（当前 Space 读不到、目标不在本显示器、无 Accessibility、事件创建失败）返回 `Unsupported`，手势已发出但 readback 不通过返回 `Failed`。
- readback 判据：显示器 `current_space == target` **且** on-screen 列表里没有属于非当前 Space 的 WindowServer 菜单栏窗口（owner=`Window Server`, layer=24）。
- `crates/spool-daemon/src/engine_host.rs`：`switch_space_target` 与 follow 路径在平台失败时记一条 `Space switch failed` 诊断（desktop category），不做二次纠正性私有写入。
- 测试：`native_space_gesture_delta` 的顺序/跨显示器/delta=0；菜单栏 staleness 纯逻辑；动画快捷键；readback 的目标 Space 前置条件；daemon 失败诊断。

风险（已写入实现注释）：私有 CGEvent 字段可能随系统变化；System Settings 里关闭三/四指切换时手势是否仍有效需要真机确认；动画路径依赖用户系统快捷键。ADR 由另一张票写（0033）。

## 本次未做

- 未做真机复验（`alt+1` 后确认只有一条菜单栏），由 owner 安排。
- 未启动 daemon、未运行任何写桌面的 probe / e2e / real-machine suite。

