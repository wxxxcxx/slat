# 窗口准入与平铺规则

决策日期：2026-09-06。更新日期：2026-10-28。本次重构的行为契约，不代表已部署或完成真实桌面验收。

## 路线

保留现有 AX 操作和 WindowServer/Native Spaces 观察后端，统一策略，不增加注入、SIP 调整或另一套私有控制后端。

- 参考 AltTab/DockDoor 的“发现、身份、视图过滤分离”，不照搬切换器的最终显示列表。
- 参考 yabai 等项目区分 tracked 与 tiled；当前 strip 需要移动和双轴缩放，不采用“大固定窗口也平铺”的尺寸阈值。
- 自动平铺资格默认只给 `AXStandardWindow`。`AXFloatingWindow`、`AXDialog` 和 `AXSystemDialog` 仍可被跟踪为 Floating；显式 `floating=false` 规则可以请求把它们纳入 strip，但仍须通过移动/缩放能力判断。
- **窗口用途不是核心分类依据。** “设置页、工具窗通常浮动”属于可编辑用户规则；可写的设置窗不因名称或用途被核心禁止平铺。
- 结构事实与能力限制不能通过偏好覆盖。菜单不是独立窗口；`floating=false` 不会让不可写的 AX 属性变得可写。

研究依据见[准入比较](research/window-exclusion-policy.md)、[平铺比较](research/window-tiling-policy.md)和 [TrellisWM 对照](research/trellis-wm-layout-and-visibility-2026-10-24.md)。研究保留重构前快照，当前实现以本文为准。

## 独立决策

| 问题 | 当前处理 | 不应混淆 |
| --- | --- | --- |
| 应用是否可能有窗口 | Regular、Accessory；明确 bundle 的 `track=true` 可扩大进程观察范围 | Accessory 不等于默认 float |
| 是否跟踪具体窗口 | 有效 AX 窗口 ID、role/subrole、已知父关系、准入规则 | 无截图、不能 resize、不可见不等于应忽略 |
| 默认布局意图 | 既有恢复语义、用户规则；标准窗口无偏好时尝试 tile，非标准窗口默认 float | Settings 标题不是核心用途分类 |
| 此刻能否执行 | backend 能力，加已有可用性、全屏、可见性和 Space 迁移保护 | AX 报错不等于永久不支持 |

Floating Window 仍是 Tracked Window，参与现有查询和聚焦流程，不占 strip 栏位。窗口身份与导航视图应否显示它仍是两个问题。

方向、首尾、编号和上一/下一平铺窗口导航共享 `Windows::navigable_strip` 投影：过滤不可用、隐藏和浮动项，保留 Stack/Tabs 结构。原始 `LayoutStrip` 中为恢复保留的旧身份不能阻塞导航，也不能为了修复导航而直接删除。浮动导航仍使用当前 Space 的可见浮动候选。`spool::navigation=debug` 记录焦点快照、原始成员、投影成员及方向导航目标，便于对比命令所见状态。

新平铺窗口落在**插入前的焦点窗口所在列的紧后**，作为独立新列；没有可用锚点时落在所属 Space 的最后一列。锚点是「插入前的焦点」，不是「此刻的焦点」：macOS 常常在 Spool 落位之前就把焦点交给新窗口，所以锚点在入列前一刻由 `triggers::entry_placement` 解析，新窗口永远不能当自己的锚点；还没进条带的平铺窗口不会写入焦点历史，因此历史里最新的一条就是它顶替掉的那个窗口。焦点落在 Stack 或 Native Tabs 的某个成员上时，锚点是**整列**：新列排在该列所有成员之后，原列的成员、选择与权重都不变。没有焦点、焦点是浮动窗口、焦点属于其他 Space、焦点已不在该条带、或应用启动正在批量恢复初始窗口时，回退到最后追加。同一批次的多窗保持系统创建顺序：第一个按插入前焦点落位，其后每个排在前一个已落位的窗口之后。这一条对**所有**进入布局的窗口相同——新开的、取消浮动的、恢复最小化的、退出全屏的——它们的落点都由同一个入口 `layout::enter_layout` 按调用方传入的 `EntryPlacement` 决定，布局层不读焦点。显式 `index`、离开前的列号、以及窗口当前所在的框仍不参与定位。浮动窗口不参与列插入。入列仍是一次结构变化：条带随即把焦点窗口按 `position_mode` 滚入视口；没有焦点时把偏移夹进范围。Space 刚激活的那一帧是唯一的例外：那一帧不发起 reveal、也不把偏移夹进范围，因为此时聚焦仍是上一个 Space 的、列宽可能尚未落定；之后的 reveal 只在当前活跃 display 的活跃可见 Space 上写入，且只在焦点变化是用户意图时写入：纯 Space 切换（键盘 / 手势 / Bar）带过来的焦点是 Space 自己的焦点迁移，只更新状态，不写偏移也不起动画，Space 回到离开时的偏移；用户点击另一个 Space 里的窗口返回时，这次点击是明确意图，该 Space 真正活跃后按点击的那一列 reveal 一次（[ADR 0035](adr/0035-one-reveal-one-target.md)、[ADR 0036](adr/0036-active-visible-space-gates-reveal.md)）。落点是结构决定，不改变 Stack / Tabs 语义，也不改变新列的默认 intent、聚焦或 reveal 行为。见 [ADR 0033](adr/0033-focused-column-insertion.md) 与 [ADR 0017](adr/0017-the-strip-is-a-scrollable-surface.md)。

## 准入契约

1. AX 必须给出有效窗口 ID。物理 surface 本身不自动产生可控制窗口。
2. `track=false` 排除匹配窗口。`track=true` 可放行非标准 subrole、以及 role 与窗口不符的元素，但不能放行已知非窗口角色（菜单、菜单项、sheet、drawer、按钮、滚动区）或已确认附属于另一个窗口的条目。
3. 默认接收 `AXStandardWindow`、`AXFloatingWindow`、`AXDialog`、`AXSystemDialog` 四个 subrole，**并且**要求窗口样证据：关闭或最小化按钮至少存在一个，或 AXPosition 与 AXSize 都明确可写（无边框但可移动可缩放的窗口）。四个 subrole 的差别在自动平铺资格：只有 `AXStandardWindow` 无显式偏好时默认进入 strip；其余保持 Tracked/Floating，显式 `floating=false` 仍可请求纳入。
3.1. **subrole 单独不构成窗口**（2026-09-17）。macOS 自己的面板也会回答这四个 subrole 之一：控制中心的面板（`com.apple.controlcenter`，CG 层 22，656×967）就是如此，它没有关闭/最小化按钮、也不可移动不可缩放，却被旧判定直接 `Track` 并当成一个浮动窗口管理。现在窗口样证据对**所有** subrole 路径生效：明确缺失 → 排除；读取失败 → 暂缓（失败不等于没有）。显式 `track=true` 仍然单独决定。标题**不作为**证据——控制中心的面板本身就有标题。
4. 已确认 AXParent role 为 `AXWindow`、`AXSheet`、`AXDrawer` 时，不另建独立跟踪项。父属性不可用不等于已证明是子窗口：以 AX 窗口列表为基础，不把缺失父属性作为全局否决条件。
5. role/subrole 读取失败与实际返回非标准值不同。元数据或必要规则匹配尚未确定时暂缓准入；应用 inventory 保留原始身份供核对，不把它当作窗口销毁。**单个元素的 role 读不到不再使整个应用 inventory 失败**（2026-09-17）：读不到是未知，未知由策略分层处理，不是对应用的否定。
6. **role 是证据，不是门槛**（2026-09-17）。窗口与系统表面的区分由 subrole + 窗口样证据承担；role 只在一处作为否决——AX 规范为菜单/sheet/drawer/控件保留的那几个角色（`AXMenuBar`、`AXMenu`、`AXMenuItem`、`AXMenuBarItem`、`AXSheet`、`AXDrawer`、`AXButton`、`AXScrollArea`），这些即使 `track=true` 也不放行。其余 role（含与窗口不符的值）交给 subrole 与证据判。起因：Emacs 30 把它的 frame 报成 `AXTextField`（上游 bug#77062），旧规则在清单与准入两处硬性要求 `role == AXWindow`，于是 Emacs 的窗口存在、证据齐全，却始终 `window_count: 0`。
7. **窗口服务器说了算**（2026-09-18）。前面几条都是 Accessibility 侧的事实——**应用对自己的描述**。macOS 的系统面板（Spotlight 的面板、控制中心的面板）会把这些描述报得和真正的无边框应用窗口一模一样：`AXWindow` + 一个窗口 subrole + 父为应用 + 无任何红绿灯 + 可写的 frame。区分它们的是窗口服务器侧的两份列表：该 Space 的**呈现列表**（`presentation_windows_in_workspace`）与**窗口列表**（`windows_in_workspace`）。两者都不包含这个 surface（且该窗口不是全屏、不是最小化）时，它就不是窗口：不纳入、不建实体。两份列表只要有一份读不到就是未知，未知**不否决**（刚接上显示器的窗口不能被当成不是窗口）；列表未覆盖该窗口所在的显示器时同样不否决。

