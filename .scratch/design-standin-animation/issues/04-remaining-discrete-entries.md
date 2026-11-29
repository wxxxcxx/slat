# 04: 其余离散命令入口并入统一层（insert / ratio / Slot Drag 落点 / Slot Profile）

**需要构建：** 除键盘交换外的全部离散命令路径获得与 02 相同的过渡观感：`spool layout insert` 与 alt+shift+Home/End、ratio 快捷键 alt+0/=/-、Slot Drag 有效落点（MouseUp swap）、Slot Profile 切换/reset。各入口的差异只在触发源与 changed 集合的规模；共享 02 的 timeline 与落位机制，03 的 retarget 对它们同样生效。Slot Drag 拖拽期的 hover 高亮预览维持现状（backdrop outline，ADR-0040 开放问题 4 的边界不变）。

**阻塞于：** 02（机制贯通）；03 建议（retarget 已存在时本票自然继承，非硬阻塞——03 未完成时本票不得引入与 03 冲突的临时语义）。

**Status:** resolved（2026-11-29 实现轮完成）

**Requires:** none

**Evidence:** `.scratch/design-standin-animation/evidence-04.json`

- [x] 四类入口各自：changed 集合先 present 后 park、补间、两段式落位、先写后撤（确定性测试同 02 形态）
- [x] ratio 快捷键与 `layout profile set` 的 persist 行为不变（落位后持久化时序与现状一致）
- [x] Slot Drag 落点：拖拽期零替身跟随（仅 hover 高亮），落点 transition 平滑滑入新槽位
- [x] 整 Space 重排（profile 切换）多窗口同时动画；Q4 裁决（stagger 与否）落实
- [x] 关闭动画配置时四类入口全部回到 instant 写（与 02 同一开关）
- [ ] 真机验收（各入口平滑、一步到位、无裸露）按 `docs/agents/real-machine-regression.md` 登记为待人工验收（真机项在 09 统一执行）

## Answer

**Q2/Q3/Q4 裁决依据（owner 未逐条书面答复，按 spec 推荐默认执行并在此记录）：**

- **Q2**：默认开 + 200ms——`LayoutConfig::default()` 的 `layout_transition_animation: true` / `layout_transition_duration_ms: 200` 已是票 02 落地的事实默认值，本票沿用，不改默认。
- **Q3**：停放——四类入口的 begin 与 02 同一分支：先 present 后一次 park（ADR-0021 次序），动画期真实窗口在屏外锚点，落位走两段式。
- **Q4**：同时动画、无 stagger——profile reset 测试断言所有 changed 窗口在同一命令 pass 内全部覆盖、全部在同 tick 落位；架构上 scheduler 本来就是 per-window 同钟推进，stagger 需要额外参数才能做出「不同步」，没有实现任何 stagger。

**逐条实现事实（2026-11-29）：**

- **PassOrigin 无需新变体**：四类入口全部经既有命令分发点（`EngineCommandResult::Swapped/Inserted/SlotProfileEdited` → `apply_current_layout()` → `apply_layout_for_directed(PassOrigin::Command)`），R1 的 trait 重构已让它们天然共享 `TimelineAnim::decide` 的 `may_begin = origin == Command`；本票不需要第四个变体，ADR-0042 契约未动。
- **Slot Drag 落点（本票唯一的新机制接线）**：domain 新增 `apply_interactive_preview_with_transitions` / `apply_interactive_layout_with_presentation`（`crates/spool-domain/src/layout.rs`）——interactive 落地（缓存事实、零 live 读，ADR-0014）获得与 settled 落地同形的决策分支：Write / Hold / Begin{present → 一次 park → TransitionBegin}，复用 `transition_decision` 纯函数；旧 `apply_interactive_layout` 签名保留（委托 InstantPresentation，行为等价）。`write_through` 参数命名手势 follow 已拥有的窗口（Split Handle 级联，ADR-0040 决策 5）：它们照旧走 `ParkedLandingWriter` 两段式直写，绝不在 follow 覆盖上再起一条 timeline。daemon 侧 `apply_interactive_layout_for(display, origin, write_through)`（`engine_host.rs`）串起 presentation、begins 诊断、ResizeRequest 抑制集；`apply_reflow_layout`（layer toggle）传 `PassOrigin::Background` 保持 instant（spec 入口矩阵）。
- **测试计数**：domain 344→349（+5：interactive 落地 cover+park+hand-over / follow 直写 / retarget 运行中 timeline / Instant 关闭 / park 拒绝诊断）；daemon 599→605（+6：insert 动画 e2e / ratio 快捷键动画 + 命令期 persist / profile reset 同时动画无 stagger / 关开关四类入口 instant / Slot Drag MouseUp commit 动画 + 拖拽期零替身跟随 / 动画中 commit retarget 半时长落地）。rebase 到 main 12c3760c 后复跑：domain 353（349 + main 继承的 4 个 restore 测试）、daemon 605、platform 324，`./scripts/check` exit 0。既有断言零改动全绿。
- **persist 行为不变**：ratio 快捷键与 `layout profile set` 都走 `SetSlotProfileRatio`/`AdjustLayoutRatio` → `SlotProfileEdited{Applied}` → `apply_current_layout()` + `persist_slot_profiles()`；动画只是呈现，profile 在命令时（动画中、落位前）即已持久化，与现状一致——测试断言 store 在 covers 仍挂着时已含新 ratio。
- **RM-INPUT-002 探针契约演进**：`probe interactive layout` 诊断新增 `begins` 字段（`engine_host.rs` 的 debug-only notice；`spool_system_probe/interaction.rs` 消费处改为「(written,begins) == (0,2)（动画开）或 (2,0)（开关关）二选一」）；runbook 的 RM-INPUT-002 Pass 行同步改写。这改的是 evidence 契约（`docs/agents/desktop-testing.md` 已读），不是测试入口。
- **真机项**：待人工验收，在票 09 统一执行（本票未跑任何真机）。
