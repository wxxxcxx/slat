# 03 — 拖拽过程只预览，结束后再 resize

Status: resolved
Blocked by: —

Type: bug

## 症状

即使没有逐事件 readback，连续对 Chrome 下发 resize 仍会让拖动明显不跟手。用户希望拖动期间完全不 resize 真实窗口，只在松开后执行一次。

## 决策

- `mouseDragged` 只更新容器树比例、Split Handle 和 Focus Backdrop 的几何预览。
- preview 阶段不得产生任何 managed window 的 place/park 写入。
- `mouseUp` 时保持 dragging gate 关闭，对把手所属 Space 执行一次交互式布局；完成后才开闸。
- 最终布局产生的自身 move/resize/on-screen 回声继续按现有规则过滤。

## 测试

- 连续 preview 后 writer 日志没有新增窗口写入。
- mouse-up 的最终落地只产生交互式 place/park，不进入普通 readback 路径。
- 现有 cursor、Space 隔离、proxy 与拖拽闸门测试不回退。

## Answer

已将 Split Handle 拖拽拆成两段：

1. **preview**：`mouseDragged` 只调用 `ContainerTree.adjustRatio`，随后更新 Split Handle 和 Focus Backdrop；没有任何 `WindowWriting` 调用，真实窗口保持原 frame。
2. **landing**：`mouseUp` 保持 dragging gate 关闭，先预热本次拖拽窗口的 AX element，再对所属 Space 调一次 `applyInteractiveLayout`。normal/centered 走两笔几何写入的 `interactivePlace`，proxy 走无读回的 `interactivePark`。落地完成后才开闸。

最终写入产生的自身 move/resize/on-screen 回声继续被过滤，避免触发普通完整布局与转圈。

自动化验证：`swift test` 为 327 tests / 56 suites 全绿。回归测试连续执行两次 preview，确认 writer 写入数不变；随后调用 landing，确认只出现交互式 place/park。
