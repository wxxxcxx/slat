# TrellisWM 对照：标准窗口、尺寸约束与隐藏降级

> **历史状态注记（2026-10-26）：** 本文提到的屏幕边缘 hotzone 已由
> [ADR 0025](../adr/0025-visible-sliver-parking.md) 移除。相关文字仅保留为历史
> 对照；现行 parking/边缘切换只使用 visible sliver 与 native window click。

核查日期：2026-10-24。Spool 快照：`1c8e597`。状态：研究输入；后续策略决定已由
[窗口准入与平铺规则](../WINDOW_POLICY.md)采纳。

本文是对用户提供的 TrellisWM 0.9.5 逆向手册（以下简称“Trellis 手册”）、
[八问实证报告](trelliswm-eight-questions-2026-10-24.md)及
[P0 尺寸语义修正](trelliswm-p0-corrections-2026-10-24.md)的设计提炼，不是 Trellis 的
完整实现说明，也不改变 Spool 当前策略。当前契约仍以
[窗口准入与平铺规则](../WINDOW_POLICY.md)、[ADR 0006](../adr/0006-declarative-state-driven-window-management.md)
和 [ADR 0011](../adr/0011-realization-outcomes-and-alignment.md) 为准。

## 1. 结论

Trellis 对 Spool 最有价值的不是无限画布、相机或覆盖层，而是三个分离：

1. **跟踪窗口**与**自动进入布局的资格**分离；
2. **AX 属性可写**与**窗口实际接受目标尺寸**分离；
3. **Layout State 中的结果**与**为让窗口消失而采用的物理降级**分离。

八问报告补充了四个关键事实，并修正了早期推断：

- Trellis 引擎不认识 AX role，只消费 `WindowInfo.dockable`。平台 `probe` 已确认要求
  `AXRole=AXWindow`、`AXSubrole=AXStandardWindow`、`AXSize` 可写、帧至少 120×80，
  且窗口未最小化/全屏；其他 subrole 根本不生成 `WindowInfo`。
- `AXSize` 可写不等于窗口会接受任意尺寸。Trellis 写后读回，并维护 floor、ceiling cap
  和浮窗下限等不同路径；2 px 与 24 px 分别用于下限更新和 refusal/cap，不能合并。
- P0 修正确认 `constrained` 读 `+0x98/+0xa0` 的 cap 和 `+0xa8` 的 cap-valid 标志，
  `+0xa8 == 1` 表示“还没有 cap”，不是 fixed。cap 存在时用
  `min(target, cap)` 并把窗口在目标槽中居中；函数本身不改列宽。
- `held` 只是“这个窗口是否已经分配布局位置”的引擎内部记账，不隐藏窗口、不调用 AX；
  park 也保留 dock spot，只替换物理矩形。

由此得到当前建议：

- Trellis 已证明它自己的自动布局资格就是“标准窗口 + 可写尺寸 + 可用尺寸”。Spool
  可以采用同样的**自动平铺资格**，但仍应保留 Floating 作为 Tracked Window，避免把
  “不自动平铺”误写成“完全不观察/不聚焦/不出现在 Bar”。
- 可写性只能排除完全不可写；真正的尺寸下限和固定尺寸需要可信约束或写后读回确认，
  不能一次失败就永久判死。
- Spool 应继续保留原始意图并派生有效目标。Trellis 对 floor 会重新分配列宽，对 cap
  才会在槽内居中留缝；这与 `WidthConstraint::Interval` 的上下两端模型一致。
- 不要把 `held` 建模为隐藏状态。Trellis 隐藏链中的 squeeze/cover/park 仍主要来自
  符号、字段和产品文案，不能替代 Spool 已更明确的 visibility/parking 状态。

## 2. 证据边界

Trellis 手册混合了符号、反编译结果、行为推断和官网文案。本文按以下口径使用：

| 等级 | 含义 | 本文用途 |
| --- | --- | --- |
| 已证实 | Mach-O 符号、反编译函数体或本机探针直接支持 | 可作为设计输入 |
| 推断 | 由符号、调用点或产品文案拼接而成 | 只能形成待验证假设 |
| 未证实 | 手册明确列为待确认 | 不进入 Spool 决策 |

