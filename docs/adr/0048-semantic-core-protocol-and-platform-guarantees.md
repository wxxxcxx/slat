# 语义级核心双入口协议与平台层五条保证

> Status: Accepted. 2026-12-30. Amendment: 2026-12-30（事实入口由 `handle_event(CoreEvent)` 改为 `apply_facts(&WorldFacts)`）。
> Amendment: 2026-12-30（尺寸约束 `SizeConstraints` 进 core、`Effect::Place { id, frame, slot }`、三态载体仍在边界以下；见文末，取代正文中「不含 `WindowLimits`」「仅 `Place { id, frame }`」等旧条款）。
> 关联：ADR-0017（Window Chain 与 Slot Profile）、ADR-0023 Amendment（per-window Maximize）、ADR-0032（更新事实胜出不回滚）、ADR-0034（快照代次与枚举缺口）、ADR-0039（连续切 Space 最新目标胜出）、ADR-0047（EUI 只服务 Park/Unpark 与替身承载动画，其 2026-12-30 Amendment 改 Engine 逐帧插值）、ADR-0049（收敛引擎与平台原语接缝）。
> 冲突与取代说明：
> - _与 ADR-0008（平台能力级端口、三态降级留引擎层，以及将 `WindowFacts` 限定为三字段分类事实）冲突，值得重开_：平台能力级接缝导致 AX/CG 不可靠性、尺寸限制与写入重试持续向核心泄漏；本 ADR 在绞杀迁移完成后以语义级双入口协议取代 ADR-0008 的引擎/平台接缝划分，三态渲染与 `WindowLimits` 整体下沉至语义接口以下，核心协议中的 `WindowFacts` 定义为平台保证自洽但不含 `WindowLimits` 的窗口事实快照。
> - _与 ADR-0042（布局呈现策略与替身过渡编排留在引擎层）冲突，值得重开_：在 ADR-0047 将全部过渡统一收归替身飞行后，替身与动画编排已属于语义接口以下的平台执行层职责，核心仅输出全量目标 `Place`/`Hide`。
> 起点：`.scratch/platform-encapsulation/spec.md`（票据 03）。

## 背景

Slat 既有接缝停留在「平台能力级」（`DesktopReading`、`WindowWriting`、`WindowObserving`、`StandInPresenter`）：这些端口直接把 macOS AX / CoreGraphics / SkyLight 的不可靠性暴露给上层——读取失败与快照 warming、枚举缺口、写入机制维度（`Park`/`Unpark`/`Reach`/`clamping`/`WriteAxes`/`interactive`）、自发写入回声、在途 Space 切换基准、跨 Space 移动的 `Indeterminate` 结果、动画中间态以及写后对账重试。

结果是核心窗口管理逻辑与平台时序、三态渲染和呈现细节纠缠在一起：
1. 推演或单测窗口管理决策必须构造模拟桌面与 AX 桩，无法以纯函数推理；
2. 任何新窗口管理能力（如后续 tag 视图）都必须直接面对平台泄漏；
3. 平台特例一旦渗入核心就难以清退，缺乏机械与文档化的防线。

## 决策

**将核心层（`slat-core`）升级为纯状态机，把平台适配层升级为语义级协议边界（类比 X 协议对 dwm 的角色）：核心经双入口消费平台保证后的世界事实快照（`WorldFacts`）与语义命令（`CoreCommand`），输出全量目标声明式 `Effect` 与同步 `CommandOutcome`；全部 macOS 平台不可靠性、事件系统、自有表面过滤、三态渲染（含 `WindowLimits`）与 ADR-0047 替身动画整体下沉到语义接口以下，不改变任何用户可见行为。**

### 1. 四层单向依赖与双入口契约