**窗口服务器的答案描述的是 surface 的当前状态，而我们的写入会改变它**（2026-09-18 实测）：老版本在把 Spotlight 面板当平铺窗拉尺寸的过程中，它的记录从 `attributes 0x0 / tags 0x2003000d0002 / 640×467` 变成 `attributes 0x2 / tags 0x2003000d2022 / 640×56`，并进入呈现列表——也就是说，一旦误纳管并写过几何，它看起来就越来越像一个正常窗口。因此这条否决之外还有一条**不随我们的写入移动**的判据：应用自己声明为**系统对话**（`AXSystemDialog` / `AXSystemFloatingWindow`）**且没有任何系统 chrome** 的元素，一律不纳入。真正的系统对话框（认证、权限授权）会带按钮，因此不受这条影响。

条目 7 与前面几条的差别很重要：1–6 是准入**证据**（有则可能纳入），7 是**否决**（窗口服务器说不是窗口就一定不纳入）。两者的实现位置也不同：证据在策略模块（`src/window_policy/`），否决在漏斗（`src/ecs/triggers.rs` 的 `collect_spawn_candidates`，那里才有 `WindowManager` 与 Space 列表）。因此下列情况仍需要用户规则（已知偏差）：**无边框且不可移动/不可缩放的窗口**——它在窗口服务器列表里，但 AX 侧没有任何正面证据，策略层就把它排除了。

上述契约在代码里的判定路径分两套流程，见下面两张图（mermaid 源码就地维护；改动本节契约或下面的判定顺序时，同一次改动里同步改图）：**是否纳入管理**（候选来源、规则 / role / subrole / 窗口样证据、漏斗）与**平铺还是浮动**（规则 `floating`、标准窗口资格、能力可写性、落位）。

```mermaid
flowchart TD
    S["候选：路径 1 启动 / 新应用，路径 2 AXCreated 通知，<br/>路径 3 周期对账清单，路径 4 分步发现"]
    S --> E["读证据：窗口号 → role / subrole / title / parent_role<br/>→ chrome 按钮 → AXPosition / AXSize 可写性"]

    E --> G0{"规则元数据读全了吗 ?"}
    G0 -->|"未读全"| DEF["本轮不纳入<br/>下一轮重新判定"]
    G0 -->|是| G1{"规则 track == false ?"}
    G1 -->|是| REJ["不纳入管理<br/>（判定不是窗口）"]
    G1 -->|否| G3{"结构化否决 ?<br/>role 是已知非窗口角色（菜单 / sheet / drawer / 按钮 / 滚动区），<br/>或 parent_role 已确认属另一个窗口"}
    G3 -->|"role 读不到"| DEF
    G3 -->|"是（即使 track=true）"| REJ
    G3 -->|"否"| G2{"规则 track == true ?"}
    G2 -->|是| OK
    G2 -->|否| G4{"subrole 或回退路径成立 ?<br/>标准 subrole，或非标准 subrole + 父级 AXApplication<br/>+ 几何 / 屏幕面 + 窗口样证据"}
    G4 -->|"读不到"| DEF
    G4 -->|"否"| REJ
    G4 -->|"是"| G5{"窗口样证据：关闭或最小化按钮存在，<br/>或 AXPosition 与 AXSize 都明确可写 ?"}
    G5 -->|"读不到"| DEF
    G5 -->|"两者都没有"| REJ
    G5 -->|"有"| SYS{"声明是系统面板吗 ?<br/>subrole 是 AXSystemDialog / AXSystemFloatingWindow<br/>且没有任何系统 chrome"}
    SYS -->|"是"| REJ2
    SYS -->|"否"| SRV{"窗口服务器把它当窗口吗 ?<br/>在该 Space 的呈现列表或窗口列表里<br/>（未覆盖 / 读不到 / 全屏 → 不否决）"}
    SRV -->|"不是"| REJ2["不纳入管理<br/>窗口服务器未把它算作窗口"]
    SRV -->|"是"| OK["准入通过：Track<br/>自动平铺资格见下一张图"]

    OK --> F{"漏斗：CG 会话有同 id 且 pid 一致 ∧ 属于该应用<br/>∧ 已发布或已呈现 ∧ incarnation 唯一 ∧ 尚未跟踪"}
    F -->|"不过"| DEF2["本轮不纳入<br/>下一轮重新判定"]
    F -->|"过"| MGT["纳入管理<br/>平铺还是浮动见下一张图"]
```

### 非标准窗口兜底（2026-09-08）

在上述标准准入之外，非标准 subrole 的 `AXWindow` 可通过通用证据纳入，不按 Finder bundle、标题或 `Quick Look` 字符串开特例：父级明确为 `AXApplication`，AX 位置有限、尺寸有限且为正，WindowServer 当前屏幕列表中存在同 ID 的正常层或原生浮动层（layer 0 / `kCGFloatingWindowLevel`）、正 alpha surface，并且 AX 关闭或最小化按钮至少存在一个。按钮不存在与通信失败分别记为否定和未知；缺少必要证据则暂缓，不猜测可交互性。

兜底窗口携带默认浮动偏好，参与既有查询、Bar 与焦点表达，不占 strip 栏位。显式 `floating=false` 或手动平铺可覆盖此偏好，但不能绕过移动/缩放能力。`track=false`、非窗口控件、已知附属窗口仍不能通过按钮兜底放行；显式 `track=true` 保留原有语义。

AXWindows 枚举与分步补充发现共享判定；**窗口 chrome（关闭/最小化按钮）与移动/缩放能力对每个候选都读取**（判定需要它们区分窗口与系统表面），其余附加属性仅对需要兜底的候选读取，每步至多一次同步 AX 调用。屏幕 surface 只用于新兜底身份的准入，不是窗口存活规则：已跟踪窗口后续隐藏、最小化或短暂丢失属性时，仍通过原始 AX 身份进行生命周期对账。首次发现时不在屏幕上的非标准窗口需等到可见后再纳入。

这不是 DockDoor 最终显示过滤器的完整移植，也不改变原生窗口层级；漂浮预览仍可见时的遮挡须另做真实桌面验收。

原生 Space 枚举另补充独立浮动 surface：候选必须已经由对应 Space 的原生列表返回、无原生父窗口、有窗口属性与浮动标签，再由 CoreGraphics 确认浮动层、正 alpha 和有效身份。此步骤只补足旧普通窗口标签过滤漏掉的成员，不直接授予跟踪资格，也不猜测当前 Space。每次 Space 枚举有此类候选时至多增加一次 CoreGraphics 列表读取。2026-09-08 现场 Quick Look 的 `parent=0, attributes=0x2, tags=0x1000c2802` 属于 Space 1，但旧过滤返回 false。

现场验收还覆盖关闭和重新打开：窗口 325 关闭后从可见状态移除，重开后以 `floating=true` 再次投影。焦点可能先于准入到达，因此此前记录为 Untracked 的同 ID 后续出现 tracked entity 时必须重验；对账不选择不可用的旧实例，并优先匹配当前确认的实例。已确认 Finder 原生焦点和 Spool 焦点均能指向 325。这里验证的是目标选择和生命周期，不等于所有多显示器、后台浮动预览遮挡或动画场景均已验收。

AX 列表和私有 WindowServer 列表提供互补发现证据。后者为空或失败不再否决前者；补找窗口按 ID 差集计算，不用数量相同代替身份相同。已启动但暂时无窗口的应用保留观察，后续由通知和 inventory reconciliation 发现窗口，不再因五秒内没有窗口而清理应用。