完整版八问报告与 P0 修正确认：

1. 窗口级 `dockable` 谓词已定位到 `WindowTracker.probe`：标准 role/subrole、AXSize
   可写、帧至少 120×80、未最小化/全屏；其他 subrole 不生成 `WindowInfo`。
2. `+0x80/+0x88/+0x90` 是下限路径，`+0x98/+0xa0/+0xa8` 是 refusal 学到的 cap；
   `+0xa8` 表示 cap 是否有效，不是 fixed 标志。
3. tiled 窗口的下限会进入下一轮 `layoutWithMinimums`，扩大所需列宽并压缩相邻列；
   cap 才用于槽内居中留缝。
4. `lowerMinimum` 与引擎侧 `+0x80` 是两份独立状态，通过每次写后的实际 frame 对齐。
5. `held` 与可见性无关；parked 标志由 `writeTargets` 根据目标是否等于停车矩形派生，
   不是独立隐藏命令。
6. `windowBecameDockable(key)` 只置 `+0x78` 脏标记，由 `toggleDocked` 后续统一消费。

仍有少量不影响本轮方向的空白：写回调位标志与 `parking/learn` 的映射、`+0xb0/+0xb8`
浮窗下限的读取方，以及 `probe` 中一个 18 字符布尔属性的名称。它们不阻止 Spool 设计
自动平铺资格与 floor/ceiling 约束模型。

## 3. Trellis 的可借鉴机制

### 3.1 平台层把窗口事实压成 `dockable`

Trellis 的 `WindowInfo` 没有 role/subrole 字段，只有 `dockable: Bool`。`probe` 的
实际过滤是：

```text
AXRole == AXWindow
AXSubrole == AXStandardWindow
AXSize settable
frame >= 120 x 80
not minimized and not fullscreen
```

不满足 role/subrole 的元素直接返回 nil，不生成 `WindowInfo`。尺寸过小的标准窗口可以
仍存在于模型中，但 `dockable=false`，由后续 float 路径处理。最小化/全屏窗口也不进入
本次 probe 结果。

对 Spool 的直接含义是：

```text
Tracked Window
  └─ 一个集中策略函数决定 Auto-tile Eligibility
       ├─ 依据：standard subrole / AXSize / usable frame / 用户规则
       └─ 输出：dockable / float，不把判断散落到 LayoutStrip
```

Spool 当前已经有集中的 `window_policy`。建议把“标准窗口”作为自动平铺资格，而不是
跟踪资格：`AXFloatingWindow` / `AXDialog` 仍可由 Spool 跟踪为 Floating，但默认不进入
strip。若决定完全复制 Trellis，则非标准窗口连 `WindowInfo` 都不存在；这会损失 Spool
现有的 Bar、查询和浮动聚焦能力，因此不推荐无条件照搬。

### 3.2 可写不代表接受目标尺寸

手册 §4.5、§4.7 先描述了 settable 与浮动降级；八问报告和 P0 修正进一步确认了运行时
闭环：

- 可写窗口仍可能在写入后被 macOS/App 夹回；
- `actual < target - 24` 表示窗口涨不上去，写入 cap（`+0x98/+0xa0`，有效标志
  `+0xa8=0`），随后 `constrained` 用 cap 在目标槽中居中；
- `actual > target + 24` 表示窗口缩不下来，走下限路径。tiled 窗口的新下限进入下一轮
  `layoutWithMinimums`，所需列宽增加、相邻列变窄；不会靠 cap 溢出压住邻居；
- 2 px 用于下限相关容差，24 px 用于 refusal/cap；两个阈值语义不同；
- 写入失败时不学习约束，只接受读回的现实；
- 这些阈值是 Trellis 的启发式，不是 macOS 契约。

Spool 已经实现了 settable 预检：`movable == Some(false)`、`resizable == Some(false)`
或能力未知时，都不会把窗口当成已证明可平铺（`src/window_policy/layout.rs`），未知会
Defer。需要补的是“可写但不接受任意目标尺寸”的中间情况，但不应照搬 2/24 两个魔法数：
Spool 应采用有来源、可失效的能力快照，并保留写后验证。

