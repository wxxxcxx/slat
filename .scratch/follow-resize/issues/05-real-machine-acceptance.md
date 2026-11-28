# 05: 真机验收——平滑、无二次跳动、无闪烁、取消无痕

**需要构建：** 按真机回归框架登记并执行本特性的真机验收 case（仅 owner 显式要求时执行）：60 Hz 采样拖拽全程 CGWindow bounds，量化「平滑跟随」「无二次跳动」「无闪烁」「取消无痕」四项，证据落 `Evidence:` JSON。本票不改产品代码（probe / case 登记除外）。

Blocked by: 02, 03, 04

Requires: real machine（desktop-disruptive；按共享测试锁串行执行）

Status: ready-for-human

Type: task

## 验收标准（写死）

- [ ] 平滑跟随：拖拽全程替身 CGWindow bounds 序列逐 tick 跟随把手事件坐标，无 >1 tick 的滞后台阶。
- [ ] 真实窗口拖拽期零几何变化：全程 CGWindow frame 恒等于拖拽前值（0 次 WindowMoved/Resized 轨迹点）。
- [ ] 无二次跳动：MouseUp 后有界 settle 窗口内真实窗口 CGWindow frame 等于替身最后预览 rect（origin 1pt / size 2pt 容差），轨迹只有一段直达，无「旧→中间→目标」多段。
- [ ] 无闪烁：拖拽全程与撤离帧无全空白、无桌面裸露帧（ADR-0021 次序的真机表达）。
- [ ] 取消无痕：拖拽中触发 Space 切换后，原 Space 窗口 CGWindow frame 与拖拽前一致，无替身残留。
- [ ] 落位瞬时（票 08，待人工验收）：MouseUp 后无原生移动/缩放补间——真实窗口第一段可见轨迹即从屏外锚点直达最终 frame（resize 在屏外完成），无「旧尺寸在新位置」中间帧，无动画过渡（判据按 ADR-0040 票 08 增补节）。
- [ ] 落地失败无裸露（票 04，待人工验收）：应用拒绝 resize 时替身停留在预览 rect、桌面无裸露帧（ADR-0021：写入未确认前替身是唯一覆盖），诊断日志可查到 `window write refused` 与替身保留记录。
- [ ] 证据按 evidence 契约落盘（`dirty: false`、profile 非 PASS 时按 `待人工验收` 保持未勾选）。

## Answer

（执行后填写；本票在 owner 显式要求前保持未执行）

## Comments

- 2026-11-28 设计轮创建。平滑判据与容差来自 `.scratch/follow-resize/spec.md` 测试决策的真机验收节；执行须先确认无外部 daemon 占用 socket（已知约束）。
