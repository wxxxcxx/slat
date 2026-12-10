# Toast 独立跨 Space 窗口与切 Space 零延迟触发

> **Status:** resolved（确定性实现与文档收口已落地并通过全量门禁；真机项 `RM-VISUAL-005` / `RM-VISUAL-006` 保持 `待人工验收`）
> **落地记录：** 代码见 `afec1eac`（每显示器常驻跨 Space 窗口）与 `ac89e39`（切 Space 发点解耦）；架构裁决见 ADR-0038 的 2026-12-10 Amendment，术语口径见 `GLOSSARY.md` 的 Toast / Interaction Overlay / Input Shape / Clear Tiling Presentation，真机判据见 `docs/agents/real-machine-regression.md` 的 `RM-VISUAL-005` / `RM-VISUAL-006`。

## 问题陈述

当前 Toast（瞬态提示）作为图层绘制在每个 Known Space 的 Interaction Overlay 面板上，带来两类问题：

1. **载体冗余与脆弱**：每增加一个 Known Space 就多维护一份 Toast 呈现槽位；首次切到尚未建面板的 Space 时要懒建 Overlay 并等待 Space affinity 回读，若过渡期间面板被系统绑定到错误 Space 触发重建，已在途的 Toast 会直接被丢弃。
2. **切换 Space 显示延迟明显**：
   - Space 切换的 Toast 目前挂在整趟 reconcile 的末尾；`SpaceChanged` 会立刻失效后台 AX 窗口快照，使事件后的第一趟 tick 必然延迟重排等待快照采集，再叠加布局同步与面板准备，用户切完 Space 后要等很久才看到 `3 / 4`。
   - 通过 spool 自身快捷键切 Space 时，主线程在合成手势后还要同步轮询等待系统过渡完成，Toast 被卡在整段过渡读回之后才出现。

## 解决方案

1. **将 Toast 从 Interaction Overlay 彻底拆出，改为每块显示器一个常驻跨 Space 透明窗口**：
   - Toast 不再归属单个 Space，也不再占用 Interaction Overlay 成员名额或依赖 Space affinity 状态机。
   - 每块活跃显示器维护一个常驻、透明、无阴影、整窗无条件点击穿透的 `Floating` 级非激活面板，跨所有桌面 Space 且允许覆盖在原生全屏 App 上方，在 Mission Control / Exposé 中自动隐藏、不参与窗口循环。
   - 无 Toast 播放时保持常驻空画板（零子图层），发 Toast 时只做图层挂载与 Core Animation 播放，消除窗口 order-in 延迟与抖动。
   - 多显示器下保持全局 latest-wins：新 Toast 落在目标显示器的 `visibleFrame` 顶部居中，并立即撤掉其他显示器仍在途的旧 Toast。
2. **将 Space 切换 Toast 的触发点从 reconcile 末尾彻底解耦**：
   - **spool 快捷键切 Space**：在目标 Space 与所属显示器解析完成、派发系统切换之前立即预发 `3 / 4`，使过渡动画期间即可看到提示；连按多次靠 latest-wins 自动替换为最新目标；随后系统落地通知到达同一 Space 时不重复弹出；若切换被拒绝或未生效，则回退去重状态以免影响下次切换。
   - **系统原生手势/快捷键切 Space**：在 `SpaceChanged` 系统事件入口立即按目标显示器的 Space 条发出 Toast，绕开 AX 快照失效门、reconcile 布局同步与拖拽/稳定门。

## 用户故事

