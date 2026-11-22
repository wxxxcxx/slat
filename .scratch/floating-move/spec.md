# 浮窗键盘微移与显示器迁移收窄规格

> **Status:** `ready-for-agent`

## 问题陈述

用户现在可以把窗口切到 Floating Layer，但没有一条与平铺窗口快捷键对称的键盘微移路径。现有浮窗移动命令使用固定方向语义，且浮窗还能通过显示器迁移命令跨屏，这让同一个方向 chord 在平铺域与浮窗域承担了不同且部分冲突的职责。

用户希望在 Floating Domain 中用熟悉的 `alt+shift+h/j/k/l` 小步移动当前浮窗；同样的四个 chord 在 Tiling Domain 中仍应交换 Window Chain 内容。用户还需要一个可脚本化的像素位移入口，并希望移动浮窗不会修改布局真值、污染 Window Chain 或触发无意义的 Reconcile。既然浮窗跨显示器迁移不再是产品路径，相关 chord 必须明确只对平铺容器生效，浮窗跨屏只保留鼠标拖动与当前显示器内的键盘微移。

## 解决方案

- 焦点在 Floating Domain 时，`alt+shift+h/j/k/l` 按默认 24pt 固定步长移动当前浮窗；`floatingMoveStep` 可以覆盖步长，不做按键加速。
- 焦点在 Tiling Domain 时，同样四个 chord 继续执行现有 swapWindow，不新增键位。
- 每次 `KeyDown` 立即提交一次固定位移；系统自动重复时每次重复同样提交一步，不累计、不等松手。
- 位移只做纯像素加减，并按当前显示器 `visibleFrame` 与 40pt 标题栏可见性 clamp；不吸附边缘、不引入网格。
- 新增 `FloatingMove { dx, dy }` Local IPC 与 `spool floating move --dx N --dy M` CLI，作为显式像素移动入口。
- Floating Move 不修改 Window Chain、Slot Profile、Focus Owner 或 Floating Layer 顺序，不产生 Dirty Mark，也不触发 Reconcile；它自己的几何回声按 Layout Geometry Echo 吸收。
- `alt+f` 双向切换窗口层时，Focus Owner 立即跟随窗口进入目标域，使下一次方向 chord 按新域分派。
- `moveContainerToDisplay` 收窄为只迁移平铺容器；浮窗焦点返回 `requiresTilingContainer`，不产生任何状态或系统写入。

## 用户故事

