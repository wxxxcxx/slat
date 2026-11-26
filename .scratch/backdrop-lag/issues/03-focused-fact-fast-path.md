# 03: 焦点采纳走后台焦点事实快路径

**需要构建：** 系统焦点变化（应用激活、点击）导致的 Focus Owner 采纳不再等待下一份全量窗口快照；AX 的 focused-window 变化通知在后台刷新 focused-window 事实，该事实优先用于焦点采纳与 backdrop，同时仍入队一次正常的布局对账。

Status: resolved

**Blocked by:** 02

**Requires:** none

- [x] `ApplicationActivated` 且快照 pending / invalidated 时，焦点采纳立即读取后台 focused 事实并更新 Focus Owner。
- [x] 同一 tick 内 backdrop 发布新 Focus Owner 的树几何；不要求全量 reconcile 完成。
- [x] AX focused-window 变化通知只刷新 focused 事实，排入后台，不触发一次全量快照。
- [x] 全量快照恢复后仍执行一次布局对账，不丢失 Space／窗口成员变化。
- [x] focused 事实不可读时退回等待快照，不错误切换 Focus Owner。
- [x] Maximize 期间新的临时焦点窗口不抢走 Maximize 目标的 Focus Owner。
- [x] deterministic 单测通过。
- [ ] 真机焦点切换与视觉观感：待人工验收。

## Answer

`AXFocusedWindowChanged` 作为 best-effort 通知注册在后台观察线程：注册失败不影响窗口观察；收到通知时只调用 `refresh_focused_if_initialized` 刷新 focused 事实，不 invalidate、不触发全量快照。`SnapshotCacheState` 保留最近 focused 事实（含窗口、AX facts、hidden），invalidate 或读取失败都保留上一次可用事实。

`on_tick` 在 `prepare_window_snapshot()` 失败（pending / invalidated）时先调用 `adopt_focus_from_background_fact()`：按后台 focused 事实采纳 Focus Owner、同一 tick 发布新树几何，然后 `requeue_for_tick` 保留 dirty mark，快照恢复后仍跑一次完整 reconcile。该快路径与慢路径对齐：尊重 Maximize 目标、浮动窗口采纳后 `raise_floating_windows()`、采纳成功清 `suppressed_system_focus`，而被拒绝激活且指针未动的 suppressed 焦点不会被重新抢回。事实不可读时直接返回，不改 Focus Owner。

新增 daemon 测试 `system_activation_adopts_background_focus_while_snapshot_is_pending`、`system_activation_without_a_background_focus_fact_keeps_the_previous_owner`、`system_activation_fast_path_still_requeues_the_full_reconcile`、`background_focus_adoption_respects_maximize_target`、`background_focus_adoption_follows_a_changed_focused_window`、`background_focus_adoption_raises_the_floating_layer_like_the_slow_path`、`background_focus_adoption_ignores_suppressed_system_focus_until_the_pointer_moves` 与 `background_focus_adoption_clears_suppression_when_a_new_focus_wins`；`window_snapshot` 覆盖 focused 事实刷新、失败保留与失效保留。真机焦点切换与视觉观感未执行，保持 `待人工验收`。