1. 作为一名 macOS 平铺窗口管理器用户，我想在按下 spool 切 Space 快捷键的瞬间就看到目标序号提示（如 `3 / 4`），以便在系统过渡动画期间就确认自己切到了哪一屏，而不必等过渡和布局同步全部结束。
2. 作为一名频繁连按快捷键连续切多个 Space 的用户，我想每次按键都立即把前一条 Toast 替换成最新目标序号，且切完落地后不再重复弹第二遍，以便视觉反馈干脆利落。
3. 作为一名通过系统原生手势或系统快捷键切 Space 的用户，我想在系统通知到达后立即看到 `3 / 4`，不再被后台 AX 窗口快照重新采集或布局重排拖慢。
4. 作为一名同时在多个 Space 工作的用户，我想 Toast 独立于每个 Space 的 Interaction Overlay 运行，不再因为某个 Space 首次访问懒建面板或 affinity 重建而延迟或丢失提示。
5. 作为一名使用原生全屏 App 的用户，我想在全屏 Space 上方也能正常看到 Toast（例如切换 Space、切换平铺或跨屏聚焦），以便在全屏工作时不会丢失状态反馈。
6. 作为一名使用 Mission Control / Exposé 的用户，我想 Toast 窗口自动隐藏且不被摊开成普通窗口，也不出现在窗口循环列表里，以便不干扰系统桌面总览。
7. 作为一名多显示器用户，我想 Toast 始终出现在操作目标对应的那块显示器顶部居中，且跨屏连续触发时前一块屏上的旧 Toast 立即消失，以便屏幕任何时刻至多只有一条最新提示。
8. 作为一名正在点击或拖动窗口的用户，我想 Toast 窗口在任何时刻都无条件透传所有鼠标与触控事件，永不抢焦点、永不拦点击。
9. 作为一名使用 Global Pause 或关闭平铺的用户，我想在途 Toast 在全局清理时立即消失，但常驻空窗口保持驻留，恢复后下一次提示依旧即时出现。
10. 作为一名刚启动 daemon 或只在单 Space 显示器上工作的用户，我想启动时和单 Space 显示器上不误弹 `1 / 1` 或无意义的初始 Space 提示。
11. 作为一名已有配置的用户，我想原有的 `toast` 配置项（开关、时长、位置、阴影、描边）完全向后兼容，升级后无需改配置。

## 实现决策

- **窗口对象模型与架构边界**：
  - Toast 升级为独立于 Interaction Overlay 的常驻跨 Space 瞬态窗口对象，不再属于 Interaction Overlay 成员，也不再进入 Input Shape 计算与 SpaceAffinity 状态机。
  - 在领域呈现层扩展 `PresentationCollectionBehavior`，新增 `full_screen_auxiliary` 布尔位（既有 Interaction Overlay、Underlay、Proxy 全部保持 `false`）。
  - 在领域呈现层新增 `ToastWindowPresentationSpec` 作为独立 Toast 窗口策略的唯一真相源：窗口层级维持 `Floating`，collection behavior 为 `transient = true`、`ignores_cycle = true`、`can_join_all_spaces = true`、`full_screen_auxiliary = true`，整窗无条件 `ignores_mouse_events = true`。平台层只做原语映射，不得硬编码视觉或窗口策略常量。
- **多显示器与驻留策略**：
  - 平台层按活跃显示器集合维护每块显示器一个常驻 `ToastWindow`（Borderless + NonactivatingPanel、透明背景、无阴影、无条件点击穿透），空闲时保持 ordered-in 且子图层为空；显示器插拔或尺寸变化时同步增删或更新 frame（尺寸变化时撤掉该屏在途 Toast）。
  - 播放 Toast 遵循全局 latest-wins：新 Toast 播放前先撤掉所有其他显示器上仍在途的 Toast，再在目标显示器窗口内播放（保留既有样式构造方法、阴影/描边与顶部滑入/向上滑出 Core Animation 及 delegate 自删机制）。
  - 全局清理（如 Global Pause / 关闭平铺）清空所有显示器上的在途 Toast 图层，常驻窗口本身保持驻留直到显示器移除或 daemon 退出。
- **跨层交互契约与可观测事实**：
  - 引擎交互端口的 Toast 呈现契约以目标显示器标识、显示器整屏矩形与可用区矩形为锚点，不再以 `SpaceId` 作为窗口键；同步提供显示器集合变更的同步入口以维护常驻窗口生命周期。
  - 将 `active_toast_count` 从 `OverlayPanelFacts` 中移除，为独立 Toast 窗口建立专属事实快照 `ToastWindowFacts`（覆盖 `window_level`、collection behavior 全部四个位、`ignores_mouse_events`、`active_toast_count` 与 frame），并在确定性测试中显式断言 `collectionBehavior` 防止重演缺失位导致窗口进入 Mission Control 的历史事故。
  - 诊断继续沿用既有 `desktop` 分类与失败日志，不新增诊断分类枚举，也不强制接入 `spool status`。