### 3.3 设置后对账与约束收敛

手册强调 setter 异步、App 可能 clamp、窗口服务器可能夹回，因此所有落位都应读回实际
frame。Spool 已有更完整的机制：

- 250 ms / 1 s / 5 s 三次检查；
- 最多三次提交尝试；
- 1 点等价容差；
- 失败/未实现结局与诊断记录。

见 `src/ecs/reconcile.rs` 和 [ADR 0011](../adr/0011-realization-outcomes-and-alignment.md)。
P0 修正确认 floor 与 cap 是两条不同路径，且 `windowBecameDockable` 只设置脏标记，
不清约束也不立即重排。Spool 可借鉴的是“实测约束有独立来源、生命周期和 dirty
transition”，不是这些具体字段或阈值。

### 3.4 停车与布局是互斥通道

手册 §5.6 与八问报告都显示 Trellis 的 park 保留 dock spot，只将物理矩形视为 parked；
批量落位会跳过 park frame，避免布局把停车窗口又摆回屏幕。
Spool 的 `ParkedTile` 也有同样职责：停车只替换物理投影，窗口仍保留在 LayoutStrip
中，并从渲染、导航和焦点候选中排除。

这是值得保留的结构原则：**任何“窗口暂时不出现”的机制都必须拥有明确的呈现优先级，
不能与普通布局写入竞争。**

## 4. 不应直接照搬的部分

### 4.1 无限画布、代理图、cover 和 linger

Trellis 用相机矩形、静帧代理、App 色块覆盖和旧位置残影解决大画布运动中的视觉连续性。
Spool 的核心是带绝对列宽的水平 strip，布局、滚动和动画已是另一套模型。现阶段引入
ScreenCaptureKit、CALayer 覆盖层或残影，会显著扩大权限、生命周期和合成复杂度，但不
解决最关键的窗口分类与尺寸约束问题。

结论：保留为未来视觉研究，不进入近期实现。

### 4.2 把窗口压到 App 最小值以下

Trellis 的 `squeezeBelowMinimum` 依赖不同应用对程序化 resize 的实际容忍度，并用读回
反馈收敛。它可能造成 App 内部布局破坏，也依赖应用版本行为。

Spool 的声明式模型要求“保留原始意图，派生有效目标”；默认压过 App 下限会削弱这个
边界。除非有明确用户开关和真机证据，否则不采用。

### 4.3 亚像素停车

Trellis 先压到小于 0.05 点，再外推约 60 点。Spool 当前的边缘 sliver 停车更保守：

- 窗口仍保留可识别尺寸；
- 不依赖能否把 App 压到亚像素；
- 不改变 LayoutStrip 成员关系；
- 关闭或重新归属时可释放停车状态。

没有证据表明 Spool 需要改成完全离屏停车。

### 4.4 把 `AXStandardWindow` 当成能力证明

标准窗口仍然可能：

- `min == max`；
- 最小宽度大于目标列宽；
- 只能纵向或横向缩放；
- 在屏幕外部分 resize 时被窗口服务器夹回。

所以判定顺序应是：

```text
subrole / 用户规则 → 自动平铺偏好
movable / resizable → 是否具备双轴布局能力
min / max constraints → 当前目标是否可实现
```

后一层不能被前一层替代。八问报告还说明，引擎层的 `dockable` 与尺寸能力不是同一字段：
`dockable` 负责“是否尝试进入布局”，写后读回负责发现“进入后是否真的能接受目标”。

## 5. 与 Spool 当前实现的对照