**应用可观察不等于已经就绪。** 初始扫描和后续启动统一经过 `Process::ready()`：等待 `isFinishedLaunching`，再检查可观察策略或显式强制规则。初始扫描中未就绪的进程转为待启动状态，保持观察就绪变化，但不提前创建 AX Application。不会按辅助进程名字建立隐藏黑名单，也不会因此排除已就绪的菜单栏应用。

## 能力契约

| 输入 | 无显式 float 时的结果 |
| --- | --- |
| subrole 不是 `AXStandardWindow` | float，原因 `NotStandard`；仍保留跟踪 |
| subrole 读取失败 | defer，保留身份并有界重试 |
| AXStandardWindow，AXPosition、AXSize 均明确 settable | 可以尝试 tile |
| AXPosition 明确不可写 | float，原因 `NotMovable` |
| AXSize 明确不可写 | float，原因 `NotResizable`，不区分大小窗口 |
| 没有明确不支持，但至少一个能力读取失败 | defer，保留身份并有界重试 |
| 用户规则 `floating=true` | float，无须证明 tile 能力 |

settable 不保证任意尺寸可达。明确返回 attribute unsupported 也归为当前 backend 不支持，而非通信失败。写入继续经过现有几何事务和读回机制，处理应用钳制、部分成功与有界重试；不会为了分类偷偷试改尺寸。

初始未知状态复用 `WindowDefaultsPending`：暂以 Floating 投影留在 strip 外，快速尝试后冷却重试，不把未知结果提交成永久默认浮动。手动 tile 时未知则保留 `RetilePending`，五秒后重试；再次切换会取消待完成的请求。明确不支持时拒绝本次 tile，保持 float，用户可在应用状态改变后重试。

自动布局资格与物理能力分成两步：只有标准窗口在没有显式偏好时自动进入 strip；非标准窗口仍可跟踪为 Floating。显式 `floating=false` 或手动 tile 可覆盖自动浮动偏好，但必须通过物理能力检查，不能绕过不可移动/不可缩放限制。

**原生尺寸约束单独观察**（2026-10-24）。Spool 在窗口准入时读取 WindowServer 的
outer-frame min/max，并每 2 秒批量刷新一次。声明约束不改写 authored intent：

- 列的 `WidthIntent` 仍保持原值；native floor 抬高有效列宽，ceiling 收窄有效列宽；
- stack item 的 height intent/weight 仍保持原值；native floor 抬高有效高度，ceiling
  压低有效高度；
- 无约束包、读取失败或约束变化不会覆盖用户意图；同一有效 native surface 上的读取失败
  保留上一次可用观察，从没有可信观察时保持 `Unknown`；
- `KnownUnbounded` 是 native 的明确声明，不等同于读取失败、缺失记录或 `Unknown`；
- 同一 stack item 的多个成员按当前 surface/incarnation 合并约束，floor 取最大值、
  ceiling 取最小值；未知成员不能被当作无界，合并后 `min > max` 时投影 blocked，不提交
  旧目标。native surface/incarnation 或 Space handover 改变后，旧约束立即失效并等待新值。

**列是纵向可滚动内容面**（[ADR 0022](adr/0022-columns-are-vertically-scrollable-content-surfaces.md)）。
stack 的有效高度之和是 column content height，可以大于或小于 viewport。`Balanced`
是新列默认策略：在共同可行区间内尽量等高，必要时扩大 content height 并滚动；无法
等高时使用 bounded allocation 并标记 constrained。手动高度调整切到 `Custom`，保留
raw shares；`space layout equalize` 回到 `Balanced`。普通新窗口仍作为新列加入，不
重排已有列。`stack_balance_on_enter=false` 让新列从 Custom 开始。

每列保留独立纵向 offset，焦点变化和会把焦点 item 移出列视口的结构变化都做
列内 reveal；水平 `StripOffset` 仍是整个 strip 的唯一横向 offset，横向目标只由
`apply_reveal` 从 published 列投影推导、经唯一 clamp 入口写入。显式 reveal
同一批命令里同时校正横向 strip 与焦点列：`Center` 在纵轴也居中，其余 mode 都退化为
最小可见移动，已经完整可见时不写 offset。声明 max 允许内容短于 viewport，此时不
为了填满而越过 ceiling。Display 短暂断开时有效 offset 保留；重新接入后只按新
viewport clamp，不无条件归零。

手动纵向滚动拥有该次 gesture 期间的 offset。焦点 item 完全离开目标 viewport 时，
焦点转给滚动方向上最近的可见 item；仍有部分可见时不转移。`ColumnScrolling` 在
gesture 期间抑制自动 reveal，避免焦点变化把手动滚动拉回。parking 和横向离屏存在
只使用 visible sliver（[ADR 0025](adr/0025-visible-sliver-parking.md)）；不隐藏、
不最小化、不 order-out，也不要求关闭 SIP。屏幕边缘的点击首先交给 native window；
点击 sliver 走普通 focus/reveal，把目标滚回视口。列、Stack 与 Column Tabs 导航只由显式
命令、键盘绑定或 Column Tabs Bar 的点击负责，不存在屏幕边缘输入截获层。

写后读回继续负责验证目标是否真正实现。声明约束不能替代回读，也不能把一次失败反推成永久限制。

**整屏资格、sticky floating 与 Column Tabs 命令**（[ADR 0024](adr/0024-tiling-eligibility-floating-and-deck-commands.md) 设计，现称 Column Tabs：[ADR 0026](adr/0026-column-tabs-vs-native-tabs.md)；本机验收仍未完成）。

平铺资格使用窗口所属 Display 的完整可用 viewport（扣除菜单栏和 Dock），不是当前列槽、列高或 Stack 内容区。**只有原生最小高度大于 viewport 才拒绝平铺**；原生最小宽度溢出是合法列宽，由 strip 的横向滚动承接，不进入 TooLarge、不 floating、也不进入 PendingSize（[ADR 0046](adr/0046-horizontal-overflow-does-not-float.md)）。轴投影仍使用同一套 checked `AxisFit`：`native min > available` 是 `Oversized`，`native max < available` 是 `Slack`，`min > max` 是 `Conflict`；写后读回失败属于 realization failure，不能反标 `Oversized`。padding 从 native 到 slot 只换算一次；请求、available、合并约束和 effective 都先按中点远离零舍入到 `i64` 点，再以 checked arithmetic 比较和提交。只有原生观察缺失、malformed 或不可用才是 `Unknown`；negative padding、非法尺寸、溢出或最终 frame 转换失败是 `Unrepresentable` 并进入 `PresentationBlocked`，绝不使用 `saturating_add` 静默钳边界。`KnownUnbounded` 是独立 variant，不是 `i64::MAX`。

同一 stack item 的多个 native tab/window 按当前 surface/incarnation 分轴合并约束：floor 取最大值、ceiling 取最小值。最终规则是逐 member、逐轴先检查已 checked 的 `min > viewport`；**只有高度轴**上任一 member 已确认 `min_height > viewport.height` 时整项 TooLarge，即使同轴 sibling 仍是 `Unknown`，也仍以已知高度证据拒绝。宽度轴不参与 TooLarge；但它的 `Conflict`、`Unrepresentable` 和 `Unknown` 仍按原优先级处理。局部 `Conflict`/`Unrepresentable` 始终优先；横纵都“超大”时 TooLarge 只报告 `TooLargeAxis::Height`。没有已知高度超大、但任一轴 `Unknown` 时 pending，不能把未知成员当作无界。

资格是 sticky 生命周期，不是每次证据变化都自动重排。新窗口没有可信尺寸时临时浮动并处于 `PendingSize`，首次 Eligible 后自动 Tiled；首次确认高度 TooLarge/Conflict 后 sticky floating。已 Tiled 窗口暂时 Unknown 时保持 Tiled 和最后 confirmed state，暂停依赖未知证据的新 effect；确认高度 TooLarge/Conflict 后移除 Stack membership 并转浮动，原列正常 reflow，不留 ghost slot。若焦点窗口被迫浮动，焦点继续留在实际窗口，selection fallback 不抢。浮动后恢复 Eligible 只进入 `FloatingFitRecovered`，语义是“可平铺但仍浮动”；只有用户 explicit retile 才尝试，成功默认作为新列，失败保留原因和实际窗口。**宽度溢出不触发这条生命周期**：窗口保持 Tiled 和 strip membership。

