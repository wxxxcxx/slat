# 动画与拖动跟手由替身承载：EUI 只服务 Park/Unpark，真实窗口只做端点瞬移

> Status: Accepted. 2026-12-17.
> 取代：ADR-0046（布局过渡由引擎逐帧写真实窗口 AX）。ADR-0046 的真实窗口逐帧 AX 时间线与其“直写路径由引擎自持逐帧写”路由整体退役；ADR-0044 / ADR-0041 的替身分层、身份换手顺序与 `Transition`/`Resident` 概念保留，并由本 ADR 重新收口。
> 起点：`.scratch/standin-animations/spec.md`（Item #196，票据 01–04）。

## 背景

ADR-0046 曾在真实窗口上自持逐帧 AX 时间线，并依赖时间线级 `AXEnhancedUserInterface`（EUI）抑制让应用不自行补间。Item #196 的真机实测与分析暴露了四个结构问题：

1. **EUI 抑制范围过宽**：时间线级开关在中途打断、窗口混合身份（真实窗与常驻替身同屏）和失败路径上难以保持一致；而 EUI 真正不可缺的只有把真实窗口移出屏幕（`Park`）与从屏外移回槽位（`Unpark`）这两条瞬时腿。
2. **真实窗口逐帧写代价高且受应用牵制**：逐帧 AX 写、写预算、降频和末帧回读都作用在应用进程上，慢应用与多窗口场景长尾明显。
3. **替身是 Slat 自有窗口**：`setFrame:display:` 无 AX、无 EUI、可 120fps 跟手；快照飞行与拖动跟手可以共用同一条替身路径。
4. **身份与视觉混在一起**：过渡态替身与常驻快照代理（Snapshot Proxy）若共用同一视觉与生命周期，会同时混淆“是否已停车”“是否显示红绿灯/遮罩带”和“截屏失败后如何处理”。

## 决策

**除 `Park` 与 `Unpark` 外，任何写入都不关闭 EUI；窗口的可见变化（离散过渡动画与分隔线拖动跟手）全部由替身承载，真实窗口只在端点做一次瞬时 `Park` 或 `Unpark`。**

### 1. EUI 抑制严格收窄到 `Park` / `Unpark`

- `WriteKind::Park` 与 `WriteKind::Unpark` 是全仓唯一触发 EUI 抑制的写入类型（含各自的 `interactive` 变体）；普通 `Place` 写入（无论是否动画意图）、替身 `setFrame`、截屏与诊断路径均不读写 EUI。
- 时间线级 `begin_frame_timeline` / `end_frame_timeline` EUI 开关删除；`Park` / `Unpark` 各自的“写前关、写完恢复”是唯一形式，错误路径同样恢复。
- 应用动画能力探测仍按 App 一次（关失败 Notice、恢复失败 Error，均不重复刷屏）；返回码不参与判定，成功只依据回读。

### 2. 真实窗口只做端点瞬移，可见变化由替身时间线承载

- 离散动作（快捷键交换、拖动交换、窗口开闭 reflow、比例快捷键、Monocle 进出/切焦点）：出发时若为真实窗口，先以 `Transition` 替身盖在原位并请求快照，再一次性 `Park` 移出屏幕；若已是常驻替身，跳过 `Park` 并保持 `Resident`。动作期间仅由引擎帧时间线驱动替身 `set_stand_in_frame`，不写真实窗口、不碰 EUI。
- 落地按最终槽位与窗口尺寸限制（`window_limits` / `accommodates`）逐窗结算：目标放得下真实窗口 → 一次性 `Unpark` 还原到位，写成功后 `dismiss`（仅 hide，不 retire）并 `unregister_snapshot`；目标放不下 → 转为/保持 `Resident` 常驻替身，不还原真实窗口。
- 起点即终点或无变化的动作不产生真实窗口写；任何“落地前”的中间状态都只体现在替身上。

### 3. 中途打断与重定向

- 动画在飞时被新目标打断：真实窗口留在停车位不动，替身从当前视觉帧直接重定向飞向最新目标（不回弹、不中途 `Unpark`），直到最终静止落地再决定是否还原。
- 手势（Slot Drag / Split Handle Drag / Monocle 等打断类）接管在飞窗口时同样停止替身时间线但不中途还原真实窗口；拖动结束或取消后再统一结算。
- 被接管的窗口在落地或取消后必须清空停车/替身状态，不残留孤立停车窗口。

### 4. 拖动分隔线全流程替身化

- **开始**：对当前 Space 受影响的平铺窗口，真实窗口以 `Transition` 替身盖在原位并一次性 `Park`；原本已是 `Resident` 的窗口跳过 `Park`、保持 `Resident`。若窗口已有在飞替身时间线，则从当前替身帧接管而不是先 `Unpark`。
- **拖动中**：更新 Slot Profile 比例并计算最新槽位矩形，每步只调用 `set_stand_in_frame` 实时缩放替身；拖动期间零真实窗口 AX 写、零 EUI 操作。
- **结束 / 取消**：按最终（取消时为恢复后的拖动前）Slot Profile 的几何与窗口尺寸限制逐窗结算；放得下走 `Unpark` + hide，放不下转 `Resident`。取消恢复拖动前 Slot Profile，不持久化拖动中的预览比例。

### 5. `Transition` 与 `Resident` 视觉/生命周期分离

