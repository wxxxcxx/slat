# 替身统一走截图，图标只作徽标

> **Status:** `ready-for-agent`

> 决策来源：`.scratch/standin-unify/grill-round-1.md` 的 9 条已定决策、ADR-0025「替身统一走截图，图标只作徽标」、ADR-0002「屏幕几何只由树结构与比例决定，绝不因窗口尺寸限制而扭曲」、ADR-0021「替身切换采用先覆盖后撤离的即时次序」、ADR-0024「替身 Space 错位靠销毁重建收敛，不做迁移」。

## 问题陈述

替身窗口（Overflow Proxy Window）目前按内容分成两层：容器还大于 `iconOnlyThreshold` 时呈现同比例缩放的截图（Snapshot Proxy），容器小到低于该阈值时退化为毛玻璃底板加居中应用图标、并且不再截图（Icon-Only Proxy）。同一个小容器在用户拖动分割把手时来回跨越 200×150 会在这两层之间反复切换，看起来像两种不同的东西；而截图权限被拒时，替身又会临时降级成第三种外观。用户看到的是：同样是被停放的窗口，有时是截图、有时只有图标，有时图标还铺满整块容器——同一容器在不同状态下的替身长得不一样，也无法一眼确认那个图标标识的就是场上这个替身。

## 解决方案

把替身的内容统一成一层——**有截图**：

- `WindowTileState` 从四态降为三态：Normal、Centered、Snapshot Proxy。删除 `IconOnlyProxy` 渲染态与对应的 `LayoutEffect::IconProxy`。
- 所有代理态都走 Snapshot Proxy：小容器也注册后台截图任务，按既有 `snapshotRefreshIntervalMs`（默认 500ms）统一节流，不额外降频。
- 应用图标不再是渲染态，而是**所有替身都带的徽标（badge）**：图标叠在截图之上、居中、定比，边长取 `min(宽, 高) * 0.4` 且不超过 48pt。它标明「这是替身窗口」，而不是「这个窗口没有截图」。
- 无截图时沿用现有 `Snapshot(None)` 语义：有旧帧就留旧帧，没有旧帧就是毛玻璃底板 + 居中徽标，永远不出现全空白替身。截图权限被拒或抓取失败并入这条「无截图」路径，只记诊断，不再单独降级成渲染态。
- 删除配置项 `iconOnlyThreshold`。用户既有 `config.lua` 里残留这个全局变量时静默忽略。

## 用户故事

1. 作为一个把容器拖到很窄的用户，我想让替身仍然显示截图，以便我还能看出那个窗口里是什么。
2. 作为一个在大小容器之间反复拖分割把手的用户，我想让替身只有一种外观，以便我不会看到它在两种样子之间来回跳。
3. 作为一个看到任何替身的用户，我想让每个替身都带应用图标，以便我一眼知道这是 Spool 立在场上的替身窗口，而不是真实窗口。
4. 作为一个截图尚未就绪的用户，我想看到毛玻璃底板加居中徽标，以便容器不会出现全空白。
5. 作为一个已经看过某个替身截图的用户，我想在截图刷新前继续看到旧帧，以便画面不会闪成空白。
6. 作为一个没有授予屏幕录制权限的用户，我想让替身显示底板加徽标而不是空窗，以便功能降级但不失效。
7. 作为一个没有授予屏幕录制权限的用户，我想让 Spool 如实记录一条诊断，以便我知道截图为什么一直没有出现。
8. 作为一个在小容器上关注开销的用户，我想让截图按统一的周期刷新，以便行为可预期，不再有「小容器不截图」这条隐式规则。
9. 作为一个维护者，我想让四态渲染变成三态，以便枚举、effect、文案与测试只有一套代理路径。
10. 作为一个写配置的用户，我想让 `iconOnlyThreshold` 从配置表里消失，以便配置项与真实行为一致。
11. 作为一个手上还留着旧 `config.lua` 的用户，我想让残留的 `iconOnlyThreshold` 被静默忽略，以便我的配置不会因为一项已删除字段而整份回退。
12. 作为一个读术语表的用户，我想看到「三态渲染」与「Stand-In Badge（替身徽标）」，以便文档与实现说的是同一件事。
13. 作为一个读 ADR 的未来维护者，我想看到 ADR-0025 记录「为什么统一走截图、为什么图标只作徽标」，以便不会有人把纯图标态当作被误删的功能加回来。
14. 作为一个做真机回归的维护者，我想让 `RM-CAPTURE-001` 与 system probe 的断言与三态模型一致，以便真机证据不会断言一个已删除的状态。
15. 作为一个使用错位重建的用户，我想让「放弃重建后的占位」是无截图的 Snapshot 占位（含徽标），以便它与新模型一致。
16. 作为一个审阅 standin-space 票的评审者，我想让那些票的依赖边指向这次统一，以便实现顺序反映真实依赖。

## 实现决策

### 三态渲染

- `WindowTileState` 只剩 Normal、Centered、Snapshot Proxy。装不下且低于最小约束时**一律**产出 Snapshot Proxy：仍计算 `target_aspect_ratio`、`best_capture_size` 与离屏停放矩形，不再按尺寸阈值分流。
- `LayoutEffect` 去掉 `IconProxy`；`prepare_effect` 只保留「present 截图内容 + register_snapshot」与「dismiss」两条代理分支。
- `StandInContent` 的 `IconOnly` 取值取消，只保留 `Snapshot(Option<WindowScreenshot>)`。内容层因此只有「有帧 / 无帧」两种状态，不再有第三个渲染态。

