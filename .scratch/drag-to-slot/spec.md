# Slot Drag 规格

> **Status:** `ready-for-agent`

> 决策来源：ADR-0017「Window Chain 与 Slot Profile 拥有平铺布局真值」、ADR-0019「显示器迁移只作用于平铺容器」与 ADR-0020「Slot Drag replaces native drag/drop」。

## 问题陈述

ADR-0015 把普通原生窗口拖动解释为换位候选，并以窗口矩形中的固定 Drop Zone 决定是否交换。ADR-0017 之后，平铺布局的真值已经是 Window Chain 与 Slot Profile：用户真正操作的是槽位，窗口只是槽位中的内容；交换后 Slot Profile 与槽位几何必须保持原位。ADR-0019 又明确 Floating Container 没有 Slot，面向槽位的操作只属于平铺域。

因此旧方案既依赖应用拥有的原生拖动，又把目标错误地表达成窗口。用户需要一条独立、可预测的路径：从聚焦平铺 Slot 上的 Spool 自有把手开始拖动，落到另一个平铺 Slot 后交换两个 Slot 的内容；不消费原生鼠标事件，不显示旧 Drop Zone，不移动或重新切分槽位。

## 解决方案

- 新增 **Slot Drag** 指针交互，只从聚焦平铺 Slot 的 **Slot Drag Handle** 开始。
- 每个 Known Space 内，除源 Slot 外的所有平铺 Slot 都是候选目标；Floating Layer、ignored 窗口和其他 Known Space 不是目标。
- 松手在有效目标 Slot 时，交换源与目标 Slot 中的窗口内容；其他链项不动，不做 insert，不让后续内容顺移。
- Slot Profile、槽位边界、切分方向和其他布局几何保持不变。交换后两个窗口的 frame 会随内容占位互换，但布局本身不重算成另一组槽位。
- 松手在源 Slot、空白、Floating Layer、无效或已失效目标时取消；取消不修改 Window Chain、Slot Profile、Focus Owner 或窗口 frame。
- 普通原生窗口拖动、应用内容拖动、文本选择和 Chrome 标签拖动永远不 arm Slot Drag，不显示 Spool 目标反馈，不创建 Dirty Mark，也不关闭布局闸门。
- Spool 不消费、不改写、不重放原生鼠标事件，不启动 `NSDraggingSession`，不通过读取实时鼠标位置补事件。
- 首期只支持当前 Known Space；跨 Space、跨显示器、Tiling 与 Floating 互拖不在范围内。

## 用户故事

1. 作为一个平铺用户，我想从聚焦槽位的 Spool 把手开始拖动，以便换位入口与应用标题栏拖动彻底分开。
2. 作为一个平铺用户，我想在拖动时看到其他平铺槽位作为目标，以便知道内容可以落到哪里。
3. 作为一个平铺用户，我想把内容拖到目标槽位并松手，以便两个槽位交换内容。
4. 作为一个平铺用户，我想只有源和目标浏览器窗口互换位置，以便其他窗口保持原有链序。
5. 作为一个调过比例的平铺用户，我想交换内容后 Slot Profile 和槽位边界不变，以便比例继续属于位置而不是窗口。
6. 作为一个平铺用户，我想拖回源槽位或在空白处松手时取消，以便误操作没有副作用。
7. 作为一个平铺用户，我想把指针移到浮窗上时看到“不可投放”，以便不会把平铺内容拖进没有 Slot 的层。
8. 作为一个平铺用户，我想交换后焦点仍跟随被拖动的窗口，以便松手后可以继续操作它。
9. 作为一个浏览器用户，我想原生标签拖动继续由 Chrome 处理，以便 Spool 不打断标签合并或转移。
10. 作为一个编辑内容的用户，我想文本选择和应用内拖动保持原生，以便 Slot Drag 不会把它们误判为换位。
11. 作为一个拖动标题栏的用户，我想 macOS 和应用继续拥有窗口移动，以便 Spool 不消费、不改写或重放鼠标事件。
12. 作为一个切换 Space、显示器或 Stage Manager 的用户，我想进行中的 Slot Drag 被安全取消，以便不会用到过期槽位或写入隐藏桌面。
13. 作为一个关闭源窗口的用户，我想手势立即取消并释放所有输入闸门，以便 daemon 不留下卡住的拖动状态。
14. 作为一个验证者，我想交换成功后只发生一次交互布局，并且没有多余 settled reconcile，以便几何回声不会触发重复写入。

## 行为契约

### 名称与边界

**Slot Drag** 是 Spool 自有的指针交互，不是 **Native Window Drag**。前者只从 **Slot Drag Handle** 开始；后者包括窗口标题栏移动、应用内容拖动、文本选择和标签转移，继续完全归应用与 macOS 所有。