1. 作为一个正在操作浮窗的用户，我想要用 `alt+shift+h` 把当前浮窗向左移动一步，以便不离开键盘就能调整位置。
2. 作为一个正在操作浮窗的用户，我想要用 `alt+shift+l` 把当前浮窗向右移动一步，以便进行可预测的横向微调。
3. 作为一个正在操作浮窗的用户，我想要用 `alt+shift+k` 把当前浮窗向上移动一步，以便把标题栏移到更容易点击的位置。
4. 作为一个正在操作浮窗的用户，我想要用 `alt+shift+j` 把当前浮窗向下移动一步，以便完成上下方向的对称微调。
5. 作为一个平铺用户，我想要同样的四个 chord 继续 swapWindow，以便已有 Window Chain 操作肌肉记忆不被打断。
6. 作为一个用户，我想要同一 chord 按当前 Focus Domain 自动分派，以便不需要记住额外的浮窗专用键位。
7. 作为一个把平铺窗口用 `alt+f` 切到 Floating Layer 的用户，我想要焦点立即进入 Floating Domain，以便下一次方向 chord 直接移动该浮窗。
8. 作为一个把浮窗用 `alt+f` 切回 Window Chain 的用户，我想要焦点立即进入 Tiling Domain，以便下一次方向 chord 直接执行 swapWindow。
9. 作为一个用户，我想要浮窗默认每次移动 24pt，以便它有足够明显又不难精细调整的步幅。
10. 作为一个高级用户，我想要通过 `floatingMoveStep` 覆盖默认步长，以便适配自己的显示密度和操作习惯。
11. 作为一个持有键盘的用户，我想要按住方向 chord 时自动重复仍只产生相同的固定步长，以便不会因为加速而越过目标位置。
12. 作为一个持有键盘的用户，我想要每次 `KeyDown` 立即产生一次位移，以便得到即时反馈，而不必等待松手。
13. 作为一个浮窗用户，我想要移动只改变位置、不改变尺寸，以便微调不会意外 resize。
14. 作为一个浮窗用户，我想要移动是纯像素语义、不吸附边缘或网格，以便结果可预测。
15. 作为一个把浮窗推近屏幕边缘的用户，我想要窗口被安全限制在当前显示器可见区域内，以便它不会完全跑出可操作区域。
16. 作为一个使用超大浮窗的用户，我想要至少保留 40pt 标题栏可见，以便仍能找到并拖回窗口。
17. 作为一个脚本或自动化调用者，我想要通过 `FloatingMove { dx, dy }` 发送带符号像素位移，以便精确控制浮窗位置。
18. 作为一个 CLI 用户，我想要运行 `spool floating move --dx N --dy M`，以便从命令行执行与 IPC 相同的移动。
19. 作为一个 CLI 用户，我想要缺失、非有限或非法 `dx` / `dy` 参数被明确拒绝，以便错误输入不会产生部分写入。
20. 作为一个脚本调用者，我想要在 Tiling Domain 中调用 FloatingMove 时得到明确的“没有浮窗焦点”结果，以便知道命令没有目标。
21. 作为一个用户，我想要不可移动的浮窗返回明确失败结果且不改 frame，以便系统拒绝不会伪装成成功。
22. 作为一个用户，我想要 Floating Move 不改变 Window Chain 顺序，以便浮窗位置调整不会扰动平铺布局。
23. 作为一个用户，我想要 Floating Move 不改变 Slot Profile，以便槽位比例和后续布局保持不变。
24. 作为一个用户，我想要 Floating Move 不改变 Focus Owner 或 Floating Layer 顺序，以便位置与层级语义保持独立。
25. 作为一个关注性能的用户，我想要 Floating Move 与它产生的几何回声不触发 Reconcile，以便连续微移不会让引擎做无意义的全量布局。
26. 作为一个多显示器用户，我想要 `ctrl+alt+shift+h/j/k/l` 只迁移平铺容器，以便浮窗跨屏不再有隐式、难解释的命令路径。
27. 作为一个只看 CLI 契约的用户，我想要浮窗焦点调用 `moveContainerToDisplay` 得到 `requiresTilingContainer`，以便知道真正原因是目标容器类型不匹配。
28. 作为一个可靠性关注者，我想要浮窗被拒绝显示迁移时 Space membership、frame、Focus Owner、Window Chain、Slot Profile 与 follow 状态全部不变，以便拒绝不会留下半迁移状态。
29. 作为一个维护者，我想要 ADR 明确保留两层共享 Container 身份但取消浮窗显示迁移，以便未来不会重新引入旧分支。
30. 作为一个维护者，我想要覆盖账本、command-flow 与真机 runbook 同步新语义，以便测试与文档不再宣告已删除的能力。

## 实现决策

### Focus Domain 与热键分派

- `alt+shift+h/j/k/l` 仍对应原有四个配置 chord，不新增或重绑定按键。配置 action 名称仍表达 swap；分派发生在收到按键后的 daemon 命令解析阶段，而不是配置加载阶段。
- 同一条热键请求必须读取当前 Focus Owner：`Tiling` 执行现有 directional swap；`Floating` 转成一次 `FloatingMove`；`None` 不发生写入。直接面向用户的 `spool layout swap` 语义不被这条热键分派暗中改写。
- 为做到这一点，热键路径使用一个聚焦域感知的请求/操作值；它复用现有 `EngineCommand::Swap` 与 Floating Move 实现，不新增第五个用户键位，也不让 daemon 的异步热键回调直接改引擎。
- `Toggle Window Layer` 双向保持同一窗口为焦点；平铺转浮动后立即成为 `floating(windowID)`，反向立即成为 `tiling(windowID)`。现有行为与测试作为回归契约保留。

### 配置与步长

- 新增全局数值配置 `floatingMoveStep`，默认值为 24pt，内置默认与 Bundled Default 必须一致。
- 合法值必须是有限且大于零的数；非法值遵循现有整份配置回退，不做单字段忽略。
- 方向映射固定为 h=`dx -step, dy 0`、l=`+step, 0`、k=`0, -step`、j=`0, +step`。
- 不做持续按住加速、速度曲线、累计位移或 KeyUp 提交。每次热键 `KeyDown` 和每次系统自动重复都独立提交同样的固定步长。
- 不持久化浮窗 frame；该能力只即时改变真实窗口几何。

### FloatingMove IPC 与 CLI

