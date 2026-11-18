# 06 — 从 proxy 恢复真实窗口也必须无动画

Status: resolved
Blocked by: —

Evidence: .scratch/split-handle-bounds/evidence.json
Requires: macos-27, accessibility, skylight

Type: bug

## 症状

停车动画修好后，把容器重新拉大、窗口从屏外恢复时仍然有移动动画。

## 根因

交互布局中的 `.normal` / `.centered` 无条件使用 `placeDuringInteractiveResize`。该路径不进入 `AXEnhancedUIScope`，因此“上一效果是 parked proxy，当前效果是 real window”的回场写入也绕过了无动画保护。

## 验收

- [x] normal → proxy 使用普通 `park`。
- [x] proxy → normal 使用普通 `place`，不记录 `interactivePlace`。
- [x] `swift test` 全绿。
- [x] 人工确认 proxy → normal 没有回场动画。

## 修复

- 交互布局检查该窗口上一次 `LayoutEffect`。
- 若上一次效果 `parksRealWindow == true`，本次即使恢复为 normal/centered，也必须使用普通 `place`，经过 enhanced-UI 无动画保护和 readback。
- 快速 `interactivePlace` 只允许用于真实窗口之间的连续比例落地。

## 测试

- normal → proxy 使用普通 `park`。
- proxy → normal 使用普通 `place`，不能记录 `interactivePlace`。
- 全量 `swift test` 不回退。

## Answer

已修复：交互布局在写 normal/centered 前检查 `lastAppliedEffect`。若上一效果是 parked proxy，则本次恢复即使发生在交互落地阶段，也强制使用普通 `place`，由 `AXEnhancedUserInterface` 关闭动画并完成 readback；只有真实窗口之间的连续 resize 才允许 `interactivePlace`。

回归测试覆盖 normal → proxy → normal 完整往返：去程使用普通 `park`，回程使用普通 `place`，目标窗口不允许记录 `interactivePlace`。`swift test`：329 tests / 56 suites 全绿。

人工确认：把窗口压入 proxy 后再拖回真实窗口，stand-in 直接替换为最终 frame 的真实窗口，没有滑动或横向拉伸动画。结果：PASS。
