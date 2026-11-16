# 04 — 修复后台 cursor 与移动窗口导致的 delta 抖动

Status: resolved
Blocked by: —

Type: bug

## 症状

- 鼠标实际进入 Split Handle 后，屏幕上仍是 arrow；合成事件和在 Spool 进程内读 `NSCursor.currentCursor` 会误判为已修复。
- 拖动时把手乱跳，而不是稳定跟随鼠标。

## 根因

1. `.nonactivatingPanel` 属于后台应用时，macOS 默认不允许该应用更新真实系统 cursor。cursor rect 与 `NSCursor.set()` 只改变进程侧状态，屏幕仍可能是 arrow。
2. `mouseDragged` 使用 `event.locationInWindow` 计算增量。把手窗口同时被移动到新边界，下一次事件的 window-local 坐标包含窗口自身位移，和真实鼠标位移叠加，形成反馈抖动。

## 修复

- 通过 SkyLight 的 WindowServer 连接属性启用 `SetsCursorInBackground`，再配合 cursor rect、push/pop 和下一轮 main-loop 重设。
- 拖拽增量改为把手窗口坐标先转换成 AppKit screen 坐标，再用两个绝对屏幕点求差；窗口自身移动不参与 delta。
- 保留拖动期间只预览、mouse-up 一次落地 resize。

## 测试

- screen 坐标的 ratio delta 方向与数值。
- hover push / exit pop cursor 的注入式状态机。
- preview 零窗口写入、mouse-up 单次 interactive place/park 不回退。

## Answer

已修复。

- `SkyLightBridge` 通过 `CGSSetConnectionProperty(cid, cid, "SetsCursorInBackground", true)` 允许后台 Spool 更新真实系统 cursor；cursor rect、push/pop 与下一轮 main-loop 重设继续作为上层状态管理。
- `mouseDragged` 不再使用 `event.locationInWindow`。每一点先转换到 AppKit screen 坐标，再用两个绝对 screen 点计算 ratio delta；把手自身移动不再进入下一次 delta。

真机验证（最新二进制 PID 27881，进程 inode 与磁盘 inode 均为 `122109013`）：

- 指针进入把手后，带 cursor 的屏幕截图实际显示左右双箭头；不再只是进程内 `NSCursor.currentCursor` 的状态。
- 10 个拖动事件中把手产生 9 个不同位置，连续跟随。
- 拖动期间 TextEdit 窗口 frame 变化 `0`，mouse-up 后变化 `2`，符合“拖动只预览、结束一次 resize”。
- `swift test`：329 tests / 56 suites 全绿。