- 新增 `FloatingMove` RPC method，wire 名称为 `floatingMove`，参数只有带符号数值 `dx`、`dy`。
- `dx`、`dy` 必须是有限数；两者都必须提供。零值合法，`0/0` 是 no-op。非法输入在写入前整体拒绝，不允许只应用一个轴。
- 没有 Floating Focus 时返回 `noFloatingFocus`；目标浮窗不可移动或平台拒绝写入时返回明确失败，且不修改布局真值。
- CLI 入口固定为 `spool floating move --dx N --dy M`，两个选项都必须显式给出；退出码、帮助和输出遵循现有 CLI geometry command 约定。
- `FloatingMove` RPC 与 generated Swift protocol 同步，保持 `spool-rpc-v1` 的现有 schema 标识。

### 几何与安全边界

- 位移以真实窗口当前 frame 为基准，只改变 origin，不改变 size。
- 窗口所在显示器取当前拥有该 frame 的显示器；显示器事实不可读时失败且不写窗口。
- 纯像素规则只做安全 clamp，不做边缘吸附、网格、相对位置映射或跨显示器迁移。
- 当窗口能在当前显示器 `visibleFrame` 内完整容纳时，clamp 后整个 frame 留在 `visibleFrame` 内。
- 当窗口在某轴大于 `visibleFrame`、无法完整容纳时，仍必须保留至少 40pt 标题栏可见，避免窗口被推到不可抓取的位置。
- 实际系统 clamp 导致的 frame 与请求不一致时，现有 geometry outcome 必须区分成功、拒绝与局部 clamp。

### Layout Geometry Echo 与状态隔离

- Floating Move 的写入进入现有 Settling Gate。成功写入后，目标窗口对应的 `WindowMoved` / `WindowResized` 回声按 Layout Geometry Echo 吸收。
- 回声抑制只在窗口与短时窗匹配时生效；无关窗口的真实 `WindowMoved` 仍产生 Dirty Mark，其他事实类型也不被吞掉。
- Floating Move 不进入 settled layout pass，不调用 layout apply，不修改 Window Chain、Slot Profile、Focus Owner、Floating Layer 栈序或 MRU 序。
- Floating Move 之后 Scheduler 无可取 Dirty Mark，`completedReconciles` 不增加，且没有目标窗口之外的几何写入。

### 显示器迁移收窄

- `moveContainerToDisplay` 的方向和精确 DisplayID 两条路径都只接受平铺容器。
- 浮窗焦点直接返回新增 outcome `requiresTilingContainer`；不得复用 `unsupported`、`noFocusedContainer` 或 silent no-op。
- 被拒绝时不得读取或写入浮窗 frame、不得调用 Space 迁移、不得切换 Space、不得改变 follow、Focus Owner、Window Chain、Slot Profile、Space membership 或显示器事实。
- Floating Container 可以继续通过既有 Container 操作迁移到其他 Space；移除的只是跨显示器迁移。浮窗跨显示器改由原生鼠标拖动或当前显示器内的 Floating Move 完成。
- 删除浮窗专用的显示器间相对 frame 映射与 `movedGeometryFailed` 分支。若该 outcome 不再有其他调用者，一并删除，避免留下不可达 API。
- 现有方向与精确 DisplayID 的平铺迁移、follow 与恢复行为保持不变。

### 文档与架构决策

- 新增 ADR-0019，明确显示器迁移只作用于平铺容器，并部分取代 ADR-0012 中浮窗可跨显示器迁移的结论。
- ADR-0012 保留历史正文，只增加状态说明指向 ADR-0019；两层共享 Container 身份与浮窗跨 Space 能力继续有效。
- command-flow、CLI help、真机 runbook 与覆盖账本在同一实现中同步新语义。
- 历史 `.scratch/container-commands` 文档保持历史原样，不追改。

## 测试决策

**什么算好测试。** 只测调用方可观察的结果：Focus Domain 决定哪条命令执行、真实 frame 如何变化、clamp 结果、RPC/CLI 结果、Scheduler 是否收到 Dirty Mark、Reconcile 是否运行，以及 Window Chain/Slot Profile/Focus Owner 是否保持。不要断言内部函数调用顺序或为测试暴露 production 可变旁路。

**最高且唯一的确定性 seam。** 主行为使用现有 `EngineHost` + scripted Desktop/Writer/fake diagnostics 场景。它能同时观察热键后的命令结果、frame 写入、Space membership、Scheduler、Reconcile 计数与引擎状态，不需要新增第二套测试 seam。配置解析继续使用现有 Lua config seam；wire/CLI 只使用现有 RPC 与真实临时 socket 契约测试。

**必须覆盖的确定性行为：**

