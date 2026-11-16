# 05 — 交互落地中的停车必须保留无动画保护

Status: resolved
Blocked by: —

Type: bug

## 症状

拖动分割把手把窗口压入 proxy 后，真实窗口移到屏外停车位时仍能看到动画。

## 根因

`LayoutApplier` 的交互分支调用了 `parkDuringInteractiveResize`。该快速路径直接写 AX position/size，绕过了 `AXEnhancedUIScope`，因此没有临时关闭会触发动画的 enhanced UI。普通 resize 可以牺牲读回换实时性，但停车是 mouse-up 后的一次动作，必须优先保证无动画。

## 修复

- interactive `.normal` / `.centered` 继续使用 `placeDuringInteractiveResize`。
- interactive `.blurSnapshotProxy` / `.iconOnlyProxy` 改回普通 `park`，由 `AXEnhancedUIScope` 包住停车与 readback。
- 删除不再需要的 `parkDuringInteractiveResize` 协议面。

## 测试

- 交互式 proxy 停车必须记录普通 `park`，不能出现快速停车写入。
- 普通交互 place 仍无 readback。
- 全量 `swift test` 不回退。

## Answer

已修复代码路径：interactive layout 中的 `.blurSnapshotProxy` / `.iconOnlyProxy` 现在直接调用普通 `writer.park`，不再走无 enhanced-UI 保护的交互快写。`AXEnhancedUIScope` 会在整段停车、readback 与 fallback 期间关闭目标应用的 enhanced UI，完成后恢复原值。

`parkDuringInteractiveResize` 已从 `WindowWriting` 删除。正常窗口仍使用快速 `interactivePlace`；只有进入 proxy 的停车重新走无动画的 settled path。

自动化验证：`swift test` 329 tests / 56 suites 全绿；交互 proxy 测试现在明确断言目标窗口记录普通 `.park`。

人工确认：停车方向已经不再出现原问题；随后发现反方向的 proxy → normal 恢复仍有动画，由 06 号票继续修复。