- **Space 切换触发与去重机制**：
  - 移除 reconcile 末尾的 Space Toast 触发点。
  - spool 快捷键触发切 Space 时，在解析完目标 Space 与所属显示器后、派发切换手势之前立即预发 `3 / 4` Toast，并将去重状态机推进到目标 Space；若切换最终失败、被拒或未发生变化，将去重状态机回退至实际当前 Space。
  - 系统原生切换触发 `SpaceChanged` 时，在事件处理入口（AX 重注册、shape 刷新、backdrop 提交与 `mark_dirty` 之前）直接读取轻量显示器 Space 清单判定落地并立即发 Toast；若当前 Space 与已预发目标相同则跳过不重复发；首次启动观察与单 Space 显示器仍保持静默。
  - 原生切换暂不引入私有通知 SPI（`SLSRegisterConnectionNotifyProc`）。
- **文档与 ADR 修订**：
  - 修订 ADR-0038（更新 Toast Amendment 为独立跨 Space 窗口），并显式说明 ADR-0022 / ADR-0024 / ADR-0028 对 `canJoinAllSpaces` 的否决仅适用于具备 per-Space 归属语义的把手与替身，不适用于无状态的纯提示 Toast。
  - 同步更新术语表中 Toast、Interaction Overlay、Input Shape、Global Pause 词条与真机回归手册中的 Toast 验收条目。

## 测试决策

- **好测试标准**：只验证外部可观测行为与公开契约（呈现规格、窗口属性事实、触发时机与去重、多屏路由、Overlay 解耦），不耦合内部图层私有细节。
- **测试缝（优先复用既有高层 seam）**：
  1. **领域呈现层**：验证 `ToastWindowPresentationSpec` 默认策略（层级、collection behavior 四位与点击穿透）及既有 `ToastPresentationSpec` / `ToastText` 六场景行为不变。
  2. **平台 Toast 窗口层**：通过 `ToastWindowFacts` 显式断言 AppKit 窗口层级、四个 collection behavior 位与无条件点击穿透；验证每显示器常驻窗口增删与尺寸变更、跨屏全局 latest-wins、全局清理保留常驻窗口，以及 `OverlayPanelFacts` 已完全解耦 Toast。
  3. **Daemon 引擎宿主层（最高确定性 seam）**：复用既有 fake desktop + fake interaction 宿主测试，验证：
     - spool 快捷键切 Space 在切换执行前即发出 Toast，且随后同一目标的 `SpaceChanged` 不重复发；
     - 切换失败/被拒时去重状态回退，后续重切同一目标仍正常弹出；
     - 系统原生 `SpaceChanged` 在 AX 快照失效/预热中且 reconcile 未运行时即刻发出 Toast；
     - 启动首次观察不发、单 Space 不发、其余五类场景（Monocle、平铺开关、Stage Manager 暂停、窗口层级、比例预设、显示器聚焦/迁移）全部正常路由到目标显示器。
  4. **真机验收层**：更新并登记人工验收项，核验切 Space 过渡中即见、原生全屏 App 上方可见、Mission Control 自动隐藏、点击穿透与多显示器落点。

## 不在范围内

- 不引入私有 `SLSRegisterConnectionNotifyProc` 订阅更早的系统原生 Space 切换事件（保留为真机实测后的后续独立议题）。
- 不修改 Toast 视觉样式、动画曲线、文案内容与 `toast` 配置项 schema。
- 不将 `ToastWindowFacts` 暴露到 `spool status` 或 IPC 协议。
- 不改动其他三类屏幕对象（Interaction Overlay、Underlay、Proxy）的 per-Space 模型与 `can_join_all_spaces = false` 约束。

## 补充说明

- 跨 Space 窗口叠加 `FullScreenAuxiliary` 与 `Transient` 在本仓库属于首次落地能力，仓内尚无原生全屏 App 与 Mission Control 下的运行证据，必须在收尾阶段完成真机验收。
- 配置完全向后兼容，用户无需调整任何配置文件。
