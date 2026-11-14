# 11 — Space 切换时保留替身，避免切回来后重建

Status: resolved
Blocked by: —

Type: task

## 目标

一个 Space 里的替身窗口应始终属于那个 Space：用户切走时它随 Space 隐藏，切回时立即随 Space 出现，不经过 `dismiss → present` 的销毁与重建。

## 背景

真机现象：切 Space 时替身消失；切回原 Space 后，要过一会才重新出现。

自动化回路 `swift test --filter 'SpaceSwitchStandIns'` 在修复前的事件序列是：

```text
A present
B switch: A dismiss → B present
A switch: B dismiss → A present
```

根因是 `TilingCoordinator.adoptPendingSpace()` 每次切换前无条件调用 `managed.discardAllProxies()`。这会销毁所有 Space 的替身并清掉布局记录，导致返回时下一趟布局只能重新创建窗口。该行为来自 ticket 01 当时的防跨 Space 方案，现由本 ticket supersede。

## 修复

- `adoptPendingSpace()` 不再销毁替身。
- 替身继续依赖 `OverflowProxyWindow.collectionBehavior = [.transient, .ignoresCycle]` 保持单 Space 亲和性。
- 窗口关闭或迁移出 Space 时，仍由成员对账的 `discardProxy` 路径销毁替身。

## 测试

- `Tests/SpoolOSTests/Coordinator/CoordinatorStandInTests.swift`
  - A→B→A 后只发生两次首次 `present`，任何切换都不产生 `dismiss`。
  - 切回 A 后，A 与 B 的替身身份都仍在 presenter 中。
  - 窗口已关闭时，Space 事件置脏后的成员对账仍会销毁遗留替身。

`swift test`：250 tests / 44 suites 全绿。

## 真机验收

尚未执行。需要在真实桌面上：

1. 在 Space A 让一个窗口降级为替身并确认替身可见。
2. 切到 Space B，替身不得出现在 B。
3. 切回 Space A，替身应随 Space 立即出现，不再先消失后重建。
4. 反复切换多次，确认替身不会出现在错误 Space，也不会累积重复窗口。

## Answer

根因：Space 切换无条件销毁全部替身，切回时只能重新创建。修复后替身按原 Space 保留并由系统随 Space 隐藏/显示，窗口关闭或迁移仍由成员对账清理。

真机验收：2026-11-14 在当前 macOS 桌面实际切换 Space，用户确认替身问题已解决。`swift test`：250 tests / 44 suites 全绿（当时基线；后续气泡测试使总数增至 252 / 45）。