列在稳定后只派生 `Stack` 或 `Column Tabs`（纯 geometry 名称为 `TabsFill`）。stack 内容 `<= viewport` 时保持 `Stack`；只有所有 item 的**高度**都能单独 fit 且 stack content height 严格 `> viewport` 时才进入 Column Tabs。没有 `Column-Tabs-Oversized`：高度 TooLarge item 在进入列/Stack/Column Tabs 前直接浮动；宽度溢出的 item 正常进入列，列 `content_width` 至少等于其最小宽度，允许大于 viewport，并由 strip 横向滚动承接。不创建裁切假 frame，也不以 screenshot、minimize、order-out、隐藏 parking 伪装。Column Tabs item 请求窗口 viewport，受 native max 限制时取 max；width/height 各自小于可用区域时居中、等于时铺满，宽度大于可用区域时由列和 strip 承载。普通 Stack 采用从上到下 Flex，max 后剩余空间重分配，全组到 max 后空白留底部。

Column Tabs 只暴露离散 `TabsPrevious`/`TabsNext` 命令，以及按身份寻址的 `TabsSelect` 点击命令。command target 可以是当前焦点列，也可以是 pointer 命中的 Column Tabs 列；原始 roll、修饰键和“点击还是进入”属于配置绑定层，不是 Column Tabs 内建规则。未绑定普通滚动不切 Column Tabs、不抢焦点。全局默认 threshold + per-binding override 可配置且必须 finite `> 0`；达到阈值最多发一个命令，安全余量低于 threshold，一次大 delta 不跨多个 item。方向反转、移动列、切换 pointer target 或松开触发快捷键都清空累计，释放后的惯性不得继续触发。最终产品规则绝对 no wrap，首尾固定 `Clamp`；纯 planner 的 `Wrap` 仅用于非产品 API 测试，配置层不得暴露。pointer-target Column Tabs 命令成功后该列置前并取得焦点；当前焦点列命令保留该列焦点。transaction active、Mission Control/Exposé、非 Column Tabs、无 eligible 或边界都 no-op，不排队。


### Column Tabs 与 Native Tabs（[ADR 0026](adr/0026-column-tabs-vs-native-tabs.md)、[ADR 0027](adr/0027-logical-window-items.md)）

三个层次必须区分，代码里也各有名字：

- **逻辑窗口项**（`WindowItem`）= 上层布局唯一的有序条目。一个 item 可以只由一个 native window 支撑，也可以由一个 App 原生标签组支撑；这个 backing 差异只出现在平台身份/跟踪层。单窗口列就是“只有一项的列”，不存在单独的 Single 列模式。
- **Native Tabs** = macOS/App 自己的原生标签组，是**一个逻辑 item 的 backing 细节**，不是列类型、不是呈现模式、不是第三种 item。Spool 只呈现 App 当前选中的 representative；tab 切换只更新该 item 的 representative 与当前 facts（icon/title/native 约束），item 身份、数量、顺序、列宽 intent 和 Column Tabs selection 都不变。dormant tab 的 min/max 不并入 item 约束。
- **Column Tabs** = 列内容溢出时，每个逻辑 item 占满同一块窗口区域、同一时刻只有一个是 active/front 的呈现方式（旧名 Deck，代码前缀 `Tabs`）。`ColumnKind` 由 item 数量派生（一项 = `single`，多项 = `stack`），从不驱动布局分支。

**Tab Bar 几何契约。** 只有真正进入 Column Tabs 的列显示 Tab Bar；Stack 列（无论一项还是多项）没有 Bar。Bar 是**附加**的侧边 chrome：它不从窗口拿走任何宽度或高度，列在窗口内容旁边额外占用 Bar 宽度（[ADR 0045](adr/0045-column-tabs-bar-is-additive-side-chrome.md)）。宽度大于 viewport 只扩大列的横向 extent，不改变 Bar 的侧边、占满列高、图标带纵向滚动或点击语义（[ADR 0046](adr/0046-horizontal-overflow-does-not-float.md)）。

- `content_width` 只由列的宽度 intent 与窗口约束决定；`bar_width` 来自 `column_tabs.bar_width`，只在列呈现 Tabs 时占用，Stack 时为 0。两者之和 `column_extent = content_width + bar_width` 是列在 strip 上占用的宽度：列位置、strip 总宽度、横向滚动范围和 focus reveal 目标都按它计算；窗口 frame 只读 `content_width`。
- `bar_position = "left"`（默认）时 Bar 在左、内容紧接其后；`"right"` 时内容在左、Bar 紧贴内容右侧。两种情况 Bar 都占满列的整个高度，图标组在 Bar 高度内垂直居中；图标组高于 Bar 时从顶部开始并可纵向滚动。
- Bar 与窗口内容**不可能重叠**：两个矩形由同一个纯函数（`place_tabs_bar`）产生，内容是原样返回的矩形，Bar 是它旁边的一块。任何 frame 都不得画在 Bar 下面，任何 Bar 也不得压到相邻列的内容。
- Tabs 的 active/front 与所有 inert item 都用**完整的**列 viewport 高度计算 size 与居中：Bar 不再扣减高度。
- 整屏平铺资格按**完整 Display viewport** 判定，与 Bar 无关；只有最小高度溢出会形成 `TooLarge` / sticky floating，宽度溢出由列宽和 strip 横向滚动承接。
- Stack ↔ Tabs 切换只增减 Bar 宽度：Stack → Tabs 时列变宽、后续列右移，窗口内容宽度不变；Tabs → Stack 时只去掉 Bar 宽度，窗口不缩窄。
- `column_extent` 大于 viewport 是合法状态，由 strip 的横向滚动承载。focus/position-mode reveal 的目标是完整列 extent（[ADR 0047](adr/0047-focus-reveal-targets-column-extent.md)）；能放进视口时同时显示 content 与 Bar，放不下时按既有 `Visible` 边界规则选择可达边缘，不会生成不可能的全显位置。手动横向滚动仍可让 Bar 离屏，Bar 不享有“始终可见”的额外优先级；下一次 focus reveal 会把目标拉回整列。
- 只有真正无法绘制的情况才不画 Bar（`TabsBarSuppressed`：`NoBarWidth` / `NoContentWidth` / `Unrepresentable`）。窗口的 native 最小高度不再能抑制 Bar：Bar 不占高度，不存在高度冲突。这些情况不得升级成 `TooLarge`、不得浮动该 item、不得改写 authored intent，也不得生成 macOS 会拒绝的 frame。宽度大于 viewport 时 Bar 随整列 extent 留在 strip 上，可由横向滚动到达。
- Bar 位置/宽度热更新时，先重算列 extent 与窗口 frame，再呈现新 Bar；旧位置的 Bar 不得残留成可点击 overlay。新配置非法时保留旧配置（整份配置拒绝，不部分应用）。

**Bar 内图标带。** 图标纵向排列，每个槽是以 Bar 宽度为边长的方形单元；能容纳时整个图标组在 Bar 高度内居中，首尾留白相等；一项一个图标（Native Tabs 组只贡献其当前 representative 的一个图标）。当图标总高度超过 Bar 高度时，Bar 自己纵向滚动图标带：

- 滚轮在 Bar 上只滚动图标带，不切换 Tabs 项，也不产生 `TabsScroll`/`TabsSelect`。
- 滚动偏移在发布 plan 前 clamp 到 `max(0, bar_width × items − bar_height)`；plan 项数变少时偏移随之收窄。
- 绘制、tooltip 矩形、点击命中共用同一份纵向槽计算（`BarStack`），点击按滚动后的 y 坐标命中；滚出可见带的图标不可点击，最后一个图标之下的空白不是任何项。

**Tab Bar 交互。** Bar 是 Spool 自己的 AppKit overlay，不是被管理 App 的窗口，也不是屏幕边缘输入层：

