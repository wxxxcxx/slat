# 替身控件住在替身窗口里：遮罩带常驻、控件悬停显形、只做会离开布局的动作

> Status: Accepted. 2026-11-24.
> 来源：`.scratch/standin-controls/research.md`、`.scratch/standin-controls/spec.md`、macOS 27 原型。

Snapshot Proxy 替身是真实窗口被 park 到屏幕外之后的唯一可见代表。它今天只显示截图与徽标：截图里带着真实窗口自己的红绿灯像素，但点击没有意义；用户也无法从替身上关闭、最小化或全屏那个真实窗口。直接点击替身会聚焦并激活屏外的真实窗口，用户看不到反馈。

决定：

1. **控件画在替身窗口内部**，不画在每 Space 的 T 层 overlay，也不进入私有 input shape。替身窗口本来就接收鼠标，且 overlay 规格已经规定 stand-in 永不进入 shape（`.scratch/overlay-composition/spec.md:74`）。点击仍由既有全局/本地 pointer stream 观察，在 Engine Loop 内决定，不新增 AppKit 交互子视图。
2. **模糊遮罩带常驻，控件悬停显形**。截图里原有的红绿灯必须始终被盖住；红黄绿默认完全透明，指针进入替身时淡入、离开时淡出。隐藏时控件不占命中，点击回到今天的替身聚焦行为。遮罩带不能用材质单独实现：原型证明 `NSVisualEffectView(.withinWindow)` + `maskImage` 虽然模糊了替身自己的截图，但材质太透，原红绿灯仍可辨认；必须叠加渐变的中性 veil（簇处 α≈0.8），推荐用截图自身的 downsample 模糊副本 + 2D 渐变遮罩，保证与截图逐像素对齐。
3. **只提供会改变布局资格的三个动作**：红=关闭、黄=最小化、绿=原生全屏。Zoom 被否决——zoom 后窗口仍可写，下一趟 Spool 对账会立刻按 Slot Profile 覆盖它；只有让窗口离开布局的动作在 Spool 下是稳定的。绿色悬停菜单同样不提供 macOS 半屏 tile。
4. **关闭与全屏先 reveal 再执行**：把真实窗口按缓存的替身矩形 `place_interactive` 并 activate，再按 AX 按钮。理由是关闭可能弹出保存 sheet（屏外不可见），全屏的 AppKit 语义偏向 frontmost 窗口且动画应从用户看到的矩形开始。最小化直接按，不 reveal。
5. **控件能力在 reconcile 边界探测并缓存**，不在 pointer 回调里读 AX。能力来自 `AXCloseButton` / `AXMinimizeButton` / `AXFullScreenButton` 属性、button 的 `AXPress` action 与 `AXEnabled`；缺失就隐藏，disabled 就置灰。`AXZoomButton` 不作为全屏依据。
6. **动作发出后进入 Control Action Grace**：在匹配事实（Vanished / Minimized / is_full_screen / SpaceChanged）或超时前，对该窗口跳过布局写入，避免 reconcile 在全屏动画或关闭过程中把它重新 park。成员对账照常，因此全屏/最小化窗口仍会被移出 Space。
7. **菜单用 Spool 自有的 child borderless NSPanel**，不使用 `NSPopover`：非激活、不成为 key、不加入所有 Space，随替身 dismiss / Space 切换关闭。

## 考虑过的方案

- **控件画在 T 层 overlay、把替身按钮矩形加进 input shape**：否决。推翻 overlay「shape 永远等于可交互把手并集、stand-in 永不进入 shape」的不变量，并让 hover 改变私有 shape；而替身窗口本来就有正确的 Space 归属、生命周期与像素坐标。
- **只画遮罩带、不提供控件**：不满足 owner 需求。
- **拒绝替身态全屏，要求先恢复真实窗口**：违背 owner「绿=切换全屏」的要求；reveal-first 已经解决了动画与可见性问题。
- **直接按 AX 按钮、不 reveal**：原型证明可行，但保存 sheet 与屏外动画不可接受；保留为失败后的简化路径。
- **`NSVisualEffectView` 材质 + mask 就够**：否决。原型像素采样显示原红像素在 0.62 veil 下仍明显偏红；必须提高 veil 或使用模糊副本。
- **`NSPopover` 做菜单**：否决。accessory app / 非激活 panel / 跨 Space 的行为没有文档保证，且自带箭头 chrome。
- **提供 zoom / 半屏**：否决。会被 Spool 的布局对账覆盖，属于假 affordance。

## 后果

- 替身窗口增加 band、veil、控件 layer 与一个共享菜单 panel；`StandInPresenter` 增加带默认实现的控件呈现方法，现有 fake 不受影响。
- `spool-domain::presentation` 增加 `StandInControlsPresentationSpec`；最初新增 `standinControls.enabled/blur` 配置（Item 202 已移除 `blur`，见后续修订）。平台层不得硬编码视觉 token。
- `WindowReading` 增加按需能力读取；`WindowWriting` 增加 close / enter_fullscreen。能力探测只在 reconcile 边界，pointer 路径保持零 AX 读。
- 全屏继续沿用「窗口离开布局、替身 dismiss、退出后成员对账重新加入」的既有语义；Spool 不管理 FullscreenApp Space。
- 真机验收必须覆盖第三方 app（Chrome / Telegram / Notes）与带未保存改动的关闭；原型只覆盖 Spool 自己的 AppKit 进程。

## 后续修订

- 2026-11-25：真机实测 0.85 在控件簇区域仍留约 15% 残差（聚焦窗口彩灯仍可辨认），平台期（控件簇命中包络）改为**完全不透明 α = 1.0**，作为固定规格；`band_veil_alpha`（默认 0.85）只控制平台期外的 fade。第 2 条中的「簇处 α≈0.8」是当时的原型取值，保留为历史记录。

- 2026-12-08（Item 202）：整图 CPU 高斯模糊流水线与 `standinControls.blur`/`blur_radius` 配置被彻底移除；旧配置中的 `standinControls.blur` 仅触发未知键警告并照常加载。截图始终是清晰原图，第 2 条的遮罩带保留但改由 `standinControls.enabled` 控制，band 内容改用清晰截图裁剪。常驻替身的新区分视觉（轻压暗、细虚线内框、右上角 `Preview` 胶囊）由领域层 `StandInResidentChromeSpec` 与 `standin_resident_chrome_layout` 定义，在 `Resident` 态显示、`Transition` 态隐藏；同时修复高度变化后红绿灯与遮罩带错位，所有尺寸同步点重排控件并让顶边元素顶部锚定。