| 主题 | Trellis | Spool 当前 | 判断 |
| --- | --- | --- | --- |
| 非标准窗口 | `probe` 直接返回 nil；不生成 `WindowInfo` | 四类 subrole 默认进入准入，能力决定是否平铺 | 建议仅限制自动平铺，仍保留跟踪/浮动 |
| AXSize 不可写 | 标准 subrole 但不可写时 `dockable=false` | 已明确 Floating，未知 Defer | 已对齐 |
| 可写但固定尺寸 | 写后读回维护 floor、cap 与浮窗下限；2/24 px 启发式 | settable 预检 + 读回重试/对齐 | 值得补可信约束，不复制阈值 |
| 约束落位 | floor 改变下一轮列宽；cap 在目标槽中居中 | `WidthConstraint` 可派生有效槽宽 | floor 必须参与布局，cap 是呈现选择 |
| 写后读回 | 有 | 有检查点、预算、容差和诊断 | 已领先，不照搬 |
| 新窗口 held | 纯布局分配记账，不隐藏 | `WindowDefaultsPending` 先保留身份后决定布局 | 概念相近，不引入隐藏语义 |
| 隐藏/停车 | 矩形 + parked 标志，保留 dock spot | 原生 visibility + 显式边缘停车 + 隐藏 Space | Spool 模型更严格，保持 |
| 能力刷新 | 事件触发一次性闩锁，无 TTL | 事件 + 对账重试 | 不复制一次性闩锁 |
| 动画代理 | 静帧/色块/残影 | 原生窗口 frame 投影 | 近期不做 |

### 5.1 后续政策决定

保留既有准入范围：`src/window_policy/admission.rs` 仍接收
`AXStandardWindow`、`AXFloatingWindow`、`AXDialog`、`AXSystemDialog`，并要求窗口样
证据。2026-10-24 采纳的后续政策只改变自动平铺资格：

- 无显式规则时，只有 `AXStandardWindow` 自动进入 strip；
- 其他 subrole 保持 Tracked/Floating；
- 显式 `floating=false` 或手动 tile 仍可请求平铺，但必须通过能力判断；
- subrole 未知时 Defer，不把未知当成标准或非标准。

相应更新已经落在：

- [窗口准入与平铺规则](../WINDOW_POLICY.md)；
- 文中“是否管理”和“tile-versus-float”两张 mermaid 决策图；
- 相应的 policy 测试；
- `src/window_policy/layout.rs` 与 `WindowProperties` 的默认布局判定。

### 5.2 约束接缝已经存在

`src/ecs/layout_intent.rs` 已定义：

- `WidthConstraint::Interval`；
- `WidthConstraint::Unsupported`；
- `native_width_constraint(min, max, padding)`；
- “保留原始 intent，只派生 effective width”的投影逻辑。

当前缺口是可信数据源与来源区分。项目自己的调研
[SIP-on 私有 API](sip-on-private-api-2026-09-17.md) 已记录
`SLSWindowIteratorGetConstraints` 可跨进程读取第三方窗口约束，并给出了哨兵值、
当前尺寸夹取和全零含义的实测限制。

接入前必须处理：

- `100000x100000` 是无上限哨兵，不是真实列宽；
- 全零可能是“没有约束包”；不能据此推导统一的 `Unsupported` 结论；
- `min` 可能被当前尺寸夹住，存在低报；
- `cur` 是发布时快照，不是实时 frame；
- 约束更新时机和缓存失效尚未验证。

P0 修正说明 Trellis 至少维护 floor 和 refusal cap 两套写后学习约束，另有浮窗专用
下限字段，并不读取系统声明的 min/max。这不能证明声明值无用；它说明声明值不能单独
充当能力真相。Spool 若接入 SkyLight 约束，应把它视为一种有来源的观察，并与写后稳定
结果、用户意图分开记录。当前 `WidthConstraint` 只有区间/Unsupported，没有来源和
新鲜度；真正实现前需要先补能力快照。

`WidthConstraint::Interval` 的上下端正好能表达 floor/ceiling，方向是对的。两类约束应
分别进入布局：

- floor 让当前列至少达到窗口可接受的最小尺寸，否则与下一列重叠；
- ceiling 让窗口无法达到请求槽宽。Trellis 保留槽宽并在槽中居中；Spool 可选择同样
  留缝，或收缩有效槽宽。前者更稳定，后者更紧凑，需要单独决策。

## 6. 建议的概念模型

在改动代码前，先把三个问题拆开命名：

