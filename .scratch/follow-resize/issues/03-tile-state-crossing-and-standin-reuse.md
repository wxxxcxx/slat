# 03: 三态跨越跟随与既有替身复用

**需要构建：** 拖拽把容器压过窗口最小/最大约束时，跟随行为与三态切换一致：跨入 Snapshot Proxy 预览的容器替身照常跟随新 rect（真实窗口仍不动）；拖拽前已是 Snapshot Proxy 的容器复用既有替身（不重建、不销毁），逐 tick 更新 rect；松手落地跨出 proxy 的容器先写真实窗口再撤替身，仍留在 proxy 的容器替身落到新 rect 并恢复常态刷新。用户视角：拖小到极限出现的是截图替身而非压扁的窗口，拖回来松手直接看到真实窗口。

Blocked by: 02（拖拽跟随最小闭环）

Requires: none

Status: resolved（2026-11-28 实现轮完成，提交 b94c2a4c；真机项见 05）

Type: task

## 验收标准（写死）

- [x] 预览跨入 / 跨出 Snapshot Proxy 的 tick 与落地行为一致（同一预览遍历三态判断），确定性测试覆盖双向跨越。
  - 跨出：daemon `a_preexisting_proxy_standin_follows_the_drag_out_and_lands_back_as_a_real_window`（tick 呈现 == 预览 place frame == 落地写入 frame）+ 领域 `preview_traversal_matches_the_landing_when_a_window_crosses_out_of_a_proxy`；跨入：daemon `a_drag_tick_crossing_into_a_proxy_previews_the_proxy_the_landing_parks`（末 tick proxy_rect == 落地 present rect、park 目标 == 预览 offscreen rect）+ 领域票 01 既有 `…crosses_into_a_proxy`。
- [x] 拖拽前已存在的 Snapshot Proxy 替身被复用：手势期间无销毁重建（ADR-0024 场景不新增）、无重复呈现，rect 随 tick 更新。
  - 同 `a_preexisting…` 测试：MouseDown 后 presentations 仅 +1（复用不重复呈现）、全程无 `dismiss:1`、每 tick 呈现预览 rect；既有票 02 合成替身复用测试继续通过。
- [x] 拖拽前为替身、落地后回到 Normal / Centered 的窗口：先写真实 frame，成功后撤离替身；写入被拒时替身保留（与 04 的失败路径一致）。
  - 恢复：同 `a_preexisting…` 落地段（place == 预览 rect，cover 撤离）+ 领域 `preview_traversal_matches_the_landing_when_a_window_crosses_out_of_a_proxy`（事件序列 write→standin:dismiss 定序）；拒写：daemon `a_refused_restore_keeps_the_preexisting_proxy_cover` + 领域 `a_refused_restore_write_leaves_the_proxy_standin_covering`（拒写不撤替身、记忆效果保留待收敛）。
- [x] 最小容器尺寸钳制（`min_container_size`）在预览遍历中与落地一致，替身不出现非法尺寸。
  - 恢复钳制（coordinator 裁决 A，见 Comments）：daemon `a_clamped_drag_previews_the_rect_the_landing_writes`（饱和钳制下替身 rect 冻结在 floor、落地写出同一 rect、unconstrained 窗口真实 frame 亦合法）+ 领域 `a_drag_delta_clamps_at_the_container_floor` / `a_ratio_outside_the_floor_is_never_dragged_further_out`。
- [ ] 真机项（登记 `待人工验收`，不在本票执行）：拖拽跨越 proxy 边界时替身形态切换无闪烁、无全空白——见 05。

## Answer

