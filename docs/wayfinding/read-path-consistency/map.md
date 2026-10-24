# 同一数据的多条读取路径

Label: wayfinder:map
Status: open

把「同一份事实存在多条读取/推导路径」这一类不一致收口：每一类数据只留一个权威来源，其余读取改为显式派生或直接引用。审查发现 18 处，完整证据与行号见 [同一数据的多种读取路径](../../reviews/code-read-path-inconsistency-2026-10-06.md)；本图只记次序、边界与裁决，细节存子票。

## Destination

被点名的每份数据（可用视口、显示器矩形、窗口 frame、选中 Tab、焦点、活动工作区、配置回退与解析）在仓库里只有一个权威读取点；调用方要么读它，要么读由它显式派生的视图。消除「同一个问题，两个函数给出两个答案」。

## Notes

- 基线 `acc4d72`。审查文档含全部 18 项的行号、分级与「真重复／部分有意／有意分层」判定。
- 术语见 [领域词汇](../../CONTEXT.md)。
- 分档：高（可导致行为分歧）、中（潜在漂移）、低（重复但当前一致）。子票编号按此优先级排：01–06 高，07–14 中，15–18 低。
- 不启动三专家策略；裁决由用户逐项给出。
- 依赖在第二遍接线；本图不复制开放票列表。

## Decisions so far