### 徽标

- 徽标在所有替身上都可见，叠在截图之上；现有 subview 次序（snapshot 在下、icon 在上）保留。
- 徽标几何居中定比：边长 = `min(容器宽, 容器高) * icon_side_fraction`（默认 0.4），上限 `icon_max_side`（48pt），在替身正中。应恢复 `8c93bba7` 里被 `67864fc6` 替换掉的那套居中定比 `icon_frame`，**不采用**铺满 bounds 的版本。
- 徽标的材质、居中比例与 48pt 上限是 `StandInPresentationSpec` 已承载的产品视觉值，不改 collection behavior、不改层级。

### 无截图与抓取失败

- 首次呈现用 `Snapshot(None)`；`ManagedStandIns` 已保留「有旧帧就留旧帧」的语义，这条不变。
- 截图权限被拒时，后台回 `PermissionDenied`：保持当前内容为无截图（留旧帧或仅徽标），并记诊断；不引入新的用户可见状态，也不反复切内容。它并入 `ManagedStandIns` 现有的无截图路径，不再有专门的降级渲染态。
- 抓取失败 / `Unavailable` 同样并入「无截图」路径，不触发降级渲染态。

### 配置

- 删除 `LayoutConfig.iconOnlyThreshold`、配置解析中的对应字段、README 配置表与相关测试。
- 用户 `config.lua` 里残留的顶层 `iconOnlyThreshold` 全局变量静默忽略——沿用现有「顶层未知字段被忽略」的解析规则，并补一条测试固定它。

### 文档同步

- GLOSSARY 的「四态渲染」改为「三态渲染」，删除 Icon-Only Proxy 条目，新增「Stand-In Badge（替身徽标）」。
- ADR-0002 中「四态降级」的列举按新模型修订，其主论点「几何不因窗口约束扭曲」不变。
- ADR-0024 后果段里「放弃重建时保留 `IconOnly` 占位」改为「保留无截图的 Snapshot 占位（含徽标）」。
- `RM-CAPTURE-001` 与 system probe 对 Icon-Only 的断言同步修订；probe 属代码，其修订写进 ticket 验收项，本轮文档只改 `docs/agents/real-machine-regression.md` 的文字。
- `.scratch/layout-core/spec.md` 的 §3.3/§3.4 加一条「已由 ADR-0025 取代」的注记，不重写历史。
- 新增 ADR-0025，记录决定、被否决的备选（保留 Icon-Only 离线态、把徽标做成可选配置），并交叉引用 ADR-0002、ADR-0021、ADR-0024。

## 测试决策

**什么算好测试。** 只测调用方可观察的事实：评估出的渲染态、`present` 收到的内容、截图是否被注册、徽标视图的 frame、配置解析结果。不断言私有函数调用顺序，不暴露 production 可变旁路。

**唯一确定性 seam。** 既有 `evaluate_window_state*` 与 `LayoutPass` / `prepare_effect` 上的 fake `StandInPresenter`，加上配置解析与 `StandInPresentationSpec` 的既有单测。徽标几何在平台层以纯函数单测（沿用 `assert_rect` 风格的既有先例）。

**必须覆盖的确定性行为：**

- 装不下且低于最小约束的小容器评估为 Snapshot Proxy（不再产出 Icon-Only），并带 `target_aspect_ratio` 与 `best_capture_size`。
- 任意代理态都注册截图 target；权限被拒后内容仍为无截图且记诊断；旧帧在新帧到达前保留。
- 配置里残留 `iconOnlyThreshold` 时整份配置不回退、其余字段照常生效。
- 徽标 frame 在 320×180 容器上是 48pt 居中（达到上限），在更小容器上按 0.4 定比，且始终居中。
- 三态模型下 Normal / Centered 的几何与切换次序（ADR-0021）不回归。

**真机测试决策：** `RM-CAPTURE-001` 的断言改为三态模型与徽标可见性；Space 场景沿用 `.scratch/standin-space` 的票 03。缺少 profile 时保持 BLOCKED，不以 deterministic 测试冒充 PASS。

## 不在范围内

- 不改变 collection behavior：仍是 `Transient | IgnoresCycle`、非 `Managed`、非 `CanJoinAllSpaces`。
- 不改离屏停放几何、Slot Profile、Window Chain、焦点与 Layout Memory 的真实窗口写入路径。
- 不新增徽标相关配置项（徽标常开，比例与上限属于产品视觉 spec）。
- 不改 standin-space 的 Space 对账语义，只把其中的 IconOnly 表述与依赖边对齐。
- 不移除截图管线，不改变 `snapshotRefreshIntervalMs` 的默认值与语义。

## 补充说明

- 本规格只定义待实现契约，不声明任何 ticket 已通过 deterministic、E2E、system 或真机验收。
- 统一后小容器也要截图，这是被显式接受的取舍（见 ADR-0025）；它推翻了 layout-core §3.4 的「纯图标态省开销」。
- 修改替身、呈现与布局记忆的实现票必须按仓库规则读取 `docs/agents/real-machine-regression.md`，并把真机项登记为 `待人工验收`。

## 实现 ticket

依赖顺序为 `01 -> 02`；`.scratch/standin-space` 的三张票改为阻塞于这两张。

1. [01: 替身内容统一为截图](issues/01-unify-standin-content-to-snapshot.md)
2. [02: 替身应用图标徽标](issues/02-standin-app-icon-badge.md)