- 领域层（`crates/spool-domain`）：
  - `layout.rs` 零改动——跨入/跨出 proxy 的三态判断本就由票 01 的共享预览遍历承担，本票以测试固化。
  - `chain.rs` / `known_spaces.rs`（验收项 4，coordinator 裁决 A）：恢复 `min_container_size` 在拖拽比例路径上的钳制。`KnownSpaces::adjust_ratio` 用已传入的 `min_size` + 被拖 split 的 `parent_rect`、按 slot 奇偶（`spine_tree` 的方向交替）取维度算出 minimum，`SlotProfile::adjust_ratio(slot, delta, minimum)` 双侧 clamp 到 `[minimum, 1-minimum]`——与 `ContainerTree::adjust_ratio` 同语义。2031fab7（链模型重写）曾把参数签名成 `_min_size`/`_parent_rect` 丢弃此钳制；前置核查确认 ADR-0017、chain-layout spec（其"最小尺寸只裁剪 frame"指窗口限制，由三态继续承担）与票 Comments 均无保留死钳制的成文理由。边界规则：已在 floor 之外的比值（profile 编辑器不受 floor 约束）不会因拖拽被进一步拖出（保持 `clamped_handle_drag_does_not_rewrite_an_unchanged_profile` 的既有契约），向内拖则先回到 floor。
- daemon 层（`engine_host/tests.rs`）零生产改动，纯新增确定性测试（4 个）。
- 测试（6 个新增，无删改，test-ledger 无需更新）：
  - 验收项 1：`a_preexisting_proxy_standin_follows_the_drag_out_and_lands_back_as_a_real_window`（同一预览遍历，tick 跨出 proxy 呈现 place frame、落地逐帧一致）+ `a_drag_tick_crossing_into_a_proxy_previews_the_proxy_the_landing_parks`（tick 跨入 proxy 的 proxy_rect == 落地 present rect，park 目标 == 预览 offscreen rect）+ 领域 `preview_traversal_matches_the_landing_when_a_window_crosses_out_of_a_proxy`（双向覆盖：跨入侧由票 01 的 `…crosses_into_a_proxy` 承担）。
  - 验收项 2：同 `a_preexisting…` 测试——MouseDown 复用既有 proxy 替身（presentations 只 +1、无重复呈现）、手势全程无 `dismiss:1`（无销毁重建）、rect 逐 tick 更新。
  - 验收项 3：同测试的落地段（先写真实 frame、成功后撤替身）+ 拒写路径 `a_refused_restore_keeps_the_preexisting_proxy_cover`（daemon）与 `a_refused_restore_write_leaves_the_proxy_standin_covering`（领域）。
  - 验收项 4：`a_clamped_drag_previews_the_rect_the_landing_writes`（饱和钳制下替身 rect 冻结在合法 floor、落地写出同一 rect；unconstrained limits 的真实 frame 同样合法，不再出现 0 宽写入）+ 领域 `a_drag_delta_clamps_at_the_container_floor` / `a_ratio_outside_the_floor_is_never_dragged_further_out`。
- 提交：c66ec54a（确定性测试）→ b94c2a4c（钳制恢复 + 票据）→ daa5beea（评审修正：spine 方向单一 owner、delta=0 no-op）→ 4867f192（票据 resolved）。`cargo fmt --all` 干净；票内只跑相关 crate（domain/daemon/testkit/cli）。
- 工具与降级：ast-grep 用于结构定位（fn/调用点/常量）；serena 本轮未启用——所有语义问题都由 ast-grep 命中（`adjust_ratio` 调用点全量枚举），无语义级检索需求；Grep/rg 仅用于纯文本检索（测试名、文档字符串、`.scratch` Markdown），结构定位未降级。

## Comments

- 2026-11-28 设计轮创建。依据 `.scratch/follow-resize/spec.md`、ADR-0025（替身统一截图 + 徽标）、ADR-0021（先覆盖后撤离）。
- 2026-11-28 实现轮裁决记录（coordinator msg_acab4443f117，转达 owner）：验收项 4 的 `min_container_size` 钳制在生产拖拽路径上自 2031fab7 起是死的（`SlotProfile::adjust_ratio` 只 clamp [0.001, 0.999]，参数被签名成 `_min_size`/`_parent_rect` 忽略；research-code-facts 初版误以为 `tree.rs:852-865` 在生效）。裁决为方案 A：本票内恢复钳制（前置核查无成文理由要求钳制保持死状态；spec 用户故事 6 本就承诺边界平滑钳制）。文档同步：research-code-facts.md 两处过时事实已更正；spec 语义未动。