| 概念 | 回答的问题 | 典型输入 |
| --- | --- | --- |
| Tracked Window | Spool 是否知道并观察它？ | 有效窗口 ID、role/subrole、父关系、窗口样证据 |
| Auto-tile Eligibility | 没有显式规则时，它应否自动进入 strip？ | subrole、用户规则、特殊情况 |
| Layout Capability | 本次目标能否执行？ | movable、resizable、min/max、未知状态、当前 native 条件 |

不把三者压成一个 `floating` 布尔值。这样：

- 非标准窗口仍然可查询、聚焦、显示在 Bar；
- 用户仍可显式请求把某个 dialog 纳入布局；
- 能力未知时保留身份并等待，而不是永久浮动或错误平铺；
- 固定尺寸窗口不会占一个永远填不满的列槽。

## 7. P0 修正之后的证据状态

### 已完成

| 问题 | 结论 | 对 Spool 的影响 |
| --- | --- | --- |
| 标准窗口判定 | `probe` 要求标准 role/subrole、AXSize 可写、>=120×80、非最小化/全屏 | 可据此改变 Auto-tile Eligibility |
| 固定尺寸识别 | 写 frame 后读回；floor、cap 与浮窗下限路径分开；无 fixed 标志 | 写后验证必要，但阈值不是契约 |
| `probedMinimums` | 每窗口写后学习；lowerMinimum 改平台最小尺寸并触发重排 | 可借鉴实测约束与来源，不复制字段模型 |
| `constrained` | 读 cap 与 cap-valid；cap 存在时 `min(target, cap)` 后居中，不改列宽 | floor 改列宽，cap 可居中留缝 |
| `held` | 内部布局分配记账，不隐藏 | 不应进入 Visibility 状态机 |
| 隐藏入口 | parked 由目标矩形是否等于 parkFrame 派生，`writeTargets` 写 `+0xd0` | park 是布局结果，不是另一套隐藏命令 |
| 能力刷新 | 一次性闩锁；`windowBecameDockable` 置脏，`toggleDocked` 消费 | Spool 需要可失效能力快照和明确 dirty transition |
| 四维状态 | Trellis 用矩形 + 标志压平，保留 dock spot | Spool 显式状态更清晰，但要定义冲突规则 |

### 仍待确认

1. **停车目标由谁生成**：`writeTargets` 只判断目标是否等于 `parkFrame`；还需确认
   `parkOutOfViewSmall`、squeeze 或用户动作在哪里把目标改成停车矩形。
2. **`probe` 的 18 字符布尔属性**：名称和用途未解码；它可能影响窗口级 dockable 之外的
   分类，需要在实现前确认。
3. **写回调的 parking/learn 位标志**：`param_11` / `param_12` 与两个参数的映射未确认。
4. **浮窗下限 `+0xb0/+0xb8` 的读取方**：目前只定位写入，未定位浮窗布局算法如何使用。
5. **`offers` 的来源**：谁触发一次性 `recheckDockable`，以及能力变化后 `+0x78` 的消费
   是否覆盖已浮动窗口。

## 8. 建议实施顺序

### 阶段 A：只增加可观测性，不改行为

为每个 admitted window 记录：

- role / subrole；
- movable / resizable 的三值状态；
- min/max 是否已知及其来源；
- 当前 policy decision 与原因；
- frame 读回是否出现稳定约束。

先用真实窗口样本验证分类，再改变默认平铺资格。重点采集 `AXStandardWindow`、
`AXFloatingWindow`、`AXDialog` 以及 `AXSize` 可写但拒绝目标尺寸的标准窗口。

### 阶段 B：策略切片

报告已经给出 Trellis 的完整自动平铺谓词，可作为 Spool 的策略输入。建议采用：

- 只让 `AXStandardWindow` 自动进入 strip；
- 继续把非标准窗口作为 Tracked/Floating，而不是复制 Trellis 的“完全不建模”；
- 不直接采用 120×80 阈值，先采集 Spool 自己的小窗口样本。

若落地，需要：

1. 更新 `docs/WINDOW_POLICY.md` 和两张决策图；
2. 明确显式规则的优先级；
3. 添加标准、非标准、固定尺寸和能力未知测试；
4. 保持 Floating 仍是 Tracked Window。

### 阶段 C：约束切片

