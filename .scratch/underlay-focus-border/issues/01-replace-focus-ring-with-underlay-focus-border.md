Status: ready-for-agent
Blocked by: none
Requires: underlay-focus-border
Evidence: .scratch/underlay-focus-border/evidence-01.json

# 01 - Remove Flashing Focus Ring & Add Resident Underlay Focus Border

## 目标

按 `.scratch/underlay-focus-border/spec.md` 移除 Floating Overlay 闪烁焦点环，改为在 BelowNormal Underlay 上为当前聚焦的平铺窗口绘制常驻 2pt 柔和亮白细边，更新文档/ADR 与测试，通过全量 7 条确定性门禁。

## 范围

1. **新增 `BackdropState::Focused`（含同 Space 切换平移动画）**：
   - `crates/spool-domain/src/presentation/backdrop.rs`：新增 `Focused` 变体与默认 token（`2.0pt White @ 0.65`，极淡底托，无发光，路由到 Underlay band，含焦点切换过渡时长 token 如 `200ms`）。
   - `crates/spool-domain/src/backdrop/surfaces.rs`：`BackdropSurfaceKey` 新增 Space 级单例 `Focused`（确保同 Space 内切换平铺焦点时复用同一 Underlay `CALayer`），`BackdropCandidates` 新增 `focused: Option<LogicalWindowId>`，优先级低于 `Drag*` / `Maximized`。
   - `crates/spool-platform/src/underlay/`：同 Space 内 `Focused` 层已存在且目标 rect 变化时，使用 Core Animation ease-out 补间动画平滑移动/缩放边框到新窗口后面；首次出现直接就位不从 `(0,0)` 飞入。
   - `crates/spool-daemon/src/engine_host/standins/floating.rs`：`present_backdrop` 传入当前 Space 真实聚焦的平铺窗口（非 `view.focus_owner` 回退）；`focus/ring.rs` 在焦点变化时触发 `present_backdrop()`。
2. **移除闪烁 `FocusRing`**：
   - 清理 `presentation/focus_ring.rs`、`overlay/focus_ring.rs`、`engine_host/focus/ring.rs` 闪烁播放链路及 `default.toml` / `config.rs` 中的 `focusRing` 配置（确保旧配置含 `focusRing` 走未知键警告）。
   - 同步更新 `.scratch/rust-core-rewrite/test-ledger.toml`、`scripts/check-workspace`、`docs/adr/0038*` 与相关测试。
3. **验证与真机登记**：
   - 双向登记 `RM-UNDERLAY-FOCUS-001`（`待人工验收`），落盘 `evidence-01.json`，跑通全量 7 条确定性门禁。

## 验收标准

- [ ] 闪烁焦点环彻底移除，旧配置含 `focusRing` 仅警告不报错。
- [ ] Underlay 常驻为当前聚焦平铺窗绘制 2pt 柔和亮白细边（与最大化 4pt 强调色粗发光边明显区分），浮窗/非受管窗/无焦点隐藏，最大化/拖放态自动让位。
- [ ] 全量 7 条确定性门禁全绿，`RM-UNDERLAY-FOCUS-001` 双向登记完成。
