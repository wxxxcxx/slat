# 02 — 启动后不平铺：过滤与建树都依赖"AX 能读全"

Status: ready-for-agent
Blocked by: —

Type: task

## 目标

daemon 启动后立刻在当前活动 Space 上平铺，不需要用户先手动跑一次 `spool retile`。

## 背景

真机现象：`spool run` 启动之后窗口没有平铺，必须切一次 Space、或手动跑一次 `retile`，才开始平铺。

已实测的两个前提：

1. **AX 只能读到活动 Space 上的窗口。** 在 Space 131 上读 Orca/OPPO/Chrome/Telegram 的 `AXWindows`，四个应用全部返回 **0 个窗口**；Finder 返回 1 个但 `_AXUIElementGetWindow` 拿到的 ID 不是目标窗口。切到它们所在的 Space 1 之后，同一批查询全部命中。

2. **`standardVisible` 过滤器会因此丢窗口。** `Sources/SpoolOS/WindowManager/WindowEnumerator.swift:96-103`：

   static func isStandardWindow(_ window: Window, axSubrole: String?, axFrame: Rect?) -> Bool {
       if let axSubrole {
           return axSubrole == (kAXStandardWindowSubrole as String)
       }
       return window.layer == .normal
           && (axFrame?.width ?? 0) > 50
           && (axFrame?.height ?? 0) > 50
   }

   注释里写的是"`axSubrole` 为 nil 时退回 `layer == .normal` 且尺寸合格"。但 `Sources/SpoolOS/OS/SystemDesktop.swift` 的 `windows(filter:on:)` 走的是 `WindowEnumerator.enumerateWindows(filter:)` → `filtered(...)`，而 `resolveAXElement(for:)` 在 AX 读不到该窗口时返回 `nil`，`axElement` 为 `nil` → `axSubrole` 与 `axFrame` **两者都是 nil** → 上面那条退回分支里的尺寸条件 `(axFrame?.width ?? 0) > 50` 恒为 `false` → **窗口被丢掉**。

   也就是说：AX 读不到的窗口不是"按 layer 退回"，而是"因为拿不到尺寸而必然被丢"。这正是启动后树是空的直接原因。

3. `retileAll()`（`Sources/SpoolCore/Runtime/WindowModel.swift:144-153`）与 `reconcileMembership()` 用的都是 `liveManagedWindows(filter: .standardVisible)`，所以两者在同一个前提上下不来。

## 需要先定的判断

这一张有一处**设计取舍**必须先想清楚，不能直接改代码：

- 选项 A：让"AX 读不到尺寸"不再导致丢弃——把退回分支改成"layer 合格就接受"，并记一条 `debug` 诊断说明"这个窗口是未经 AX 确认的标准窗口"。
- 选项 B：启动时先等一次活动 Space 稳定（例如等第一次 `spaceChanged` 或等显示器读数稳定），再 `retileAll()`。
- 选项 C：`retileAll()` 改用更宽的过滤（`onScreenAnyWindow`），由分类器在后续对账里把非标准窗口挪进浮动层。

**A 与 B 不互斥。** 推荐先做 A（它是"过滤器在证据不足时的行为"这一条独立缺陷），B 作为启动时序的补强另开一张。

## 范围

1. 修 `isStandardWindow` 的退回分支：`axSubrole == nil` 时，不再要求 `axFrame` 尺寸（因为 AX 读不到时尺寸必然也读不到）。改成"`axSubrole` 为 nil 时，只要求 `layer == .normal`"，并在调用点记一条 `debug` 级诊断，字段带窗口标识与"unconfirmed standard window"。
   - 同时要保住原本想挡掉的东西：`minimumSize` 那道过滤（`filtered` 里 `filter.minimumSize` 分支）仍然用 `cgBounds`（WindowServer 事实，不依赖 AX）。**不要**把 `minimumSize` 也从 `cgBounds` 改成 AX 尺寸。
2. 为这个退回分支写测试：构造一个 `axSubrole == nil` 且 `axFrame == nil`、`cgBounds` 尺寸合格的 `Window`，断言 `isStandardWindow` 返回 `true`；再构造一个 `layer != .normal` 的同形状窗口，断言返回 `false`。

## 测试

`Tests/SpoolOSTests/`，用构造值（`Window` 是纯事实类型，`isStandardWindow` 是 `static` 纯函数，不需要真窗口）：

1. `axSubrole` 与 `axFrame` 都 nil、`layer == .normal` → `isStandardWindow == true`。
2. `axSubrole` 与 `axFrame` 都 nil、`layer == .floating` → `false`。
3. `axSubrole == "AXDialog"`（AX 读到了但非标准）→ `false`（不能因为退回分支放宽而把对话框也收进来）。
4. `axSubrole == "AXStandardWindow"` → `true`（既有行为不变）。

真机验证（写进 `## Answer`）：在**非窗口所在**的 Space 上启动 daemon，观察是否立刻平铺（预期：改完 A 之后，那些 AX 读不到的窗口仍会进树，但因为它们不在当前 Space，`applyLayout` 的写入会被系统拒绝，日志里出现 `error` 级 `window write refused`。**这是预期行为，不是新缺陷**——真正的"启动即平铺"依赖 B）。

## 验收

- `isStandardWindow` 的退回分支不再依赖 `axFrame` 尺寸。
- 四条测试全绿；`swift test` 全绿且测试声明计数不下降。
- `grep -n "axFrame?.width ?? 0" Sources/SpoolOS/WindowManager/WindowEnumerator.swift` 那条判断里不再有它对 `axSubrole == nil` 路径的影响。

## 不在范围

- `retileAll()` 的启动时序（另开一张）。
- 切 Space 时销毁替身（见 01 号）。
- AX 权限本身（已确认 ✅ Granted）。