依赖方向严格单向，并由 `scripts/check-workspace` 机械强制：
- **核心层（`slat-core`）**：零外部运行时依赖，纯状态机；不依赖呈现、平台或组合根。
- **呈现层**：单向依赖核心只读视图与语义命令，将指针、分割线与 Slot Drag 手势收敛为语义命令。
- **平台适配层（`slat-platform` 及宿主适配）**：单向依赖核心协议类型，事件侧兑现五条保证，effect 侧执行全量 diff、三态渲染、替身动画、Park/Unpark 与回退链。
- **组合根（`slat-daemon`）**：只负责进程生命周期、IPC、配置热加载与装配，不持有窗口管理决策。

核心只暴露双入口（均为纯状态迁移，无返回值错误枚举）：

```rust
// 世界事实快照入口（幂等；同快照重复喂入返回空 Effect）
pub fn apply_facts(&mut self, facts: &WorldFacts) -> Vec<Effect>;

// 同步命令入口（供快捷键、手势收敛与 IPC/CLI 使用）
pub fn handle_command(&mut self, command: CoreCommand) -> (CommandOutcome, Vec<Effect>);
```

- **为什么用事实快照入口取代事件入口（2026-12-30 Amendment）**：
  1. **天然幂等**：同一份 `WorldFacts` 连续喂入两次，核心按上一份快照 diff，第二次返回空 `Effect` 列表；
  2. **漏报与重启自动纠正**：事件流丢失单条通知会导致状态漂移，而完整事实快照由下一份快照自动对齐真实窗口集合与 Space 拓扑；
  3. **回声概念从核心消失**：事件系统（AX 通知、轮询、自有表面过滤、回声消化）整体退回平台层内部，不再出现在 `slat-core` 公开接口中（`CoreEvent` 已从核心删除）；
  4. **来源标注（`WindowOrigin`）的必要性**：仅凭快照集合 diff 无法区分「新创建窗口」「跨 Space/显示器迁入窗口」与「取消最小化/恢复窗口」，而三者插入策略不同（`Appeared` 走 insert-after-focus、`Migrated` 追加链尾、`Restored` 回到离开前槽位、`Existing` 标记已有窗口）。因此 `WindowFacts` 携带由平台层填写的 `origin: WindowOrigin`，既保留完整快照的幂等性（diff 忽略 `origin` 的瞬态切换），又无损保留插入语义。

- **焦点真值与 MRU 历史分离**：核心只维护 per-Space **MRU 焦点历史**（负责回落排序），不缓存权威焦点真值。命令执行时刻的权威焦点真值归平台层，在命令入口同步刷新并以 `FocusSnapshot` 随 `CoreCommand` 传入核心；实时焦点不可读或不受管时，需要焦点的命令保持 fail-closed，返回 `CommandOutcome::Rejected(CommandRejection::NoFocusedWindow)`。
- **Maximize 边界预留**：采用 ADR-0023 Amendment 的单窗口 per-Space Maximize 语义（统一命名为 Maximize，退役 Monocle 口径）；当目标窗离开或被视图切换隐藏时，核心自动退出 Maximize，避免 Space 锁死。

### 2. 核心硬不变量

核心代码（`slat-core`）必须无条件满足以下硬不变量：
1. **无 IO 与无平台框架**：不访问文件系统、socket、AX/CG/SkyLight/AppKit，不出现 `unsafe`。
2. **无时钟、无超时、无轮询**：不读取系统时间、不维护定时器/冷却期/重试计数。
3. **无重试与无写后校验**：不追踪写入确认状态，不保留 `LayoutMemory` 或窗口当前实时帧。
4. **无像素级交互跟踪**：不处理指针轨迹、hover 延迟或拖拽中实时像素；手势由呈现层收敛为离散语义命令（如 `SwapSlots`、`SetSlotProfileRatio`）。
5. **无 `WindowLimits` 与无动画中间态**：`WindowFacts` 不含尺寸限制，核心不区分 `Normal` / `Centered` / `Snapshot Proxy`、`Transition` / `Resident` 替身态或飞行进度。
6. **无 `Result` 式平台失败**：双入口与 `Effect` 均不携带平台错误枚举；命令拒绝仅表达纯领域前置条件（`CommandRejection`）。

**一旦核心实现中出现上述任一项，直接判定为接口泄漏：先堵语义接口或下沉平台层，再改核心。**

