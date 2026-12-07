# 01: Monocle 目标几何按尺寸上限居中；替身状态的目标进入时先还原真实窗口

**需要构建：** ① 有最大尺寸限制的窗口（如「系统设置」）进入 Monocle 时，在 `visibleFrame` 内**居中**显示，尺寸取 limits 允许的最大（而不是铺满后又被应用钳回、停在左上角）；② 焦点窗口当前**处于替身呈现状态**（真实窗口已 park）时，进入 Monocle **必须先把真实窗口还原并撤掉替身**，然后才放大。

**阻塞于：** 无

**状态：** ready-for-agent

**依据：** owner 2026-12-07 真机报告；ADR-0023 2026-12-06 两条 Amendment（Monocle 目标规则、`maximize` 目标铺满 `visibleFrame`）；ADR-0044（替身/端点换身份）

## 事实（已核实）

- 进入路径：`crates/spool-daemon/src/engine_host/maximize/lifecycle.rs:36` `apply_maximize_layout_for`、`:46` `apply_maximize_layout_in_space`、`:76` `finish_transient_maximize_pass`、`:123` `settle_pending_maximize_standins`。
- 目标状态记录里**已有**这两个事实：`MaximizeState { target_was_parked, target_was_proxy, target_return_state, .. }`（`crates/spool-domain/src/known_spaces/types.rs:97-106`，写入点 `known_spaces/state.rs:235-256`）——说明引擎知道目标「进入前是不是被 park / 被 proxy 呈现」，但进入时没有据此还原。
- 尺寸上限：`WindowReading::size_limits(window_id) -> Result<WindowLimits, ReadError>`（`crates/spool-domain/src/ports/read.rs:230`）；布局侧已有同款读取（`layout/settled/preview.rs:183`）。
- 居中工具已存在：`spool_domain::centered(size, bounds) -> Rect`（`crates/spool-domain/src/restore/geometry.rs:7`）。
- 目标矩形现状：取显示器 `visible_frame`（`maximized_border_rect`/ring 内缩，ADR-0038 §6）。

## 设计（已定）

1. **受限目标的几何**：进入时读一次 `size_limits(target)`：
   - 若 limits 允许铺满 `visibleFrame` → 保持现状（铺满，ring 内缩）；
   - 若不允许 → 目标尺寸 = `min(visibleFrame.size, limits.max)`（按轴分别取），位置 = `centered(target_size, visible_frame)`；
   - limits 读不到 → 按现状铺满（fail-open 到既有行为），并出一次有界诊断（不要静默改变行为）。
2. **替身状态的目标**：进入时若 `target_was_proxy || target_was_parked`，先按既有 park/cover 还原路径把该窗口还原到可见位置（撤替身、结束 park），**再**做放大布局；退出时仍按 `MaximizeState` 记录的 layer/return frame 回位。还原失败（写被拒）→ 直接落位放大并出诊断（沿用三类降级）。
3. **不改变**：Monocle 的其它目标规则（先分类再分层）、交接只写 A 与 B、退出路径、`maximized` ring 几何。

## 验收标准

- [ ] 受限目标：limits 不允许铺满时，目标矩形 = `centered(min(visible, max), visible_frame)`；确定性测试用假 limits（例如 max 800×600 于 1920×1080）断言尺寸与坐标
- [ ] 不受限目标：行为与现状逐字段一致（回归测试）
- [ ] limits 读不到：铺满 + 一条有界诊断（不改变行为）
- [ ] 替身态目标：进入前 `target_was_proxy`/`target_was_parked` 为真时，进入那一趟里真实窗口被还原、替身被撤；测试断言「进入后替身不再覆盖该窗口、目标矩形是放大后的矩形」
- [ ] 还原失败路径：落位放大 + 诊断，不静默
- [ ] `cargo test -p spool-domain -p spool-daemon -p spool-platform`、`./scripts/check` 全绿；不改 Monocle 的目标规则与退出路径
- [ ] 真机项登记为 `待人工验收`：系统设置进入 Monocle 居中显示；替身状态的设置窗口进入 Monocle 后真实窗口回来并放大