首期源和目标都必须是当前 Known Space 的 Window Chain 项。Floating Container 没有 Slot，不能作为源或目标；其他 Known Space 的槽位也不能作为目标。

### 手势生命周期

- `MouseDown` 只有落在当前聚焦平铺 Slot 的 Slot Drag Handle 上才开始手势。
- 开始手势时快照源 WindowID、源 Slot、Slot Profile、当前 Known Space 与每个候选目标的 Slot/Window Interaction Rect；拖动期间不读取 live AX frame 或 size limits。
- 每次 pointer motion 使用事件自带的事件时间坐标；daemon 不得在 drain 队列时补读当前全局指针。
- 连续 pointer motion 可以在进入交互状态机前合并，但 `MouseDown` 与 `MouseUp` 是控制边界，不能被跨过合并。
- `MouseUp` 在有效目标 Slot 时提交交换；在源 Slot、无效目标、目标列表为空或手势已失效时取消。
- 手势开始后不得覆盖为第二个 Slot Drag；新的按下事件被忽略，直到当前手势结束或取消。

### 目标解析

- 目标是 Slot，不是窗口内容。命中使用手势开始时冻结的 Slot/Window Interaction Rect，并排除源 Slot。
- 当前 Space 内每个其他平铺 Slot 都可成为目标，包括 Normal、Centered、Snapshot Proxy 和 Icon-Only Proxy 对应的槽位。
- Floating Layer 和 ignored 窗口不产生可投放 Slot；指针落在它们上面等同无有效目标。
- Known Space、Visible Space、Slot Profile 或候选槽位在拖动期间发生变化时，整个手势取消；不得用旧目标提交。
- 源窗口在拖动期间消失、最小化、隐藏或不再属于当前 Window Chain 时，整个手势取消。

### 提交语义

- 有效投放只执行一次内容交换：源窗口去目标 Slot，目标窗口去源 Slot，其余链项顺序不变。
- 不执行 insert，不让源 Slot 留下空洞，不改变链长。
- Focus Owner 保持为源 WindowID；提交后焦点继续跟随被拖动的窗口。
- 提交不得激活目标应用、提升目标窗口或改变 Floating Layer 栈序/MRU。
- 交换后执行一次 interactive layout。Slot Profile、槽位比例、切分方向与槽位矩形保持不变；只有两个窗口内容按新槽位得到各自 frame。
- 成功写入产生的 Layout Geometry Echo 必须被吸收；不得再由同一手势触发 settled reconcile、读回等待或第二次布局。

### 取消与隔离

- 在提交前，手势不修改 Window Chain、Slot Profile、Focus Owner、窗口 frame 或持久化状态。
- 取消会清除目标反馈、恢复普通光标，并确保布局闸门处于可用状态。**取消不等于销毁**：Space 切换、显示器变化或应用隐藏只终止手势，Slot Drag Handle 窗口按 Space 常驻，由 macOS 的 Space affinity 管理显隐；daemon 不 `orderOut`、不 `take`（ADR-0028）。
- 普通原生窗口/内容拖动不开始 Slot Drag、不关闭布局闸门、不创建 Spool 目标反馈、不修改链、不产生 Dirty Mark。
- Space 切换、显示器变化、Stage Manager 打开、daemon 停止或应用生命周期中断都必须取消进行中的 Slot Drag。
- Spool 只观察原生事件；不得 consume、rewrite、replay，亦不得建立 `NSDraggingSession` 代替应用拖动。

### 呈现

- Slot Drag Handle 按 Space 持有窗口：每个 Known Space 一个常驻实例，`can_join_all_spaces = false`。其 placement 来自该 Space 当前的聚焦平铺 Slot；placement 变化只移动窗口，`None` 只隐藏当前 Space 的窗口。
- Slot Drag Handle 的尺寸、材质、层级、hover/pressed 状态与目标反馈都由 `spool-domain::presentation` 的显式 `PresentationSpec` 定义；`spool-platform` 只映射 AppKit 原语。
- 拖动开始时突出源 Slot；所有有效目标 Slot 显示非遮挡轮廓，当前 hover 目标使用更强提示。
- 无效区域不显示可投放状态。反馈不能遮住窗口内容，不使用全窗口材质或模糊。
- 目标反馈 overlay 不接收鼠标事件，不改变应用窗口的层级或焦点。

## 测试决策

**什么算好测试。** 只测调用方可观察的行为：手势是否从正确控件开始、目标是否是 Slot、链内容是否交换、Slot Profile/槽位几何是否保持、Focus Owner 是否跟随、窗口写入次数、Dirty Mark/Reconcile、原生拖动是否完全未参与。不要断言私有函数调用顺序，也不要为测试暴露 production 可变旁路。

