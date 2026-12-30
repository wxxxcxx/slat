# 07: 呈现吸收进实现包与真实逐帧插值切换

Status: claimed
Blocked by: 06 platform-api 拆分与实现包改名
Requires: none

**需要构建：** 把 domain 的 presentation/native_anim 呈现状态/standin/standin_controls/backdrop/overlay/layout_presentation/capture 与 daemon 的替身宿主、替身控件运行宿主移入 slat-platform-macos；实现 Presentation trait（每 tick 全量幂等状态同步，toast 边沿触发，stand-in controls 只给配置开关、动作经 InputEvent 回报）。Engine 收敛到只认 place(phase)/hide/show、observe_frames 实际可见帧与 drain_input，对代理、约束、居中完全无感。真实替身动画切到 Engine 逐帧插值，由实现包对自有替身窗口逐帧设置 frame，撤除 NSAnimationContext 与旧替身宿主路径；实现包精确执行 place(frame)、frame 小于真实 min 时以替身呈现、如实返回实际可见帧；可见帧契约（place 幂等、实现包自有过渡不报伪偏差、不可见为 None、句柄缺失只停确认、稳定偏差 Stable 且防 churn、Tiled 外部漂移拉回/Floating 接受外部移动、可见帧不得用于命中/焦点几何）全部落地测试。

- [ ] Engine 不再引用任何替身/三态/控件/视觉概念与旧呈现端口；实现包同时实现 Platform + Presentation。
- [ ] 每 tick 全量呈现状态同步幂等，toast 边沿触发；daemon 不留呈现缓存；stand-in controls 命中与动作在实现包内部。
- [ ] 真实替身动画走 Engine 逐帧插值 + 实现包 setFrame，无 NSAnimationContext/QuartzCore 自动补间；手感对比登记待人工验收。
- [ ] 可见帧契约全部有单测/集成测试；FrameSample 只有两字段。
- [ ] domain 呈现模块删除（含 `layout/containment.rs` / `WindowTileState` 三态判定，原 ticket 02 移交项）；core 不出现三态枚举/词汇；呈现相关测试迁入实现包并更新台账。

## Comments

- 2026-12-31 进度（Status 保持 claimed，界面/宿主吸收与 domain 删除未完成）：
  - 已完成：`slat-platform-api` 新增 `Presentation` 语义 trait 与类型（`BackdropSurface`、`SlotDragHandlePlacement`、`SplitHandlePlacement`、`ToastDisplayAnchor`/`ToastFrame`、`ToastText`/`ToastSpec`、`PointerCursor`、`visible_rect_difference`），domain 改由 api re-export 同一份类型（无重复定义）；`MacosPresentation` 实现全量幂等状态同步（backdrop/slot/split/toast displays/cursor 内部 diff）、toast 边沿触发、`retain_spaces` 清理、controls 配置开关；`MacosPlatform` 实现精确 `place(frame)`、同目标同 phase 幂等、观测漂移使缓存失效、frame 小于真实 min 时通过 presentation 侧 `ProxyCarrier`（`StandInProxyCarrier`，避免 primitives→presentation 反向依赖）以替身呈现、`observe_frames` 如实返回实际可见帧（proxy 帧/真实窗；`None` 不可见；缺失句柄从结果省略）；`hide`/`show` 边沿。
  - 真实替身动画切换：`SystemStandInPresenter` 撤除 `NSAnimationContext` / `CAMediaTimingFunction` / animator 补间，改为实现包逐帧 `setFrame_display`；EngineHost 以 `slat_engine` 的 `ease_standin_flight`/`interpolate_frame`/`interpolate_opacity` 每 tick 写帧与透明度（`NativeAnim::flight_sample_at` + `record_flight_takeoff` 记录的 segment_from 支持重定向续飞）；restore fade 也改为 tick 驱动 `advance(now)`；daemon 测试改为断言逐帧帧序列；手感对比登记 `待人工验收`（未运行真机）。
  - 可见帧契约：`FrameSample` 仅两字段（编译期解构测试）；`place` 幂等；`visible_frame: None` 不结算/不消耗预算/不视作 Gone；缺失句柄只停止确认不删台账；稳定偏差只结束本轮写确认，sample 变化或 Manual Reconcile 才重发且从上次稳定帧起算；Tiled 外部漂移只拉回一次；Floating 接受外部移动；新增 `Drifted` 仅新/变化偏差触发（`DriftSuppressed`）+ ledger 测试；`check-workspace` 守卫禁止 pointer/focus 几何读取 `observe_frames` 并禁止 flight/fade 再出现 AppKit 动画 API。
  - 验证：`cargo test --workspace`（`/tmp/slat-workspace-test-07.log`：domain 452、daemon 984、macos 389+smoke、engine 53、api 24、probe 96、cli 67、testkit 3、slat 15/10/4/1 全绿）；`./scripts/check-workspace`、`./scripts/check-doc-contracts`、`./scripts/check-file-policy`、`cargo clippy`（改动 crate）通过；未运行真机测试。
  - 未完成 / 阻塞项：domain `presentation`/`native_anim`/`standin`/`standin_controls`/`backdrop`/`overlay`/`layout_presentation`/`capture` 物理删除与 daemon `standin_host`/`engine_host/standins` 迁入 macos 仍受阻于旧 daemon 路径：`write_desired=false`，旧 `EngineHost` + `StandInHost` + `StandInControlsState`（命中/动作/能力读取）仍依赖 domain 呈现/布局类型与旧 `WindowWriting`/port 链；需先完成 Engine 实时收敛切换（含 snapshot worker、stand-in 宿主、控件命中/动作经 `InputEvent` 回报）才能删除 domain 呈现模块与 daemon 呈现缓存。
  - domain `layout/containment.rs` / `WindowTileState` 仍未删除：`known_spaces`、`layout/maximize`、`layout/settled`、`system-probe` 与 live daemon 仍以三态选择载体（69 处引用）；在旧路径仍在运行时拆除会把载体选择留在 domain 无法搬到 macos（domain 不能依赖 macos），需随 Engine 收敛切换将三态载体选择下沉实现包后再删除。
  - 其余部分：`ToastText`/`ToastSpec` 在 api 中仅为最小语义形状，domain `ToastText` 的拒绝场景构造器与 `ToastPresentationSpec` 视觉常量尚未迁入 api/macos；`MacosPresentation::set_standin_controls_enabled` 仅保存配置，控件命中/动作仍在 daemon；`SystemStandInPresenter` snapshot crossfade 的 `CABasicAnimation` 属 ticket 08 B 组剩余项。