- `floatingMoveStep` 默认 24，配置可覆盖，非法值整份回退。
- Floating Domain 下四个方向生成正确 `dx/dy`；Tiling Domain 下同样请求仍执行 directional swap。
- `alt+f` 两个方向切层后 Focus Owner 立即进入目标域，下一次方向请求按新域执行。
- 每次逻辑 `KeyDown` 对应一次固定位移；不因自动重复产生加速或累计，测试不读取真实键盘计时。
- FloatingMove 只写一次目标浮窗，只改变 origin，并正确报告 applied / clamped / refused / noFloatingFocus。
- 可见区域 clamp、超大窗口 40pt 标题栏可见、显示器事实不可读时不写入。
- 强 Dirty Mark 契约：建立 Window Chain 与聚焦浮窗，快照链/profile/Focus Owner，发送 FloatingMove 并注入匹配几何回声；断言无 Dirty Mark、无 Reconcile、无其他窗口写入，且所有状态不变。
- 反证：无关窗口的真实 `WindowMoved` 在 Floating Move 后仍置脏；真实 `WindowResized` 与其他事实类型也不被错误吞掉。
- RPC 缺参、非有限数、非法参数整体拒绝；`0/0` no-op；Tiling Focus 返回 `noFloatingFocus`。
- CLI `floating move --dx N --dy M` 经真实临时 Local IPC 往返，退出码与帮助符合既有 CLI 契约。
- `moveContainerToDisplay` 的平铺方向与精确 DisplayID 路径仍完整工作，包含 follow 与恢复。
- 浮窗焦点调用 `moveContainerToDisplay` 返回 `requiresTilingContainer`，且 Space membership、frame、Focus Owner、Window Chain、Slot Profile、follow 均保持。
- 删除浮窗相对位置成功路径与“浮窗 frame 不可读取阻止跨屏迁移”失败路径；替换行为在同一提交更新覆盖账本。

**真机测试决策：**

- `RM-DISPLAY-003` 从浮窗 fixture 改为平铺容器 fixture，继续覆盖方向与精确 DisplayID、follow 和目标 Window Chain，并重新验证恢复。
- 新增独立 `RM-DISPLAY-004` 覆盖浮窗焦点的方向与精确 DisplayID 拒绝，验证 `requiresTilingContainer` 与零副作用；不再断言浮窗跨屏相对 geometry。
- 第二块显示器和 display move target 缺失时保持 `BLOCKED`，不得把确定性测试写成真机通过。
- 浮窗键盘路径的真实全局热键与 AX 写入行为需要现有 `input-monitoring` / Accessibility 真机层次证明；具体 run case 在实现时按现有 hotkey regression 分配，不新增没有证据价值的重复 case。

**测试先例。** 复用现有 `EngineHost` scripted floating geometry、settled layout echo suppression、keyboard router、config parsing、真实临时 socket CLI 和 `RM-DISPLAY-003` / `RM-DISPLAY-004` 测试形态。

## 不在范围内

- 新增浮窗专用键位、按住加速、动画、惯性、撤销栈或持久化浮窗 frame。
- 边缘吸附、网格吸附、显示器间相对位置保持或自动跨屏。
- 修改 Floating Layer 的栈序、MRU 规则、Swap 语义或 Floating Container 的跨 Space 能力。
- 修改 Window Chain、Slot Profile、Spine Tree 或平铺 swap 的既有几何语义。
- 新增 App UI 菜单入口。
- 追改历史 `.scratch/container-commands` 的已归档规格与 ticket。
- 用确定性测试代替 `RM-DISPLAY-003` 或其他真机 profile。

## 补充说明

- 本规格继续使用 ADR-0004、ADR-0012、ADR-0014、ADR-0016 与 ADR-0017 的既有边界；新决策见 ADR-0019。
- 当前工作机 preflight 为 `display_count = 1`，`multi_display` 与 `display_move_targets` 为 `BLOCKED`。显示器迁移相关 ticket 在真实双屏证据补齐前不得宣称完成。
- 覆盖变化必须遵守 `.scratch/rust-core-rewrite/test-ledger.toml` 的同一提交更新规则。
- 实现阶段必须遵守现有 verification 流程；特别是 `spool-platform`、窗口写入与真实热键路径所需的 real-machine regression 不得省略。

## 实现 ticket

1. [01: Floating Move 像素命令与安全几何](issues/01-floating-move-pixel-command.md)
2. [02: 按 Focus Domain 分派 alt+shift+hjkl](issues/02-focus-domain-hotkey-dispatch.md)
3. [03: 显示器迁移收窄为平铺容器](issues/03-display-move-requires-tiling.md)
