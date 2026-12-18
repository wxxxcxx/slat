# Retain Resident Stand-In When Real Window Write Is Clamped (`Item 209`)

## 1. 背景与根因

当窗口（如 Telegram，最小尺寸 `380×584`）被应用自身 clamp（拒落目标 slot 坐标）时，`spool` 的 `PlaceRealWindow` 写入在 AX 层返回成功，触发 `finish_effect`（`crates/spool-domain/src/layout/effect.rs`）立即对替身执行 `dismiss_with_fade`（标记 hidden 并在 500ms 后 `orderOut`），但 `LayoutMemory.last_applied` 仍保留为 `SnapshotProxy`。结果导致窗口还停留在 Space 1 时替身已被悄悄撤掉，切走再切回 Space 1 时先出现空白、直到 ~30ms 后由 `recover_missing_visible_standins` 兜底重建才延迟显现。

## 2. 修复规格

1. **Clamped 保护（不误撤常驻替身）**：
   - 在 `layout/effect.rs`（`finish_effect`）与 `LayoutMemory` 写入结果处理中，区分真实窗口确实落位与 `application-clamped` / 未实际满足槽位的情况；
   - 当真实窗口被应用 clamp 拒落、状态仍应保持 `SnapshotProxy` 时，**禁止**调用 `dismiss_with_fade` / `dismiss` 撤掉常驻替身，确保常驻替身始终留在原 Space（单 Space 可见），切回 Space 1 时由 macOS 原生直接滑入显现，不再先空后弹。
2. **可观测性补齐**：
   - 在 `last_applied` 从 `PlaceRealWindow` 回退/保留为 `SnapshotProxy` 的路径补一条有界 `Notice` 诊断，避免静默状态翻转。
3. **验证策略**：
   - 新增确定性回归测试：模拟最小尺寸窗口被 clamp 时 `finish_effect` 保留常驻替身（`presented_standins` 不变、不触发 `dismiss_with_fade`），且真窗正常落位时仍照常 `dismiss_with_fade`。
   - 全量 7 条确定性门禁通过，双向登记真机项 `RM-STANDIN-CLAMP-RETAIN-001`（`待人工验收`）。