### 3. 3,200 行参考线与复核触发机制

- `slat-core` 生产代码以**约 3,200 行 Rust**作为边界健康参考线（体温计而非机械硬上限，不为了压数字牺牲清晰度）。
- **触发条件**：核心生产行数越过 3,200 行，或单次变更净增超过约 300 行。
- **复核动作**：对照下文「十项平台泄漏清单」逐项核查新增代码，并在对应 ticket 或提交记录中写明三选一结论：
  1. **下沉**：发现平台或呈现知识渗入，迁回接口以下；
  2. **裁剪**：需求范围或抽象过度膨胀，收窄范围；
  3. **接受新基线**：确认全部新增均为纯窗口管理领域决策，记录原因并更新参考基线。

### 4. 平台层对事实快照的五条语义保证

平台层向 `apply_facts` 推送 `WorldFacts` 时，必须在接口以下兑现以下五条保证（事件枚举全部留在平台层内部）：

1. **身份稳定（Stable Identity）**：同一逻辑窗口存续期内 `LogicalWindowId` 保持不变；原生 tab 切换带来的 surface 变化、幽灵窗口过滤与身份桥接全部在平台层消化。
2. **事实自洽与自有表面隔离（Self-Consistent Facts & Own-Surface Isolation）**：`WindowFacts` 是某一时刻可直接用于决策的完整快照（不含 `WindowLimits`、不含 `Unknown` 缺失态、不含实时 frame），并携带来源标注 `origin: WindowOrigin`；AX 读失败、快照 warming 或枚举缺口不向核心发射半成品事实；替身、toast、overlay 等 slat 自有窗口经自有表面注册表与自身 PID 兜底过滤，绝不进入 `WorldFacts`。
3. **最终一致且不回退（Eventual Consistency without Regression）**：快照可延迟、可合并，但不得用旧代次快照覆盖已确认的新事实（延续 ADR-0032）；同快照重复喂入对核心天然幂等。
4. **无回声（Echo-Free）**：核心 `Effect` 引发的常规几何、焦点或激活变化在平台层吸收（Desired State Ledger 轮询 diff / `FocusGuard`），不产生多余快照变更；平台层不再订阅 AX 几何通知，写入停稳由 Write Settlement Confirmer 确认；窗口受尺寸限制被钳制时由平台层三态渲染消化，不回流核心触发重算。
5. **时序收敛（Temporal Convergence）**：Space 切换、全屏过渡或跨 Space 移动期间不向核心发送抖动中间快照；在途步进累加与基准计算（ADR-0039）及成员回读确认全部在平台层收口，只在收敛后交付最终一致的 `WorldFacts`。

### 5. 全量目标 Effect Diff 语义

- 布局可见性意图只包含 `Effect::Place { id, frame }` 与 `Effect::Hide { id }`，绝不暴露 `Park`、`Unpark`、`Reach`、`clamping`、`axes` 或 `interactive` 等写入机制字段。
- 其余语义意图覆盖：`Focus`、`Raise`、`MoveToSpace`、`SwitchSpace`、`CreateSpace`、`DestroySpace`、`MoveSpace`、`Minimize`、`Close`、`Fullscreen`、`QuitApp`、`WarpPointer`、`Notify`。
- **全量目标声明**：每趟布局变更由核心输出受影响窗口的完整目标声明（谁应 `Place` 在哪个槽位矩形、谁应 `Hide`）。
- **平台侧 Diff 与编排**：平台层将本次全量目标与上次已执行目标 diff，跳过无变化窗口，按 ADR-0047 编排 `Transition`/`Resident` 替身飞行与端点 `Park`/`Unpark`，按 `WindowLimits` 判定三态渲染，并负责后台 Space 跳过动画直接落盘终态。
- **无 `Result` 返回值**：`Effect` 执行不向核心返回同步错误；平台能力拒绝或执行失败由平台层记录诊断、发出提示，或待系统事实收敛后通过下一份 `WorldFacts` 反映回核心。