- 每个"已展示且可见"的 Column Tabs 列一个无边框、非激活（`NonactivatingPanel`）、轻量半透明背景的 `NSPanel`；panel 只覆盖 Bar 矩形，因此 Bar 上的点击不会穿透到后面的窗口，Bar 之外的点击仍由 native window 接收。
- 图标数量等于该列**逻辑窗口项**数量（native tab group 只算一项），按 item 顺序等分整列宽度；每个图标使用该 item 当前 representative 的 App 图标与标题，native tab 切换只换 icon/title，不新增/减少 item。高度与图标大小来自配置；active item 有高亮，悬停提供窗口/应用标题 tooltip。
- 点击图标 = 直接选择该 Column Tabs item：更新 remembered selection、聚焦对应代表窗口并 raise，走既有 frame→focus 事务和 permit/stale generation 安全边界。普通点击不得只改 selection 而不 focus。
- 点击从 overlay adapter 经 Action/EventSender 进入 command admission，携带 `space_id`、`column_id`、`item_id`、`generation`（strip structure revision），**不携带屏幕坐标**；admission 用当前状态重新解析目标，过期 generation、目标列已非 Column Tabs、item 已不参与、Space 不属于该 Display 时都 no-op。
- Bar 只出现在对应 Display 当前可见、active 的 Space 上；Mission Control/Exposé、Space 不可见、列不再是 Column Tabs、窗口全部隐藏时移除或隐藏 panel。归属按 display id，不借用 `ActiveDisplayMarker` 猜另一块屏。
- 点击 Bar 不激活 Spool（非激活 panel），滚动事件仍交给同一个 scroll admission。

焦点与 raise 同样只作用于每个 item 的当前 representative：普通窗口和 native tab group 走同一条路径，不存在专门针对 native tabs 的分支。每列的稳定呈现状态与事务阶段正交：`Settled | Pending | Blocked` 描述最后呈现是否完整，`Selecting → Applying → AwaitingFrame → AwaitingFocus(optional) → Settled/Failed` 描述当前 generation 怎样执行。`Pending` 允许该 generation 的 bounded retry/readback 或 focus observation，但不启动新 target；只有 `Blocked` 统一冻结新的 frame、raise、focus 和 retry，并保留最后稳定的 native frames。每次 write 绑定 `PresentationGeneration`；viewport、constraint、participant、incarnation、selection 或 overview 变化会结束旧 generation，late readback/focus 不能完成新 generation。健康条件连续 250 ms 后才提交。

frame 写完后，同一 generation 的**第一次** probe-indexed sample 只要所有相关 member 位置都匹配，就发布 quick stable；若有 focus handoff，此时允许一次 raise/focus，不能等待 1 s/最终 checkpoint。后续 1 s/最终 checkpoint 只在后台验证已发布 generation；失败不隐藏、不突然回滚、不自动重试，保留最后可用 frame 与 confirmed focus，并进入诊断 Blocked/Failed，等待用户操作或新 generation。focus submission 仍以 `FocusCoordinator` 的 confirmed observation 为成功证据：每次 generation 至多提交一次，250 ms/1 s/5 s focus probes 之后未确认才进入 `PresentationUnconfirmed`；late matching confirmation 仍可直接确认。当前 pure presentation first-match 已满足快速发布部分，probe-indexed runtime API 与 background final verification 仍是 planned。

`ColumnSelection` 和每列 `Settled` 是列本地状态，可在没有全局 focus 时完成；`FocusedActive` 只由 confirmed native focus 决定。`IntentAuthority::Authored` 携带 owning edit/field，readback/retry 继续继承；`PresentationOnly` 只属于 Column Tabs 自动重排、selection、raise 或 constraint refresh，永远不得调用 width/height intent adoption、`align_column_width`、`align_stack_item_height`、`set_height_weight_for_alignment`、weight normalization 或 external adoption helper。真实 external resize/adopt 只能从稳定 observation ingress 建立新的 authored revision；Spool 自己的 write readback 不能伪造 external edit。Column Tabs 不改变 `LayoutStrip`、stack membership、native tabs、Balanced/Custom 或原始 weights。

列宽只由当前获准 tiling 的 items 决定，没有隐藏旧 width intent：`lower = max(MIN_COLUMN_WIDTH, item merged min)`；所有 item 都有有限 max 时 content upper = `max(item merged max)`，任一 `KnownUnbounded` / `KnownMinUnboundedMax` 当作“可到 100%”。`cap = viewport width` 是 **soft cap**：`upper = max(lower, min(content_upper_or_cap, cap))`；当 `lower > viewport` 时 upper/full_width/actual 至少等于 lower，不报 ConstraintConflict。`actual = clamp(current_actual, lower, upper)`，full-width 命令设 `actual = upper`。例：viewport 900、min 1000/max 1100 → lower=upper=actual=full_width=1000；viewport 900、min 300/max 1200 → upper/full_width=900；viewport 900、min 300/max 600 → upper/full_width=600。current 被压到 600 后，约束放宽也不能自动恢复旧 900；item max 小于列 actual 时保持 max 并在列内水平居中。`Unknown`/`Conflict`/`Unrepresentable` 不产生猜测宽度。宽度溢出是合法列；strip 使用真实 `content_width`/`column_extent` 计算列位置与横向滚动范围，不静默钳到 viewport。

透明窗口、Mission Control/Exposé、AX 枚举、命中测试与 z-order、多 Display Column Tabs routing 仍须真机验证；本文不把上述设计写成已部署行为。

浮动 `grid` 需要完整几何操作：能力未知时等待，明确受限时不执行 grid，保留当前 frame。固定窗口也不执行浮动切换时的装饰性缩放。

**无边框标准窗口默认浮动**（2026-09-18）。通过 subrole 门槛后，没有系统 chrome（既无关闭也无最小化按钮）的窗口起始就不占列——它是覆盖层或悬浮面板，把它放进一列会产生那种 63 像素高的"歌词条被平铺"的结果。`floating` 的三态在这里起作用：**不写** = 无边框则浮动；`floating = false` = 用户明确要求平铺，能力允许时照做（手动 `tile` 请求走的是能力判断，不受这条偏好否决）；`floating = true` 自然是浮动。读取失败（chrome 未知）不触发这条偏好，仍由能力决定。

平铺与浮动生命周期（准入图保持原有策略；本图只细化准入后的规则/能力/尺寸判定）：

```mermaid
flowchart TD
    M["窗口已纳入管理"] --> P0{"规则元数据读全了吗 ?<br/>rules.pending"}
    P0 -->|"未读全"| DEF["先按浮动占位<br/>挂 RetilePending，稍后重试"]
    P0 -->|是| P1{"floating：命中的规则写明了就用它，<br/>否则用准入给的默认偏好"}
    P1 -->|"true"| FR["Float Rule<br/>规则要求浮动"]
    P1 -->|"false（显式要求平铺）"| P2
    P1 -->|"未写明"| SN{"subrole 是 AXStandardWindow 吗 ?"}
    SN -->|"否"| FNS["Float NotStandard<br/>仍跟踪，但不自动入列"]
    SN -->|"读不到"| DEF
    SN -->|"是"| C0{"有系统 chrome 吗 ?<br/>（读不到 → 不适用，继续看能力）"}
    C0 -->|"没有，且没人明确要求平铺"| FN0["Float NoChrome<br/>无边框窗口不占列"]
    C0 -->|"有 / 读不到"| P2{"读能力：movable = AXPosition 可写，<br/>resizable = AXSize 可写"}
    P2 -->|"读不到"| DEF
    P2 -->|"movable 为假"| FN["Float NotMovable<br/>动不了"]
    P2 -->|"resizable 为假"| FZ["Float NotResizable<br/>缩放不了"]
    P2 -->|"两者都为真"| E0{"任一 member 局部 Conflict 或 Unrepresentable ?"}
    E0 -->|"Conflict"| EC["Float ConstraintConflict<br/>sticky"]
    E0 -->|"Unrepresentable"| EU["Blocked<br/>保留最后稳定布局"]
    E0 -->|"否"| E1
    E1{"任一 member 已确认 min_height > viewport.height 吗？<br/>即使 sibling 同轴 Unknown"}
    E1 -->|"是"| FT["Float TooLarge(Height)<br/>sticky；宽度证据不参与拒绝<br/>不入列 / Stack / Column Tabs"]
    E1 -->|"否"| E2{"任一轴仍 Unknown 吗？<br/>宽度溢出本身不算 Unknown"}
    E2 -->|"是"| FP["Float PendingSize / ConstraintsUnknown<br/>临时浮动，等待可信证据"]
    E2 -->|"否（Eligible）"| EW{"最小宽度 > viewport.width ?"}
    EW -->|"是"| TI["Tile 平铺，不浮动<br/>content_width ≥ lower，可 > viewport<br/>strip 横向滚动承接<br/>稳定后 Stack / Column Tabs"]
    EW -->|"否"| TN["Tile 平铺<br/>普通列宽 / Stack / Column Tabs"]

    FR --> AP["落位：placement::apply_placement<br/>同一决策写 Floating 与条带成员关系"]
    FNS --> AP
    FN0 --> AP
    FN --> AP
    FZ --> AP
    EC --> AP
    EU --> AP
    FT --> AP
    FP --> AP
    TI --> AP

    AP --> TRG[/"再次判定：默认值事务、配置/规则变化、SetFloating、<br/>取消浮动、可见性、Space 变化或 explicit retile"/]
    TRG --> L0{"本次判定与当前状态"}
    L0 -->|"Unknown（原 Tiled）"| LK["保持 Tiled 与最后 confirmed state<br/>暂停依赖未知证据的新 effect"]
    L0 -->|"Height TooLarge / Conflict（原 Tiled）"| FL["移除 Stack membership<br/>sticky Float；reflow 无 ghost slot<br/>焦点留在实际窗口"]
    L0 -->|"Eligible（原 PendingSize）"| TI
    L0 -->|"Eligible（原 TooLarge / Conflict 浮动）"| REC["FloatingFitRecovered<br/>可平铺但仍浮动"]
    REC -->|"explicit retile 成功：新列"| TI
    REC -->|"失败"| REC
    LK --> TRG

    style EU fill:#f8d7da,stroke:#842029
    style FT fill:#fff3cd,stroke:#664d03
    style EC fill:#fff3cd,stroke:#664d03
    style FP fill:#e2e3e5,stroke:#41464b
```