- **第一轮四模型独立复核完成**（2026-10-06，[汇总](peer-review-round1.md)）：四会话只读复核 18 项，**无一项被证伪**。修正三处定性 —— `04/W2` 收窄为「缓存与观测并存 + 消费方分裂」（回读存在，已核实）、`09/D4` 降级（准入与布局读同一有效视口，因果链不成立）、`15/F3` 降级/并入 `10`（作用域投影，非全局焦点）；`03/W1` 改判「语义命名收敛」。复核者另报四类同类问题（`ActiveDisplayMarker`、D2 遗漏调用点、「窗口可见」同名不同义、同文件混用访问器）待定是否立票。
- **01 号票已修复**（2026-10-06，用户裁决方案 C）：`checked_actual_display_bounds` 为唯一实现，`actual_display_bounds` 改为 `checked(...).unwrap_or(self.bounds())` 包装；新增 4 条单元测试。7 模型聚焦复核一致确认原发现，并修正「分流不是干净两分」「主要分歧是终宽高正性校验」。验证 1398 通过 / 0 失败 / 2 忽略，两套 clippy 与 fmt 干净。待 GLM-5.3-Flash 验收。
- **01 验收通过**（2026-10-06，GLM-5.3-Flash）：独立核对公式只剩一份、合法输入两入口恒等、四类非法输入按契约退化、15 处调用点无依赖旧值、新增测试鉴别力充足；独立复跑门禁全绿（1398/0/2）。01 结案。
- **02 已验收通过**（2026-10-06，GLM-5.3-Flash）：三层命名定为 `screen_area`（全帧）/ `safe_area`（去菜单栏带）/ `viewport`（再去边距/Dock），45 处调用点按「命中/求交/排序用全帧、布局用有效区域、OSD/strip/退化保留可用区」改判；`DisplaySet` 新增 `screen_area` 字段，`frame` 保持可用区原义。新增 3 条鉴别性回归。workspace 1401+24+9+99+5 全绿，fmt 与两套 clippy 干净。02 结案。
- **03 已验收通过**（2026-10-06，GLM-5.3-Flash）：删除 `Windows::frame` 的 `observed→presented→Position+Bounds` 兜底链，6 处生产调用点改读 `observed_frame`（行为变更：AX 观测缺失的窗口退出导航候选，用户已裁决接受）；`moving_frame`/`requested_frame` 合并为 `target_frame`（优先 `DesiredWindowFrame`）与 `input_frame`（仅 `Position`+`Bounds`），`targeted.rs` 的 Snap 与 Move 统一为 `input_frame`。新增 2 条鉴别性回归。workspace 1403+24+9+99+5 全绿，fmt 与两套 clippy 干净。03 结案。
- **04 已验收通过**（2026-10-06，GLM-5.3-Flash）：`WindowApi::frame()` 重命名为 `cached_frame()`（写穿缓存，显式化）；ECS 逻辑消费者改读观测 / 意图——命中判定（`pointer_unambiguously_inside`）与诊断打印读 `ObservedWindowFrame`，交互缩放起始帧读观测，列宽初值读 `target_frame`；`handover.rs:474`、`triggers.rs:1494` 两处原生句柄缓存读取保留并注释（后者 latent：新候选读到 default 帧，`covers` 子句 fail-open，另记）。新增 1 条鉴别性回归。workspace 1404+24+9+99+5 全绿，fmt 与两套 clippy 干净。04 结案。
- **05 已验收通过**（2026-10-07，雕琢流程）：唯一权威=coordinator confirmed（读端口径 `FocusedMarker ∧ ¬WindowUnavailable`）；`tabs[0]` 降为「选择记忆」并由唯一写入者 `project_confirmed_focus` 同步，同步门收窄为「confirmed 目标变化」（未确认 request 不重写记忆、不 bump `structure_revision`）；单 resolver `tab_representative`，删除 `Column::top`/`StackItem::top`/`at_or_last`/`stacking::selected_tab` 等无焦点读法；R4 四写门系统引入最小读者 `ConfirmedFocus`；`move_to_front` 保留为记忆写入原语（不碰 native tab 序）。双评审 + 双 re-review + 加固轮通过；workspace 1427+24+9+99+5 全绿。读取面普查为八族两类（票据「五处三规则」为示例枚举）。05 结案。
- **06 已验收通过**（2026-10-07，轻量版雕琢流程）：`column_width` 的隐式目标列（唯一入口 `Balance{None}`）由 confirmed-only 改为与 `layout_edit`/`resolve_default` 同口径的 requested-or-confirmed（经 `command_entity`/`focused_target_in`，可用+可见门）；`representative(focused)`（列代表/选中 Tab）保持 confirmed（05 权威）；显式 ordinal/targeted 臂与拒绝串 `no_focused_window` 不变（无 wire 变更）；`ARCHITECTURE.md` 增「命令目标 / 代表 / per-Space 演示」口径表。reviewer-a 通过，两次突变实验实证鉴别力；workspace 1435+24+9+99+5 全绿。06 结案。
- **07 已验收通过**（2026-10-07，雕琢流程，B 路线）：抽唯一几何原语 `src/ecs/display_attribution.rs`（`best_overlapping_display` 面积最大者胜、并列最小 id、`fold` 非 `max_by_key`），删除 `state.rs::window_visibility` 与 `spool.rs` 内联两份拷贝；成员/几何两权威并列命名（v3 `display_id` 保持几何义，inspection 保留 `layout.display_id` 成员义、新增 `state.display_id` 几何义，白名单成对补 `state.display_id`/`state.on_screen`）；`nearest_viewport` 正重叠档并入原语（逐位等价，候选源不动）。G-1 先改票据验证句（`8dd67e7`）。双评审通过、两处独立回退验证；workspace 1446+24+9+99+6 全绿。07 结案。
- **08 实现完成，待真机结案**（2026-10-07，雕琢流程，D-1=(a)）：菜单栏带收成唯一来源 `Display::menubar_height()` + 唯一组合纯函数 `manager/band.rs::menu_band_points`；Bar 经 `BarDisplay.band: Option<i32>` 快照通道读权威（`Some(0)`≠`None`），`[18,64]` 收敛为唯一绘制包络（`for_menu_height`），分裂 warn 按 `(display_id, band, drawn)` 签名节流；Cocoa 顶边差并入 ECS 观测（(a)，改布局数值），与「通道 + 单裁剪点」分离提交（`4245b5c` 通道、`cf762ee` 并入，后者可独立回退；票据 `2a2e336`）。双评审通过、变异证伪；workspace 1460+24+9+99+6 全绿。**结案前提 = AC-11 真机 SLS 读数记录**，票暂保持 `open`。
- **10 已验收通过（含 15 并入）**（2026-10-08，雕琢流程，B 路线）：`ActiveWorkspaceMarker` 唯一所有者 = `native_space` reconciler 投影，语义钉死「活动显示器的可见 Space」；**焦点不再写 marker**（删 W2 `triggers.rs`、W3 `focus.rs`、W5 `workspace.rs`），跨显示器点击改走 `ActiveDisplayRecheck` 定向重采（1 帧内跟随，不再 0 帧猜测）；separate Spaces 关的 R1/R2/R3 使 marker/ChildOf/spawn 与处理顺序无关；票 15 的 `active.focused_*` 保持「活动 Space 内焦点」语义（焦点在别的 Space 时 `None`），取值改为 `focused_entity` + 行集合成员测试。双评审 A 通过 / B 有条件通过 → 阶段 7 修 AC-2 fixture 鉴别力（心跳对齐）+ 补 AC-4/AC-5 断言 → re-review 通过。workspace 1472+24+9+99+6 全绿。10 结案；`ActiveDisplayMarker` 两写者（复核 A 项）另立票。
- **11 已验收通过**（2026-10-08，轻量版雕琢流程）：Space 控制可用性收敛为唯一谓词 `SpaceControl::effective`；`reconcile_native_space_transactions` 两处 follow 门槛改读 `allows(SpaceOperation::Focus)`；inspection Session 行不再发 config-only 布尔，改由 retained `Resource<SpaceControl>`（新系统 `publish_space_control` 每帧发布 effective）报告，capabilities 与快照 `SpaceCapabilities` 同形。reviewer-a 通过、6 组变异实证；workspace 1479+24+9+99+6 全绿。11 结案。
- **12 已验收通过**（2026-10-08，轻量版雕琢流程）：`Config::default_column_width()` 成默认列宽单一来源；三处空列表回退由硬编码 `0.5` 改调它（非空行为不变）。reviewer-a 通过；workspace 1480+24+9+99+6 全绿。12 结案。
- **13 已验收通过**（2026-10-08，轻量版雕琢流程）：十六进制颜色解析收敛为唯一 `util::parse_hex_color -> Option<(u8,u8,u8,u8)>`（6/8 位、trim+可选 `#`）；config 边框与 Bar 各自删实现并消费它，回退策略由调用方决定（边框失败→白、Bar→fallback；8 位 Bar 用 alpha、边框取 RGB）。reviewer-a 通过；workspace 1482+24+9+99+6 全绿。13 结案。
- **14 已验收通过**（2026-10-08，轻量版雕琢流程）：`track` 成为 `MatchedWindowRules` 字段，由 `match_window_rules` 统一产出；`should_force_track_process` 与窗口准入消费同一解析；为保留 `WINDOW_POLICY.md`「明确 bundle」语义，进程级 force-track 仅在决定规则陈述显式 bundle 约束时生效（catch-all 只作用于窗口）。reviewer-a 通过 → 阶段 7 收窄语义扩张 + 补直调测试；workspace 1490+24+9+99+6 全绿。14 结案。
- **16 已验收通过**（2026-10-08，轻量版雕琢流程）：`NSScreenNumber→u32` 映射收敛为唯一 `util::screen_display_id`；四处（`read_screen_property`/bar appkit/overlay/inspection topology）改调它，各自过滤策略保留；inspection 仍不依赖 ECS。结构锁测试防回退；workspace 1492+24+9+99+6 全绿。16 结案。
- **17 已验收通过**（2026-10-08，轻量版雕琢流程）：非活动窗口变暗的优先级链收敛为唯一 `Config::inactive_dim()` resolver（`InactiveDim`）；`dim_inactive_opacity`/`dim_inactive_color`/`window_dim_ratio` 改薄包装，签名与语义不变。workspace 1493+24+9+99+6 全绿。17 结案。
- **18 已验收通过**（2026-10-08，轻量版雕琢流程）：边框圆角 `Auto` 回退常量收敛为 `BorderRadiusOption::AUTO_FALLBACK_RADIUS` + `resolved_radius`；`config` 非-26 分支与 `systems` 的 macOS-26 分支均引用它（两分支互斥不变，删除重复魔数与重复 `.max(0.0)`）。workspace 1495+24+9+99+6 全绿。18 结案。
- **19 已验收通过**（2026-10-08，雕琢流程）：`ActiveDisplayMarker` 唯一所有者 = `reconcile_native_spaces` 观测 pass；新鲜度 = epoch 派生 + keep-on-unknown；删 `gather_displays` spawn-marker 与 `display_change_handler` 实时读/insert，保留后者无条件 `SpaceChanged` nudge（全局 Spaces 下 `active.display_id` 变化的唯一对外驱动）；与票 10 双 `Single` 配对不变式保持。reviewer-a 通过；workspace 1502+24+9+99+6 全绿。19 结案。
- **20/21/23 评估/核实结案**（2026-10-08）：20 显示器矩形类型——02 已三命名，不引入跨空间新类型（评估结案）；21 D2 遗漏调用点——已由 02 改判（`focus.rs` warp/`exit_restore`/`state` 均用 `screen_area`，核实结案）；23 同文件访问器混用——已由 03/04 统一（`targeted` 两处均 `input_frame`，核实结案）。三票均无代码变更。
- **22 已验收通过（重开彻底解决：改名）**（2026-10-08）：inspection **窗口行/列成员** presence 字段 `visible`→`present`（叶子白名单 `state.visible`→`state.present`），彻底消除与 state 文档 `WindowState.visible`（几何谓词）的同名；Space 行 `state.visible`（Space 可见性，与 state `SpaceState.visible` 同义）与 state v3 字段名不动；**无兼容别名**（窗口 `--show state.present` 生效、`state.visible` 被拒）。Space 侧与 native skylight 链未过改。三分口径：`present`（presence）/`on_screen`（几何）/`visible`（窗口面=几何、Space 面=可见性）。workspace 1503+24+9+99+6 全绿。22 结案。