**最高且唯一的确定性 seam。** 复用 `EngineHost` + `spool-testkit` scripted desktop/writer/presentation 场景。它应同时观察 pointer 批次、链、profile、focus、layout writes、Dirty Mark 与 reconcile 计数；domain 只补 Slot 目标解析与交换的纯行为测试。presentation policy 只测 `PresentationSpec`，不把 AppKit 常量复制回测试。

**必须覆盖的确定性行为：**

- 只有 Slot Drag Handle 上的按下开始手势；标题栏、应用内容、Floating Container 和 ignored 窗口上的按下都不开始。
- 源 Slot 被排除；其余当前 Space 平铺 Slot 都可命中；Floating、ignored 和其他 Known Space 不可命中。
- 有效松手交换两个 Slot 的 WindowID/内容，其他链项与链长不变；无效松手零修改。
- 交换前后 Slot Profile 完整相等，槽位边界与切分方向不变，只有源/目标窗口 frame 按新内容互换。
- Focus Owner 跟随源窗口，目标应用不被激活或提升。
- 成功路径只执行一次 interactive layout，无 settled readback/reconcile；匹配几何回声被吸收。
- 取消路径无窗口写入、无 Dirty Mark、无 Focus/链/profile 变化，并恢复光标和闸门。
- 拖动期间 Space/display/Stage Manager/source disappearance 会使目标失效并取消。
- 普通原生鼠标事件路径不创建 Slot Drag、不显示目标、不改链，也不产生 drag Dirty Mark。

**真机测试决策：**

- `RM-INPUT-001` 继续作为原生标题栏与内容拖动 pass-through 的回归；其 PASS 必须保持“不显示 Spool drag target、不改 Window Chain”的断言。
- 新增 desktop-disruptive 的 `RM-INPUT-002`，用真实 Slot Drag Handle 与临时 helper 窗口验证有效交换、焦点跟随、Slot Profile 不变和一次 interactive layout。
- 新增 `RM-VISUAL-003`，由人类观察 Slot Drag Handle、源 Slot、有效/hover/无效目标与取消反馈；缺少 `visual-observation` 时保持 `BLOCKED`，不得把截图测试写成视觉 PASS。
- 新增 `RM-VISUAL-004`，在真实 Chrome 标签转移中由人类确认没有 Spool Slot Drag 目标或旧 Drop Zone 反馈；该 case 使用 `chrome` 与 `visual-observation`，不能与 Slot Drag 成功路径混合。
- 缺少 Accessibility、input-monitoring 或 visual-observation 时保持相应 ticket blocked，不以 deterministic 测试冒充真机通过。

## 不在范围内

- 原生窗口拖动、原生内容拖动、`NSDraggingSession`、CGEvent consume/rewrite/replay。
- Drop Zone、Swap Candidate、以整个目标窗口为投放区或旧 ADR-0015 overlay。
- insert 式拖动、拖到链首/链尾自动顺移、跨 Space、跨显示器、Tiling 与 Floating 互拖。
- 改变 Slot Profile、切分方向、链长、Floating Layer 顺序或目标应用 activation。
- 拖动动画、惯性、吸附、撤销栈或新的全局快捷键。
- 把 Swift App 变成 pointer 或布局所有者；App 仍只经 Local IPC 驱动 Rust daemon。

## 测试先例

复用现有 split-handle pointer interaction、`EngineHost` scripted writer/layout、Layout Geometry Echo、presentation policy、`RM-INPUT-001` 原生 pass-through 与 staged App/daemon contract 测试形态。旧 `drag::tests` 只能作为历史边界参考，不得把 Drop Zone/Swap Candidate 继续当作新契约。

## 补充说明

- ADR-0015 与 ADR-0018 只保留历史价值；实现和文档均以 ADR-0020 为准。
- 本规格只定义待实现契约，不声明任何 ticket 已通过 deterministic、E2E、system 或真实机器验收。
- 修改 pointer、window write、presentation 或 input 的实现 ticket 必须按仓库规则读取 `docs/agents/command-flow.md`、`docs/agents/feature-slices.md` 与 `docs/agents/real-machine-regression.md`。
- 删除、合并或改名测试时，必须在同一提交更新 `.scratch/rust-core-rewrite/test-ledger.toml` 并记录可执行替代 evidence。

## 实现 ticket

依赖顺序固定为 `01 -> 02 -> 03`：

1. [01: 显式 Slot Drag 与内容换位](issues/01-explicit-slot-drag-and-content-swap.md)
2. [02: 槽位目标反馈与安全取消](issues/02-slot-target-feedback-and-cancellation.md)
3. [03: 原生拖动隔离与旧 Drop Zone 清理](issues/03-native-drag-isolation-and-legacy-cleanup.md)

01 提供可操作的最小用户路径；02 在不改变提交语义的前提下补足目标反馈与中断处理；03 关闭旧原生拖动路径并以真实机器回归证明输入边界。
