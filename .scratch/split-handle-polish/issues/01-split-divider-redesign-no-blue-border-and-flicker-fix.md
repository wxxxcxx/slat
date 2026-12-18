Status: ready-for-agent
Blocked by: none
Requires: split-handle-polish
Evidence: .scratch/split-handle-polish/evidence-01.json

# 01 - Split Divider Redesign, Remove Press Blue Border & Fix Mid-Drag Flicker

## 目标

按 `.scratch/split-handle-polish/spec.md` 完成分隔线方案 1 重设计（两端渐隐导轨线 + 居中胶囊握把）、移除按压分隔线时的全窗口蓝框、修复拖动停顿（松手前）替身闪烁问题，通过全量 7 条确定性门禁。

## 范围

1. `crates/spool-domain/src/presentation/interaction.rs` & `crates/spool-platform/src/overlay/{divider,split}.rs`：实现两端渐隐导轨线（`CAGradientLayer`）+ 居中胶囊握把的 `Hover` / `Dragging` 样式。
2. `crates/spool-daemon/src/engine_host/standins/floating.rs` & `crates/spool-domain/src/presentation/backdrop.rs`：按下/拖动分隔线时不再绘制 `SplitResize` 蓝色边框，同步更新 `split_handle_drag.rs` 测试。
3. `crates/spool-daemon/src/engine_host/interaction/split.rs`、`transition/host.rs`、`standin_host/{presenter,engine}.rs`：
   - split follow 更新替身帧时同步维护最新 rect，避免 `Ready` 用过期 `original_rect` 拉回替身；
   - 拖动全程保持 `transition_resize_parking_suppressed`，阻止 `ResizeRequest` 提前写真实窗口；
   - 新增确定性回归测试覆盖拖动停顿期间的 `Ready` 与 `ResizeRequest`。
4. 双向登记真机项 `RM-SPLIT-HANDLE-001`（`待人工验收`），落盘 `evidence-01.json`，跑通全量 7 条确定性门禁。

## 验收标准

- [ ] 分隔线渲染为「两端渐隐导轨线 + 居中胶囊握把」（Hover 1pt 浅亮 / Dragging 2pt 强调色带微光）。
- [ ] 按下/拖动分隔线时不出现全窗口蓝色边框。
- [ ] 拖动停顿（未松手）期间异步 `Ready` / `ResizeRequest` 不拉回替身、不提前写真实窗口，松手才还原。
- [ ] 全量 7 条确定性门禁全绿，`RM-SPLIT-HANDLE-001` 双向登记完成。
