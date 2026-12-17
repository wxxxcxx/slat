# Ticket 04: 拖动分隔线接入替身实时跟手 + 更新 ADR

- Status: ready-for-human
- Blocked by: 03-unify-discrete-animations-to-standin
- Requires: none (real-machine verification marked 待人工验收)
- Evidence: none

## 目标

将鼠标拖动分隔线（Split Handle Drag）纳入统一的替身承载模型：拖动开始时上替身并停车、拖动期间仅通过替身实时跟手缩放、松手后按目标槽位是否放得下统一 `Unpark` 还原或转 `Resident` 常驻替身；同时新增 ADR 取代 ADR-0046 的真实窗口逐帧 AX 方案并完成全仓门禁验证。

## 范围

1. **拖动分隔线全流程替身化（`engine_host/interaction/split.rs` & `drag.rs`）**：
   - **拖动开始（`begin_split_handle_drag`）**：
     - 若当前有进行中的替身动画，保持真实窗口留在停车位，将替身停在当前位置接管；
     - 对当前 Space 受影响的平铺真实窗口（原本非 `Resident` 替身者），先以 `StandInMode::Transition` 盖在原位并请求清晰截图，再执行 `Park`（关 EUI 瞬移停车）；原本已是 `Resident` 替身者跳过停车、保持 `Resident` 样式。
   - **拖动中（`update_pointer_drag`）**：
     - 更新 `SlotProfile` 比例并计算各窗口目标槽位矩形；
     - 直接调用 `standins.set_stand_in_frame(logical_id, target_rect)` 实时跟手缩放替身（AppKit `setFrame_display`，零 AX 写入、零 EUI 操作）。
   - **拖动结束 / 取消（`end_split_handle_drag` / cancel）**：
     - 按最终槽位几何与窗口最小/最大尺寸约束判定每个窗口：
       - 放得下真实窗口 → `Unpark`（关 EUI 单次瞬移还原到位）后 `dismiss`（仅 hide）替身；
       - 放不下真实窗口 → 切换/保持 `StandInMode::Resident` 常驻替身，不还原真实窗口。
     - 取消拖动时同样按取消前恢复的比例执行上述落地逻辑，不残留孤立停车窗口。
2. **ADR 更新（`docs/adr/`）**：
   - 新增 ADR（编号顺延至 `0047-eui-park-unpark-only-and-standin-animations.md`）记录本次架构决策（仅停车/还原关闭 EUI + 全替身承载动画与拖动 + `Transition`/`Resident` 视觉分离 + 截屏失败无图占位），并在 `0046-layout-transitions-are-frame-animated-by-the-engine.md` 顶部标注已被新 ADR 取代（Superseded by ADR-0047）。
3. **确定性单测**：
   - 拖动分隔线开始 → 真实窗上 `Transition` 替身并 `Park`，原 `Resident` 窗不重复停车；
   - 拖动中每步更新 → 仅调用替身 `set_stand_in_frame`，零真实窗口 AX 写、零 EUI 抑制；
   - 拖动结束 → 放得下的窗口 `Unpark` 还原到位并隐藏替身，放不下的窗口转为 `Resident` 不还原；
   - 拖动取消 → 恢复原比例并正确还原/保持替身，无停车残留。

## 不做

- 不修改 `.scratch/standin-animations/spec.md` 与 `spool-ipc`。
- 不运行真机测试（真机项标 `待人工验收`）。

## 验收标准

- [x] 拖动分隔线完整实现「开始上替身停车 → 拖动中替身实时跟手 → 松手/取消按需还原或转常驻替身」，拖动期间零 AX 写、零 EUI 操作。
- [x] ADR-0047 已落盘，ADR-0046 已标 Superseded，文档契约检查通过。
- [x] 上述 4 类拖动分隔线确定性单测全部通过。
- [x] `cargo fmt --check`、`cargo test --workspace`、`./scripts/check`、`./scripts/check-workspace`、`./scripts/check-file-policy` 全绿。
- [ ] 真机验证（拖动分隔线跟手观感、EUI 仅停车/还原、截屏失败无图占位）：待人工验收。
