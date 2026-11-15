# 01 — 把手使用药丸条边界并归属各自 Space

Status: resolved
Blocked by: —

Type: task

## 目标

分割把手不再占用 Gap 作为交互窗口，而是以始终可见的药丸条本身作为 visual/hit bounds；每个 Space、每个相邻兄弟边界各自拥有独立把手窗口。

## 背景

见 `.scratch/split-handle-bounds/spec.md`。现有 `SplitHandleOverlay` 的窗口 frame 是整个 Gap，pill 只是其中透明的子视图；`SplitHandles` 又以 split ID 为键，导致多个相邻 Gap 相互覆盖，并使用跨所有 Space 的窗口集合行为。

## 修复

- 抽出纯把手几何：4pt 厚、最长 48pt 且为边界长度的 40%，中心落在 Gap 中点。
- overlay 窗口 frame 直接等于药丸条 bounds，tracking area 与 hit area 相同。
- pill 默认约 45% 不透明；hover 与拖拽为 100%；hover 即设置方向 cursor。
- 把手键改为 `(SpaceID, splitNodeID, leftChildIndex)`。
- 每个可见 Space 用自身树和 layouts 更新；不可见 Space 的窗口隐藏并保留复用。
- root 为 nil 时清理该 Space 的 handle，而不是提前返回。
- 拖动回调携带 `SpaceID`，确保副屏 Space 调整自己的树。
- 窗口使用 `.transient` / `.ignoresCycle`，不得使用 `.canJoinAllSpaces`。

## 测试

- 几何：Gap 0 / 12、水平 / 垂直、4pt 厚度、48pt 和 40% 上限。
- 窗口：single-Space collection behavior；window frame 等于 handle bounds；默认 alpha 与 hover/drag alpha。
- 生命周期：三子 split 产生两个把手；不同 Space 各自计数；不可见 Space 保留复用但隐藏；root 清空删除对应把手。

## 真机验收

1. 默认 Gap 下药丸条常驻可见，Gap 内药丸以外区域不触发 resize cursor。
2. `gap = 0` 时药丸条覆盖窗口交界处，hover 光标和拖动正常。
3. 水平、垂直、三子 split 的每个边界都有把手。
4. 多显示器同时显示两个 Space 时各自把手正确；来回切 Space 无残留或错位。

## Answer

已实现。把手窗口现在直接等于药丸条 bounds，不再以整个 Gap 作为不可见热区；键改为 `(SpaceID, splitNodeID, leftChildIndex)`，同一 split 的每个相邻边界、每个 Space 都独立维护窗口。不可见 Space 的窗口会隐藏但保留复用，可见 Space 的树清空时会删除对应窗口。拖动回调携带 `SpaceID`，因此副屏 Space 调整的是自己的树。

自动化验证：`swift test` 为 322 tests / 56 suites 全绿。新增覆盖 Gap 0 / 12、水平 / 垂直几何、4pt 厚度与 40% / 48pt 上限、常驻与 hover alpha、方向 cursor、window frame 等于 visual/hit bounds、三子 split 多把手、Space 隔离复用、空树清理和 reuse 时的方向更新。

真机验证：最新 daemon 下通过 WindowServer 读到把手窗口实际尺寸只有 `4×48` 与 `48×4`；两块可见显示器各自的把手位置独立。合成指针进入把手后，截图像素确认药丸条从 idle alpha 提亮到 hover alpha。当前用户配置是默认 `gap = 12`，且配置中另有旧的无效 `retile` action，因此没有擅自改配置验证 `gap = 0`；零 Gap 由几何单测覆盖。实际按压拖动与 `gap = 0` 可留待下一次交互回归。

## Comments

- 2026-11-15：最新构建已通过 `spool quit` 正常复原旧窗口后重启，daemon 保持运行，便于用户直接检查常驻把手。