落位只有一个写入者（`src/ecs/placement.rs::apply_placement`，[ADR 0041](adr/0041-placement-is-one-fact-and-one-writer.md)）：上面每个 `Float*` 节点和 `Tile` 节点都只陈述一个 `PlacementDecision`（`Float` / `Deferred` / `Tile`），由它写 `Floating` 并把窗口移出所有 `LayoutStrip`，或在 `Tile` 时清掉这两项；入列仍由 `layout::enter_layout` 完成，因为进入哪一列是结构决定（[ADR 0033](adr/0033-focused-column-insertion.md)）。sticky demote 之后，默认值事务再次跑到该窗口时也不得把它塞回条带：`Tiling` 记录存在时仍按浮动落位，直到 explicit retile 撤销记录（[ADR 0024](adr/0024-tiling-eligibility-floating-and-deck-commands.md)）。因此 `Floating` 与条带成员关系不会同时成立，`Tiling` 记录也不会脱离它的 placement 单独存在。

## 外部几何：位移与尺寸编辑（2026-10-26）

平铺窗口的 geometry gesture 分成两类，只有一类属于意图编辑：

- **纯位移（Transient Tiled Move）**：`WindowGeometrySettling` 的稳定样本里宽高都没变，只有原点变了。这是临时位移，不是位置意图：`Position` 与 `DesiredWindowFrame` 保持条带仍然拥有的布局目标，只有 `PresentedWindowFrame` 跟随拖动，让回位动画从用户松手的位置开始。安静期结束时对同一个窗口触发一次 `WindowFrameReprojectionRequested`，Render 按未变的布局重新推导 target，Diff 于是把「当前 presented（拖动位置）→ target」交成一次非 snap 的 motion；同时插入 `WindowFrameMotion` 并清掉拖动期间为同一 target 记录的 `WindowFrameCommitSuspended`，否则那次暂停会让呈现永远停在拖动位置。整段 burst 只回位一次，邻居不参与，条带结构、宽高意图与 `StripOffset` 都不被改写，因此不存在逐帧重排或 `ReprojectionRequested` 自激循环。
- **尺寸编辑**：样本里宽或高变了，走既有的 width/height adoption，按 retained intent 采纳并让邻居 reflow；移动同时伴随 resize 时也走这条路径，不做回位。

Column Tabs 的 item 同样不采纳纯位移，回位目标是该列的 Tabs viewport frame；非当前 representative（inactive tab）依旧排除。Floating Window 完全不受影响：它的移动就是保留的几何意图。判定「起点帧」时用 `PresentedWindowFrame` 而不是 `Position` + `Bounds`，因为 Column Tabs item 呈现的是列 viewport，而这两个投影仍保存 item 自身尺寸；按后者读会把纯位移误判成 resize。

## 控制目标身份（2026-09-15）

几何提交按窗口的「原生控制目标」判定，与窗口准入是两个问题。`WindowApi::represented_window_id` 读取窗口自身子元素中的唯一直接 `AXTabGroup`，再解析其 `AXWindow` 归属：

| 枚举结果 | 提交行为 |
| --- | --- |
| 唯一 `AXTabGroup`，归属指向另一个窗口 | 拒绝写入，保留「不猜测未知控制目标」保护 |
| 子元素表可读，其中没有 tab group | 该窗口自己就是控制目标，正常提交 |
| **子元素表读不出来** | 同样按「没有直接 anchor」处理，记住结论并只 WARN 一次 |
| 可读但存在多个直接 `AXTabGroup` | 歧义，仍然拒绝而不是猜测 |

读取失败不是「另一个窗口拥有该元素」的证据。旧行为把两者等同，于是 AX 子元素表读不出来的窗口其几何写入被永久挂起；现在只有「读成功且归属确实指向别的窗口」才继续拒绝。结论与成功结果一样只结算一次，因此既不会每帧重试失败读取，也不会反复刷日志。

现场证据（2026-09-15，Telegram 12.8 / `ru.keepcoder.Telegram`，窗口元素）：

- 该元素在 `AXUIElementCopyAttributeNames` 中声明支持 `AXChildren` 与 `AXChildrenInNavigationOrder`，但两者每次都返回 `kAXErrorFailure`（`-25200`），耗时 1–2 ms。不是超时：超时对应 `kAXErrorCannotComplete`（`-25204`），本机同一会话中其他进程会返回它。也不是客户端差异：Spool CLI、独立 C 探针与 System Events 结论一致（System Events 看到该窗口 0 个 UI element）。同一元素上 `AXRole`/`AXTitle`/`AXPosition`/`AXSize`/`AXFrame` 均 0.1 ms 成功，真正不支持的属性正确返回 `kAXErrorAttributeUnsupported`（`-25205`）。
- 修复前的表现：`desired` 正确、`presented` 停在动画中途、`observed` 停在旧位置，`attempts=0`、无 `WindowFrameMotion`；显式 `window reconcile` 与新的列宽意图都不能推动该窗口，同一 Space 的其他窗口全部正常移动。这与「缓存只在窗口诞生时读到一次成功结果」一致：诞生瞬间读成功的新窗口此后一直可写，而已经完整运行后才被接管（典型情形是 daemon 重启）的窗口永远读不到成功结果。

可观测性：提交因控制目标未解析而被扣留时，`commit_window_frames` 输出一次 WARN（窗口 ID、entity、真实 AX 错误）；`window inspect --source spool` 的 `state.blockers.commit_suspended` 表示该窗口当前处于提交挂起。`geometry.realization` 的 attempts/active/blocked/confirmed 是目标轮次状态，不替代这两者。

此决定不放宽写入资格：身份、可用性、Space 可见性、全屏与 Space 迁移保护不变，原生写入失败仍走既有有界重试与挂起。验收状态：本次现场中该窗口修复后可随重排、reveal 与列序变化一起移动；daemon 重启后重新接管一个已完整运行的同类窗口是否同样可写，需要下一次重启后现场确认。

**残留风险（刻意接受）。** 「读不出来 → 该窗口自己就是控制目标」是 fail-open 方向。若某个窗口的原生 chrome 实际由另一个窗口的 tab group 拥有，而那次枚举恰巧失败，Spool 会照常提交，把几何写到它自己跟踪的元素上，而正确目标本该是别处的元素。选这个方向是因为反向的代价更大：旧行为把这类窗口的几何写入**永久挂起**（现场证据见上），而 fail-closed 只能等下一次成功读或原生事件才可能解除。风险面限定为「枚举失败 **且** 实际归属别处」同时成立：