把可信约束接入能力快照，再由 `WidthConstraint` / stack height 派生有效目标：

- 原始宽度意图不变；
- 有效列宽/高度取约束后的值；
- 目标达到时标记 constrained realization；
- 约束未知时不从一次失败反推永久限制；
- 区分“系统声明值”和“Spool 写后实测值”，两者都不能无条件覆盖用户意图。
- 不新增 `fixed` 状态；固定尺寸是 floor/ceiling 组合的结果，不是另一个事实源。

2026-10-24 已落地宽度与高度约束：WindowServer outer-frame range 在准入时读取并
每 2 秒批量刷新；宽度进入列级 `native_constraints`，高度进入 stack item
constraints。原始 `WidthIntent` 与 Custom height shares 保持不变。Balanced stack
与每列纵向 offset 已按 [ADR 0022](../adr/0022-columns-are-vertically-scrollable-content-surfaces.md)
接入。手动纵向滚轮、按滚动方向继承焦点、gesture 期间抑制自动 reveal，以及结构变化
后的双轴 reveal 也已接入。屏幕四边 hotzone 已作为标准 focus 输入接好；任意用户声明
的 clickable sliver/custom hotzone 仍属于后续输入切片，不拥有布局或 native identity。
真机尺寸、滚动、hotzone、隐藏 Space 与 fullscreen 恢复结果见
[2026-10-24 acceptance](../reviews/column-sizing-and-scrolling-live-acceptance-2026-10-24.md)。

两类约束的 Spool 取向已经比较清楚：floor 必须参与有效布局，否则超宽窗口会压住下一
列；ceiling 有“保留槽宽并居中”与“收缩有效槽宽”两种合理表现。前者更稳定，后者更
紧凑，建议先在 ADR/设计记录中明确，再编码。Trellis 已经证明 floor 不是靠事后居中
解决的。

### 阶段 D：新窗口与隐藏

`held` 已经确认与可见性无关，不需要为它增加隐藏状态。Trellis 的完整
squeeze/cover/park 调度仍未证实；Spool 当前的原生 visibility、边缘停车和隐藏 Space
模型更明确，暂不改成“矩形 + 标志”的扁平模型。若以后引入能力降级，必须先定义
物理现实与显式意图冲突时谁赢。

## 9. 验收要点

策略变更至少需要覆盖：

- 非标准窗口的跟踪、默认 float 和 explicit rule 行为符合最终选择的政策；
- 显式 `floating=false` 可改变自动平铺偏好；
- 但 `movable=false` / `resizable=false` 仍拒绝进入布局；
- 能力未知时 Defer，不把未知当 false；
- 不可写尺寸的窗口不产生布局写入，未知能力保持 Defer；
- 可写但固定尺寸的窗口在有限尝试内收敛到 Floating/受限诊断，不无限重试；
- 最小宽度大于列宽时，按选定模型要么派生有效列宽，要么记录明确可接受的重叠/缝；
- 写后稳定不一致能收敛到 constrained 诊断；
- 2/24 px 不是 Spool 的隐含契约，除非另有 ADR 明确采用；
- 隐藏 Space 中的列宽/高度意图仍可保留并在条件满足时落位；
- 停车状态与普通布局写入互斥，且不影响 LayoutStrip 结构。

## 10. 相关文档

- [窗口准入与平铺规则](../WINDOW_POLICY.md)
- [TrellisWM 八问实证报告](trelliswm-eight-questions-2026-10-24.md)
- [TrellisWM P0 尺寸语义修正](trelliswm-p0-corrections-2026-10-24.md)
- [窗口平铺策略：yabai、AeroSpace、Rift](window-tiling-policy.md)
- [窗口准入规则综合](window-admission-rule-set-2026-09-18.md)
- [SIP-on 私有 API](sip-on-private-api-2026-09-17.md)
- [ADR 0006：声明式状态驱动窗口管理](../adr/0006-declarative-state-driven-window-management.md)
- [ADR 0007：显式意图所有权与有界实现](../adr/0007-explicit-intent-ownership-and-realization.md)
- [ADR 0011：实现结局与对齐](../adr/0011-realization-outcomes-and-alignment.md)