- `StandInMode::Transition`：原样清晰截图、无模糊、不显示替身红绿灯与顶部遮罩带；用于过渡与拖动跟手。
- `StandInMode::Resident`：常驻 Snapshot Proxy，沿用模糊 + 红绿灯 + 遮罩带配置；目标放不下或原本就是常驻替身时使用。
- 替身窗口只在对应真实窗口销毁时 `retire`；中间隐藏一律 `dismiss`（hide），不得销毁重建。

### 6. 截屏失败的无图占位

- 截屏失败（权限被拒、不可用、解码失败）记录诊断并清空图片层，以 `StandInContent::Blank` 的无图占位替身照常完成动画与落地；不复用过期旧图，也不回退为直接写真实窗口。

## 测试与验收

- 确定性测试覆盖：`WriteKind` 仅 `Park` / `Unpark` 触发 EUI 抑制；离散动作全走替身单轨且仅端点 `Park` / `Unpark`；中途打断重定向不中途还原；`Transition` / `Resident` 模式分离与 `Blank` 无图占位；分隔线拖动四类（开始上替身停车且常驻替身跳过停车、拖动中只写替身帧零真实写、结束放得下 `Unpark` 放不下转 `Resident`、取消恢复比例并正确还原或保持替身）。
- 真机项（`待人工验收`）：真实应用上的过渡观感与时长一致性、拖分隔线 120fps 跟手与零闪烁、EUI 仅在停车/还原瞬间关闭且恢复正常、截屏失败无图占位观感。本 ADR 不声称真机通过。

## 为什么不是别的方案

- **保留真实窗口逐帧 AX 动画（ADR-0046 原方案）**：慢应用长尾、时间线级 EUI 抑制边界复杂，且拖动跟手仍要绕过 AX；替身自有窗口更便宜且可直接对齐同一几何。
- **保留直写路径由应用自行补间（ADR-0044 直写半边）**：时长与缓动随 App 变化、EUI 抑制仍须全程开启，且无法统一重定向语义。
- **拖动期间继续写真实窗口或逐步切换替身/真实身份**：会把 AX 延迟带回拖动路径，并在高频率下暴露真实窗口闪烁与 EUI 抖动；拖动全程只用替身，松手一次结算更稳定。

## 后果

- **退役**：`FrameAnimator` 只驱动 `stand_ins` 时间线；真实窗口逐帧 AX 动画轨道、写预算/降频/末帧回读及 `WriteAnimated` 分叉全部移除。
- **配置**：`layoutTransitionDurationMs` 仅作为替身时间线时长（默认 700ms，0 = 不动画）；`layoutTransitionAnimation` / `windowFrameAnimation` 仍为总开关（false → 全部瞬时）。具体配置解析以代码为准。
- **文档**：ADR-0044 的替身身份队列与分层保留；ADR-0046 标记 `Superseded by ADR-0047`。GLOSSARY 中 Frame Animation、Transition Kind、Stand-in 相关词条按本 ADR 口径维护。
- **真机验收**：上述真机项统一登记为 `待人工验收`，由 owner 在最终合入后执行。

## Amendment（2026-12-18）

- 经主线程清障与真机验收，替身飞行期不再由引擎逐帧 `set_stand_in_frame` 插值：起飞/重定向时一次性调用 `animate_stand_in_frame`，由平台以两段 `NSAnimationContext`（0s 钉住当前帧取消旧动画，再以 `duration` 与 `CAMediaTimingFunction(0.33, 1.0, 0.68, 1.0)` 驱动 `window.animator().setFrame_display`）完成补间；到期后引擎只写一次精确目标并完成落地。首次起飞落位与落地精确对齐仍使用瞬时 `set_stand_in_frame`。
- 过渡期停用 `NSVisualEffectView` 实时背板模糊（`Transition` 为 `Inactive`），转回 `Resident` 时恢复配置的 active state；`hasShadow`、圆角 `10.0` 与清晰截图不变。

## Amendment（2026-12-30）：替身飞行插值由 Engine 逐帧驱动，撤 NSAnimationContext

- **取代 2026-12-18 Amendment 的 AppKit 补间机制**：替身飞行的时间线（起飞、重定向、打断续飞、端点落地、缓动/透明度数学）归 `slat-engine` 持有；Engine 每 tick 用注入的 `now` 插值出中间帧，经 `place(Phase::Moving, frame)` 发给实现包；macos 实现包对自有替身 NSWindow 逐帧 `setFrame_display`（无 `NSAnimationContext`，无 QuartzCore completion 回调）。到端点发 `place(Phase::Arrived, frame)` 完成落地。
- 动画帧网格与唯一 tick 调度一致（`loopHz`，默认 60，可配 120；不用 `CVDisplayLink`）；`layoutTransitionDurationMs` 仍为替身时间线时长（默认 700ms，0 = 不动画），结束判定与插值立即终止/重定向语义沿用 ADR-0047 §3/§4。
- 这是**显式行为变更**（帧网格与缓动由 Engine 执行，不再是 AppKit 自动补间）；真机对比手感登记「待人工验收」，不写通过。
- 其余决策（EUI 仅 `Park`/`Unpark`、替身承载可见变化、`Transition`/`Resident` 分离、无图占位）不变；三态载体选择与 StandInHost 归 `slat-platform-macos` 实现包（见 ADR-0049）。