- 读成功且归属指向另一个窗口 → 仍拒绝（上表第一行）；
- 读成功且存在多个直接 `AXTabGroup` → 仍按歧义拒绝（上表第四行）；
- 但注意可观测性的边界：上面那条 WARN 只在提交被**扣留**时输出，因此 fail-open 方向真的写错元素时，日志里不会有这条痕迹；诊断只能看到该窗口「一直正常提交」。

若将来要收紧这个方向（未采纳，需要自己的证据与现场复现）：对枚举失败的窗口降级为只读不写、并按窗口记住该状态直到出现一次成功枚举；或在枚举失败时读取 `AXChildrenInNavigationOrder`、`AXParent` 等其他归属线索作为第二证据。两者都会把「读失败即挂起」的代价重新引入，所以应先拿到误写方向的现场证据再动手。

## 窗口跟踪证据阶梯（2026-09-18）

跟踪的对象是**实体**（一扇窗），不是它此刻的表面或元素。三层要分开命名，因为
它们的寿命和能承担的证据完全不同：

| 层 | 标识 | 生命周期 | 能承担的证据 |
| --- | --- | --- | --- |
| 实体 | Spool 的 `Window` / 布局成员 | 跨 tab 选择与新增不变 | 布局、焦点、Bar 的唯一身份 |
| 控制目标 | 被公开的 `AXWindow` 元素（`WindowApi::is_presenting` 回答它是否在呈现） | 随选中表面重建 | 归属解析与几何写入 |
| 表面 | `CGWindowID`（`WindowIncarnation` = `CFHash(元素)`） | 每 tab 一个；增 tab 新建；会被回收 | 只用于事件对齐与「存在」 |

强度顺序（实测见 [native tabs 复核](research/native-tab-platform-observation-2026-09-11.md)）：

1. **Space leave/join 配对**：唯一能建立跨表面连续性的证据。同一 Native Space 上的一次 leave 与一次 join 配对成一条 handover，实体的原生目标随之更换（实测 Ghostty 上约 40µs，见 [space handover 信号](research/space-handover-signal-2026-09-19.md)）。
2. **窗口号**：只在进程存活期内作候选，不能当身份——同一个 tab 会换表面。
3. **`WindowIncarnation`**：表面世代号，随表面更换；同 wid 可复现。
4. **几何与 `onscreen`**：佐证。同矩形在多表面下不唯一（实测两个被移开的表面逐位相同）；`onscreen` 是窗口服务器的放置标志，不是可见性（实测 `onscreen=yes` 的窗口大半在屏外）。

保留的 chrome 句柄（`RetainedAnchor`）是后端**私有**的写入/抬升安全检查，不是身份判据：
它能拒绝通过一个陈旧目标操作，但**不能**选择另一个实体的身份或重绑句柄，焦点路径也不行。

规则：

- **准入**：`AXWindow` + 非 0 窗口号 + 父为 `AXApplication`。Finder 桌面（`AXScrollArea`、窗口号 0）排除；窗口子树里属于**别的进程**的宿主视图元素（实测 `ThemeWidgetControlViewService.xpc`，每次新号）不参与准入、不参与附属判据、不缓存、不产生事件。
- **解析**：`WindowApi::is_presenting` 回答「这扇窗此刻是否由自己的表面呈现」，是调用方真正的问题；`represented_window_id` 留在后端。读失败 fail-open 且只结算一次（见上节）。
- **转移**：只有 handover 建立连续性，**不要求同几何**（各 tab 表面坐标本来就不同）。事务里校验应用、绑定的原始 incarnation、后继清单与当前 Space；已知过渡与相互矛盾的所有权一律拒绝。
- **保留 chrome 失效不等于控制目标未知**（2026-09-18）：应用会销毁它交出的 chrome 对象——Finder 在只剩 1 个 tab 时收起 tab bar，实测读该对象返回 `kAXErrorInvalidUIElement`。**契约**：这扇窗的**实体与布局槽位都不变**（不新增列、不产生"新窗口"），只有**控制目标**回落到窗口元素本身（=「没有 tab group 时窗口自己就是控制目标」那一行），锚点缓存作废并在下一次重新枚举。**扣留提交会让这扇窗在本会话内再也推不动**。进程退出读到的 `kAXErrorCannotComplete` 不同：应用可能只是忙，仍按未解析处理（`manager/windows.rs` 的 `retained_chrome_is_gone` 只认前者）。
  回归：`a_window_whose_retained_chrome_died_keeps_its_slot`（关到 1 个 tab 不新增列，且仅 handover 授权接续）、`a_destroyed_retained_object_keeps_asking_for_its_replacement`（哪类错误才继续追问）、`only_a_destroyed_retained_object_falls_back_to_the_window_itself`（哪类错误才回落）。
- **几何、公开撤回都不是身份判据**（2026-09-19 起，[ADR 0012](adr/0013-space-handover-only-native-identity.md)）：一对一 publication withdrawal 曾用于在没有锚点时引导连续性，现已废除；实测两个被移开的表面逐位相同，几何无法判据。回归：`unique_withdrawal_and_same_geometry_are_not_identity_evidence`、`identical_geometry_surfaces` 不再由锚点裁决，而由 handover 命名后继。
- **原生 tab 的完整判据**：窗口的身份只由 handover 决定；应用自绘 tab（Chrome）不产生表面更替，因此不产生 handover，实体与表面都不变。
- **存活**：以窗口服务器清单（`window_owners_in_session`，排除桌面元素）为准；AX 与窗口服务器都成功才判定缺失。`onscreen` 布尔不作依据。
- **记账**：一个实体可同时对应多个活着的表面，模型必须是集合；handover 接续时旧表面留在集合里，直到窗口服务器不再列出。
- **不缓存**：`CFHash`、外来宿主窗口号、`onscreen`、几何匹配结果。

回归：`src/tests/independent_windows.rs` 覆盖后台身份不占列、同实体换控制目标、同几何多表面由 handover 命名后继、未公开表面不占列、同矩形不自动合组、清单不完整不接续、合并不重复控制目标。

## 用户规则

`windows` 保持命名表。四个可选匹配条件是 AND：`title` 正则、`bundle_id`、`role`、`subrole` 精确匹配。省略条件表示不限制该属性，不再要求 `title=".*"`。真实空标题可以匹配 `^$`；暂时读取失败不能冒充空标题。其他条件已经确定不匹配时，不必等待无关元数据。

Adapter 把明确不存在的 bundle ID、AXTitle 的 no-value/unsupported 转为空值；真正的 AX 通信错误仍是未知。无 bundle 的应用不会因为系统设置的 bundle 规则而永久等待。

规则按 `priority` 降序排列，默认 `0`，同级按规则名的 Rust 字符串顺序升序。**每个字段取第一个明确值**，包括 `false`；不是整条规则覆盖，也没有隐含的“更具体者优先”。`bindings_passthrough` 沿用累积行为。

```lua
spool.setup { windows = {
  default_dialog = {
    subrole = "AXDialog", floating = true, priority = -100,
  },
  my_dialog = {
    bundle_id = "example.editor", title = "^Settings$",
    floating = false, priority = 10,
  },
  ignore_overlay = {
    bundle_id = "example.editor", title = "^Overlay$",
    track = false, priority = 20,
  },
} }
```

[default.lua](../config/default.lua) 提供低优先级浮动偏好：三个 dialog/floating subrole，以及 System Settings、KeepingYouAwake 两个明确 bundle。没有通用 Settings 标题猜测，也没有 Accessory 全局浮动规则。用户可删除、修改或覆盖。

`Config::default()` 不注入这些用途偏好。已有 `init.lua` 不被升级重写，也不自动合并新模板，已有用户按需采用。因此，没有采用模板偏好且能力可用的设置窗口可以正常 tile。

## 生效与迁移