### 6. 十项平台泄漏清单与逐项堵法

| # | 平台泄漏项 | 对应保证 / 协议条款 | 堵法（接口以下吸收） |
| --- | --- | --- | --- |
| 1 | AX/CG 读取失败、快照 warming 与不可读重试 | 保证 #2 事实自洽、#3 最终一致 | 快照闸门、重试与 `Unknown` 态留在平台层；核心只收完整 `WindowFacts` |
| 2 | 幽灵窗口、多 surface 与原生 tab 身份抖动 | 保证 #1 身份稳定 | 平台层维护 `SurfaceId → LogicalWindowId` 桥接与过滤 |
| 3 | 离屏扫描成本、Enumeration Gap 与事实代次（ADR-0034） | 保证 #2 事实自洽、#3 不回退 | `WindowFactAge` 与离屏探测留在平台层，不暴露进 `WorldFacts` |
| 4 | 自发写入回声（`Layout Geometry Echo`）与激活回声 | 保证 #4 无回声 | 几何通知退订，`Write Settlement Confirmer` 与 Desired State Ledger 轮询 diff 吸收常规几何变化；焦点激活抑制留在平台层 |
| 5 | `WindowLimits`、三态渲染与尺寸钳制 | 保证 #4 无回声 + Effect 语义 | `WindowFacts` 不含 `WindowLimits`；Normal / Centered / Snapshot Proxy 全归平台层 |
| 6 | 写入机制细节（`Park`/`Unpark`/`Reach`/`clamping`/`axes`/`interactive`/EUI） | Effect 仅表达 `Place` / `Hide` | 平台层根据 diff 与三态决定写入方式，独占 EUI 抑制与端点瞬移 |
| 7 | 替身生命周期、动画时间线与打断重定向（ADR-0047） | 核心无动画中间态 | `Transition` / `Resident`、`NativeAnim` 与 `NSAnimationContext` 全归平台层 |
| 8 | 在途 Space 切换基准（ADR-0039 `origin`）与跨 Space 移动 `Indeterminate` | 保证 #5 时序收敛 | `SpaceSwitchSequencer` 与跨 Space 读回确认留在平台层，收敛后发拓扑事件 |
| 9 | 写后校验、`Unconfirmed Retry` 与退出/关闭平铺原帧还原（Restore） | 核心无实时帧与写后校验 | `LayoutMemory`、写后重试与 `RestoreService` 全归平台层 |
| 10 | 像素级指针/手势跟踪与浮窗键盘步进微调/钳制回读 | 核心无像素跟踪 | 呈现层承接拖拽手势并收敛为 `SwapSlots` / `SetSlotProfileRatio`；浮窗微移归平台层 |

## 为什么不是别的方案

- **在既有能力端口上继续打补丁**：`DesktopReading` / `WindowWriting` 天生以 macOS 操作原语建模，继续加字段只会把更多时序与失败分支推入引擎层，无法把核心收口为纯状态机。
- **把 `WindowLimits` 放进核心做预判**：会把 AX 限制探测、读失败重试与三态渲染重新拉回核心，破坏「核心只算槽位矩形」的简洁边界。
- **让核心缓存焦点真值**：会破坏现有的 live-read fail-closed 语义，在异步焦点通知延迟期间导致命令误操作到过期窗口。

## 后果

- **测试分层清晰**：核心层（`slat-core`）所有窗口管理行为均可经 `apply_facts` / `handle_command` 做毫秒级零 mock 纯函数测试；平台层在 `slat-testkit` 集成 seam 上验证五条快照保证、自有表面过滤与全量 diff / 替身编排。
- **渐进绞杀迁移**：本 ADR 落地为扩张期，新协议与既有 `slat-domain` 端口并存，后续按票据 04–09 逐族切流并删除旧路径，不长期双轨。
- **术语与文档同步**：`GLOSSARY.md` 统一 Maximize 口径（退役 Monocle），并补齐核心语义协议、焦点真值 vs MRU 焦点历史词条。

