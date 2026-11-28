# 04: 失败路径与失败可见

**需要构建：** 跟随机制在各失败面下行为确定且可见：落地写入被拒 / 未确认时替身保留于预览 rect 不撤离（ADR-0021：写入未确认前替身是唯一覆盖），后续 reconcile 或 Manual Reconcile 收敛；替身 Space 意外错位走既有销毁重建兜底；所有失败路径记诊断（失败不静默、不报成成功）。用户视角：即使某窗口拒绝 resize，桌面也不会出现裸露或错位，且诊断里能查到原因。

Blocked by: 02（拖拽跟随最小闭环）

Requires: none

Status: resolved（2026-11-28 实现轮完成；真机项见 05）

Type: task

## 验收标准（写死）

- [x] 落地写入被拒 / 未确认的窗口：替身保留于预览 rect，确定性测试断言无撤离调用、有诊断记录。
  - `a_refused_landing_write_keeps_the_drag_cover_for_reconcile`：拒绝落地写入后 `presented_windows` 只剩被拒窗口、`dismiss:1` 零次、`window write refused` Error 与 `split handle drag covers retained until reconcile converges` Notice 均在诊断中。票 07/08 已覆盖 refused park / refused restore / refused offscreen resize leg 三个变体（各保留替身并记 Error 诊断）。
- [x] 失败窗口由后续 reconcile 收敛：确定性测试断言收敟能力存在（不影响既有 reconcile 语义）。
  - `a_refused_landing_write_converges_on_the_next_reconcile`：解除拒绝后一次 Manual Reconcile（普通 `apply_layout` 路径，无拖拽专用重试机制）重试一次 place 写入、写入 rect 等于替身保留 rect，随后 `dismiss:1`。
- [x] 手势中替身 Space 错位（异常路径）：走既有销毁重建路径，本特性不新增第二套机制。
  - `a_retained_drag_cover_walks_the_existing_space_mismatch_path`：把替身平台窗口挪到其他 Space 后，保留的拖拽替身被既有 `StandInSpaceReconciler` 以相同 mismatch 诊断销毁并按 ADR-0024 重建；reconcile 期间无任何 `split handle drag` 专属诊断通道。
- [x] 所有失败路径产生诊断（engine / standin-space category），无静默 return（工程规则 5）。
  - MouseDown park 被拒、cancel/skip 恢复写被拒：Error 诊断（票 07）；落地写入被拒：域层 `window write refused` Error（既有）+ 本次新增的保留替身 Notice（`withdraw_split_handle_drag_standins_after_landing` 尾部），覆盖此前静默的「窗口中途离树」「无落地决策」分支；替身 Space 错位走 standin-space category 既有诊断。
- [ ] 真机项（登记 `待人工验收`，不在本票执行）：落地失败时桌面无裸露、替身停留在预览位置——见 05。
  - 已登记进票 05 验收项「落地失败无裸露（票 04，待人工验收）」，保持未勾选。

## Answer

失败语义在票 07/08 的代码里已基本就位（先覆盖后撤离、拒写保留、两段式落位拒写即停）；本票补齐了「可见性」缺口与确定性证据：

1. **保留替身的显式诊断**（`engine_host/interaction.rs` `withdraw_split_handle_drag_standins_after_landing`）：落地结束时仍被呈现的替身（写入被拒、窗口中途离树、无落地决策三类）统一记一条 Notice（`split handle drag covers retained until reconcile converges`）——其中「窗口中途离树」此前完全静默，违反工程规则 5。写入被拒本身仍由域层 `window write refused` Error 承载，Notice 只声明替身状态。
2. **测试**：扩展 `a_refused_landing_write_keeps_the_drag_cover_for_reconcile`（断言零撤离调用 + 保留诊断）；新增 `a_refused_landing_write_converges_on_the_next_reconcile`（普通 reconcile 收敛、无二次跳动 rect 一致、成功后才撤）与 `a_retained_drag_cover_walks_the_existing_space_mismatch_path`（ADR-0024 销毁重建兜底、无第二套机制）。`spool-testkit::ScriptedWindowWriter` 增加 `clear_rejection()` 供收敛测试解除拒写。

未改动的语义（不回归票 07/08）：MouseDown 先覆盖后停车、落地先写后撤、两段式落位拒写即停、取消先恢复后撤离——全部既有测试原样通过（spool-daemon 585、spool-domain 324、spool-testkit 2）。真机项登记票 05，待人工验收。

## Comments

- 2026-11-28 设计轮创建。依据 `.scratch/follow-resize/spec.md` 失败路径节与 ADR-0040 后果节。