- 准入规则作用于新发现、尚未跟踪的窗口。新加 `track=false` 不会即时撤销已有身份或伪造销毁事件，需重新创建窗口或下次启动才按新准入规则处理。
- `floating/width/grid` 保留初始默认值语义；待完成事务使用新配置，不因每次元数据刷新覆盖手动选择或重排桌面。其他动态配置沿用原有更新机制。
- 手动 tile 不把默认 `floating=true` 当作永久禁令。已完成的选择不被普通重采样重置。
- 延迟手动 tile 以完整、唯一的原生 Space 归属为准；切换当前 Space 不改变目标。几何使用目标 Space 所属显示器的可用区域，没有活动显示器时也可恢复到已知目标。
- 启动恢复保留既有优先级：可匹配的已保存平铺布局优先于初始偏好，但不绕过已知移动/缩放限制。未知能力可能延迟到恢复宽限期之后，不能保证恢复旧位置。
- 恢复期间临时无法确认归属时，匹配候选按窗口 incarnation 保留初始默认事务，避免浮动偏好提前消耗恢复资格；用户随后明确选择浮动仍然有效。超过恢复宽限期后不继续保留这一阻塞。
- 旧冲突规则没有可靠顺序；现在顺序确定。若此前依赖偶然结果，需要显式设置 `priority`。
- 旧 `track=true` 可把非窗口 role 强行包装成窗口；现在收紧该绕过。真正使用非 AXWindow 根元素的应用需要经证据验证的 adapter 兼容路径，不能依靠全局强制开关。

## AX 通知能力（2026-09-07）

通知支持与窗口准入、移动/缩放能力独立。`AXObserverAddNotification` 返回 `-25207`（`kAXErrorNotificationUnsupported`）表示目标 AX 元素不支持该通知，不是辅助功能未授权，也不意味着窗口必须被排除。

注册策略见 [app.rs](../src/manager/app.rs)：

| 返回结果 | 处理 |
| --- | --- |
| 成功、already registered | 记录已完成，不重复注册 |
| notification unsupported (`-25207`) | 记录该目标不支持；仅首次输出 DEBUG，不进入错误重试列表 |
| cannot complete (`-25204`)、API disabled (`-25211`) | 立即停止本批注册，保留已完成项与真实错误码，由调用方处理应用级退避 |
| 其他失败 | 保留真实错误码和重试机会，不伪装成统一的 PermissionDenied |

按应用观察器/具体窗口 incarnation 和通知名称保存结果；一项失败不能导致已成功或明确不支持的其他项整批重试。取消观察时清理对应记录，窗口 ID 复用不会继承旧实例的结论。`observe() == Ok(true)` 表示没有待重试项，不保证所有请求的通知都可用；即使全不支持，也继续依靠 inventory 和状态 reconciliation 跟踪窗口。

此次错误的原因是旧注册逻辑把所有非成功结果都当成可重试失败；扩大 Accessory 观察范围后会涉及更多不支持这些通知的目标。测试覆盖全不支持、部分失败恢复、实例隔离、取消后重注册及 ERROR 日志不再刷屏。该修正不新增权限、不移除跟踪资格，也不自动部署或重启 daemon。

### 应用级通信故障与退避

`-25204`（`kAXErrorCannotComplete`）表示消息通信失败或目标忙碌、无响应，不能据此认定缺少授权，也不能缓存成永久不支持。与 `-25207` 的通知能力结论分开处理。

- 注册发生通信/权限失败时中止剩余通知，包含“已有部分通知成功”的情况；错误交给上层，避免每项 ERROR 再叠加一次应用 WARN。
- `WindowStateSync` 按 Application Entity 保存失败状态。注册或 AXWindows inventory 返回 `-25204` / `-25211` 后，等待 **1、2、4、8、16、30 秒**，持续失败时最多每 30 秒探测一次。实际探测发生在到期后的下一次对账，事件风暴不绕过冷却。
- **订阅与读取各有各的时钟**（2026-09-18）。两份退避状态分开保存：inventory 读失败只延后读取，注册失败只延后注册。通知是新鲜度，窗口清单是存在性；注册不上不能拖住读取。
- 当轮注册通信失败后，**仍然读取同一应用的 AXWindows**（旧行为是当轮一并跳过——Emacs 的窗口就是这样从未被发现的）。读取失败则按上面同一条退避一并延后两者；冷却期间跳过该应用在 reconciliation 中的 inventory、焦点和 frame AX 查询。其他应用保持正常频率；这不是所有用户命令和平台调用的全局熔断器。
- `-25207` 与其他非瞬时错误不进入观察者退避：应用没实现这个通知不是停止提问的理由。
- 对账中的同一连续故障、同一错误码只首次 WARN，带 PID、应用名、bundle ID 和真实错误。后续失败记 DEBUG，错误码变化重新 WARN。成功读取 inventory 后清除读取退避并记恢复 DEBUG，注册成功同样清除注册退避；下次故障从一秒开始。注册退避的 WARN 措辞会说明窗口清单仍在读（`application notifications unavailable; the window list is still read`）。启动路径的一次性诊断不属于这项日志去重范围。
- 进程存活与 WindowServer 观察继续执行。AX 失败或冷却不能当成窗口销毁证据，保留既有身份和布局；物理 surface 缺失仍按原有暂不可用流程处理。明确进程退出可立即清理，不必等待冷却结束。退避随 Entity 清理，复用 PID 的新应用不继承旧故障。

2026-09-07 的只读现场样本：日志 PID `80780` 对应 `com.apple.WebKit.Networking`，应用名为“飞牛同步 Networking”，`activationPolicy=Accessory`、`isFinishedLaunching=false`。原有进程初始化路径只检查可观察策略，没有经过后续启动路径的 `ready()`；随后通知批次继续访问失败端点，心跳又立即重试，形成持续错误。这个样本说明 Accessory 不是 AX 可用性的保证，不代表所有 WebKit helper 或所有 Accessory 应用都应排除。

错误定义核对自本机 Xcode SDK 的 `HIServices.framework/Headers/AXError.h`（`kAXErrorCannotComplete`、`kAXErrorNotificationUnsupported`、`kAXErrorAPIDisabled`）。Apple 网页本次未返回可用正文；真实桌面修复效果仍须重建并经授权部署后验证。

## 边界与验收

- 不是完整重写 AltTab 目录，没有增加截图权限、注入、私有 AX token 遍历或新私有 API。
- 扩大应用观察范围和增加父关系读取会增加 AX 工作量；本次未做大量应用并行运行的真实开销测量。
- 不新增 sheet/modal 聚焦代理或完整父子模型；父属性缺失的兼容性需真实应用验证。
  **2026-10-27 补充（[ADR 0034](adr/0034-click-intent-owns-reveal.md)）**：本条不变，sheet 仍然不建实体、不进条带、不当焦点。本次只新增两件事——① 点击受管的平铺窗口时，点击本身即请求该列 reveal（`EnsureVisibleMarker`），不再等焦点确认；② 点击 sheet 的可见部分时，用 `SLSCopyAssociatedWindows` + surface 的属主进程把这次点击映射到**受管的父窗口**，只对父窗口请求 reveal。判定只接受「同 pid + 父窗口已受管且平铺且可用 + 父窗口在当前活跃 Space + 唯一候选」，几何包含、标题相似、前台应用猜测一律不作证据；无法可靠解析时不动作，并记一条有界诊断。仍**不**把「sheet 持有 AX 焦点」翻译成「父窗口被聚焦」——那会改焦点确认契约，需要单独的 ADR。
- 不支持固定尺寸 item、单轴约束布局求解，也不把视觉缩放当作真实 resize。
- 未实现 sticky 多 Space 布局归属、实时撤销已跟踪窗口的准入规则，或所有动作的能力菜单。
- 原因用于内部决策和日志，未扩展公开 query schema。待定初始窗口的 `floating` 投影不等于已完成默认决策。
- 本次仅代码、mock 与静态验证；KeepingYouAwake、System Settings、第三方 dialog、多显示器与真实全屏切换需授权后的桌面验收。禁用 zoom 按钮不是 fixed-size 证据。

## 实现入口

- [window_policy/admission.rs](../src/window_policy/admission.rs)：是否纳入管理（`Admission`、初始浮动偏好 `InitialPlacement`）。不依赖 AppKit/ECS。
- [window_policy/layout.rs](../src/window_policy/layout.rs)：平铺还是浮动（`layout`、`LayoutDecision`、`FloatReason`）。不依赖 AppKit/ECS。
- [config.rs](../src/config.rs)：匹配、未知值和确定顺序。
- [windows.rs](../src/manager/windows.rs)、[process.rs](../src/manager/process.rs)：平台属性和应用观察。
- [triggers.rs](../src/ecs/triggers.rs)、[defaults.rs](../src/ecs/defaults.rs)：初始事务、浮动和重试。
- [策略回归测试](../src/tests/window_policy.rs)：用途无关、规则覆盖、能力拒绝、失败恢复和无窗口应用生命周期。