## Amendment（2026-12-30）：约束进 core 与达成位置由 core 计算

**本 Amendment 修订 ADR-0048 的以下旧口径**：

1. **`WindowFacts` 增加归一化尺寸约束 `constraints: SizeConstraints { min: Option<Size>, max: Option<Size> }`**（类型定义在 `slat-core`）。`None` 表示无已知界限（未知与无界对 core 计算等价，区别只在平台层是否继续测量）。`WindowFacts::same_attributes` 纳入 `constraints` 比较；约束变化经 `apply_facts` 触发重排；测量抖动由容差过滤，不得因约束微变反复发 `Effect`。`WindowFacts` 原 derive `Eq` 的 f64 约束处理在迁移票内选定（改 `PartialEq` + 容差比较或量化）并配测试。
2. **`Effect::Place` 增加 `slot` 字段：`Place { id, frame, slot }`**。`frame` 是 core 算出的达成位置（具体帧），`slot` 是容器槽位帧（供 daemon 的 backdrop/divider/slot drag handle 几何使用）；Engine 的 desired 只用 `frame`。`Hide` 等其余 Effect 不变。
3. **core 直接算达成位置（保留现有 containment 语义，不带三态枚举与词汇）**：`evaluate_window_state` 的 containment 计算迁为 core 纯函数——槽位尺寸超过已知 `max` 时尺寸钳制到 `max` 并在槽位内居中；槽位略小于 `min`（`MINIMUM_SIZE_SHRINK_SLACK` 内）时 `frame` 尺寸取 `min` 并在槽位内居中 overhang；槽位明显小于 `min` 时 `frame = 槽位帧`；约束未知时 `frame = 槽位帧`，平台测出后经 facts 更新触发重排；单轴受限只钳制该轴，另一轴用槽位尺寸，居中只在受限轴。core 不知道替身存在：真实窗口放不进 `frame` 时平台以替身在 `frame` 处呈现，选载体是平台机制。
4. **平台职责收缩**：平台测量并上报**绑定性约束**（macOS 硬约束如实上报；Linux/Windows 软约束由适配层过滤不上报——`constraints` 全 `None`，core 按槽位帧落位、平台强行执行，居中/钳制前置整套跳过；是否尊重软约束是适配层配置，类 dwm `resizehints`，不进 core）。平台精确执行 `place(frame)`，不得静默偏离 desired 帧：忽略约束只能通过不上报实现；强行落位被应用钳回时走 settlement `Stable` 与漂移逻辑，适配层可从钳制结果学习约束并在此后上报。
5. **可见帧如实返回**：平台 `observe_frames` 只报实际可见帧（真实窗或替身帧）与不可见 `None`，不做虚拟达成帧上报；`FrameSample` 只含 `{ window: PlatformWindow, visible_frame: Option<Rect> }`，不带呈现状态标记；Engine 只比较期望 `frame` 与实际可见帧，相等即达成、偏差即漂移/写入失败。

**被取代/改写的旧条款**：

- §2 硬不变量 5「无 `WindowLimits`」改为：core 不执行任何平台读取、测量、重试或三态载体选择，只接收绑定性 `SizeConstraints` 并做纯几何 containment；core 仍不区分 `Normal`/`Centered`/`Snapshot Proxy` 枚举或替身态。
- §4 保证 2「不含 `WindowLimits`」改为：`WindowFacts` 不含未测量的限制或读取失败，但携带绑定性 `SizeConstraints`；替身/toast/overlay 等自有表面仍在边界以下过滤。
- §5 「布局可见性意图只包含 `Effect::Place { id, frame }`」改为 `Effect::Place { id, frame, slot }`；平台侧仍独占 diff、三态载体、替身/停车/还原与写入机制。
- §6 泄漏清单第 5 行「`WindowLimits`、三态渲染与尺寸钳制」改为：三态载体选择、约束测量/过滤/学习与替身呈现留平台；纯几何钳制/居中计算在 core。
- 其余五条保证、无回声、时序收敛与焦点真值/MRU 分离不变。