至此 read-path-consistency 高/中/低各档 open 票均已收口：01–08、10–14、16–18 结案（08 于 2026-10-09 真机结案，带 34/31，非拥有屏 SLS=30），09 证伪结案、15 并入 10。

## Open

（见 `issues/` 下 `Status: open` 的子票，frontier 按编号排序；不在此复制。）

## Not yet specified

- D2 的延伸 → 已立 [20 号票](issues/20-display-rectangle-type.md)（显示器矩形类型统一）。
- 低位项合并（D5/C4/C5）→ 已由 [16](issues/16-screen-id-mapping.md)/[17](issues/17-dim-accessors.md)/[18](issues/18-border-radius-auto.md) 逐项完成，不再合并；17/18 对应的 dim 与 border 功能已于 2026-10-24 整体移除。

## Filed follow-ups (19+)

- [19 ActiveDisplayMarker 单一所有者](issues/19-active-display-marker-owner.md)（复核 A 项）
- [20 显示器矩形类型统一](issues/20-display-rectangle-type.md)（map 未规格项 / D2 延伸）
- [21 D2 遗漏坐标系混用调用点](issues/21-display-bounds-missed-call-sites.md)（复核 B 项）
- [22 「窗口可见」同名不同义](issues/22-window-visible-naming.md)（复核 C 项）
- [23 同文件混用 frame 访问器](issues/23-frame-accessor-mixing.md)（复核 D 项）
