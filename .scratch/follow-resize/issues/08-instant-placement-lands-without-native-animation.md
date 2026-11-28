# 08: 落位瞬时——屏蔽原生动画 + 尺寸先行 + 单次放置

**需要构建：** owner 裁决的落位行为：MouseUp 真实窗口落位后原生移动/缩放动画不再播放，窗口立即以新 frame 出现。三条硬要求：(1) 屏蔽原生动画——用仓库已知手法（窗口在屏外时原生动画不播）改造落位写入路径；(2) 尺寸先行——先改尺寸、再放回位置，不出现「先挪位置、还是旧尺寸」的中间态；(3) 单次放置——与票 07 离屏停放天然契合：屏外改好尺寸 → 放回目标位置。本票不实现 #109 的完整「屏外瞬时 + 屏内保留」语义；隐藏原语选型沿用票 07（ADR-0040 增补）。

Blocked by: none（票 01/02/03/06/07 已在 main）

Requires: none（本票验收只含确定性测试；真机项并入票 05 统一执行）

Status: resolved（2026-11-28 实现轮完成；真机项见 05）

Type: task

## Answer

### 根因

单次 place 写不够的原因：票 07 的 MouseDown 停放是 raw 写（`cover_split_handle_drag_windows`，`crates/spool-daemon/src/engine_host/interaction.rs:775`），不进 `LayoutMemory`；被停放窗口的记忆 frame 仍是拖拽前屏内 rect。落地走 `apply_interactive_layout` → `write_effect`（`crates/spool-domain/src/layout.rs:819-827`），`OnScreenTransitionPolicy`（`layout.rs:75-88`）按**记忆端点**判动画意图——两端都在屏内 → `Animated`（`window_frame_animation` 默认开，`config.rs:242`）→ `place_interactive_animated` → 绕过 enhanced-UI 无动画守卫，应用对从屏外锚点飞回的写入播放原生动画。

### 手法与实现

两段式写入（ADR-0040 票 08 增补节）：

1. **屏外改尺寸**：一次 park 写到 `calculate_offscreen_rect(新尺寸, visible_frame, offscreen_corner)`——窗口仍在屏外，写不可能产生可见动画；
2. **单次放置**：一次 instant place 写携带最终 frame 带回目标位置——唯一可见的一步，可见状态第一帧几何即终值。

实现是落位调用的 writer 包装，不动 domain 与 `WindowWriting` trait：

- `crates/spool-daemon/src/engine_host.rs`：新增 `ParkedLandingWriter`——拦截本手势停放窗口（`SplitHandleDragCover.parked_from.is_some()`）的 place 族写（`place` / `place_animated` / `place_interactive` / `place_interactive_animated`，一律改走两段式 instant）；其余窗口与 park 族写原样透传。resize 腿被拒 → 放置不执行 → 覆盖保留 → 经既有 `window write refused` 诊断路径可见（工程规则 5），由后续 reconcile 收敛。
- `apply_interactive_layout`（engine_host）收集手势停放窗口集合传入 `apply_interactive_layout_for`；slot-drag 提交与 reflow 路径传空集（透传，行为不变）。
- 生产语义：`SystemWindowWriter` 不 override `park`/`park_interactive`，两腿都收敛到同一个 enhanced-UI 守卫的 instant 协议（`place_interactive_frame(animated=false)`）；包装只改变调用序列与意图路由，不新增写原语。
- 恢复路径（`restore_parked_window`，skipped-at-target 与取消）不改：它写回拖拽前 rect（纯位置变化），走既有 instant 守卫写，且票 07 验收已覆盖。

### 测试（daemon 582 → 583，+1 新增；2 个既有测试基线更新，无删除改名）

- 新增 `a_refused_offscreen_resize_leg_skips_the_placement_and_keeps_the_cover`：resize 腿被拒 → 落位零记录写（放置未执行）、诊断带 window 字段、覆盖保留、同胞两腿正常落地。
- `split_handle_drag_follows_through_standins_without_writing_until_the_landing`：落地计数 2 → 4（每窗口两腿），新增序列断言——每窗口恰两次写、第一腿 = 屏外锚点 + 终值尺寸（`calculate_offscreen_rect` 等值断言）、第二腿 = 最后预览 rect（可见第一帧几何 = 终值）。
- `a_clamped_drag_previews_the_rect_the_landing_writes`：落位写计数 1 → 2（两腿），钳制 rect 断言改为落在第二腿。
- 票 02/03/07 的其余断言全部保留（tick 零写、先写后撤、取消恢复、预览 rect == 落地 rect、钳制、把手同步）；test-ledger.toml 无改名/删除，不需要更新。

## 验收标准（写死）

- [x] 落位写入序列：屏外改尺寸 → 单次放置到目标位置 → 恢复可见；顺序断言从 writer 端口收到的调用序列断言（每窗口两腿、resize 先于 place、place frame == 最后预览 rect）。
- [x] 落位后无「旧尺寸在新位置」的中间态（resize 腿携带终值尺寸 + 屏外锚点等值断言；可见状态下第一次几何 = 终值）。
- [x] 恢复可见与撤替身的顺序不回归票 07（先写后撤）；钳制（票 03）、把手同步（票 06）、取消路径不回归（全量 daemon suite 583 绿）。
- [x] resize 腿被拒：放置不执行、覆盖保留、诊断可见（Error 级 window/reason 字段），不静默、不报成成功。
- [ ] 真机项（登记 `待人工验收`，并入票 05 统一执行，判据按 ADR-0040 增补修订后执行）：落位无原生动画（松手后窗口无移动/缩放补间，立即以新 frame 出现）。

## Comments

- 2026-11-28 owner 裁决创建（落位瞬时三要求）。与 #109 的边界保持：只做落位这一步的动画屏蔽，不进入 `TransitionPolicy` / `WindowWriting` 意图管线，不实现屏内动画保留。
- 2026-11-28 实现轮解决。w-implement 技能 playbook 在本 worktree 不可达（`.apm/` 目录不存在，全盘检索无果，票 07 先例），按仓库票务流程实现并自审。
