# Focus backdrop 跟手延迟

Status: implemented

**决策来源:** 用户已确认的 grill 结论（2026-11-23）；C 方案已合入 `main`（`fix/ax-messaging-timeout` `1a02d257`）。

## 现象

切换焦点时，焦点气泡（Focus Backdrop）慢半拍才跳到新位置。用户按 Spool 的焦点命令（如 `alt+h/j/k/l`）或点击/激活另一个应用导致系统焦点变化时，气泡仍停留在旧 Focus Owner 的槽位，过一段时间才跟上。

## 已核实成因

### C 方案已经落地

原先主线程同步读真实窗口 AX frame 的问题已由 C 方案修掉：`SystemDesktop::live_window` 现在读后台维护的 `WindowSnapshotCache`，不再在主循环里同步调用 AX。

因此「切焦点时同步读一次 `desktop.live_window`，正常 5–20ms、繁忙或超时 100–250ms」这一条只在缓存失效窗口内仍然成立，不是持续 AX 阻塞。

### 仍然存在的失效窗口

- `SystemWindowWriter::activate` / `raise` 在写入后立即 `invalidate` 整个快照。
- `NSWorkspaceDidActivateApplicationNotification` 回调在入队 `SystemEvent::ApplicationActivated` 之前也先 `invalidate` 整个快照。
- `on_tick` 必须等后台产出一份**完整新快照**才运行 `sync_windows()` / `check_and_update_focus()`。
- 在上述窗口内，`focused_window()`、`live_window()` 以及焦点采纳都处于 “snapshot invalidated / warming”，焦点变化只能等下一份全量快照，典型是几十毫秒到几百毫秒。
- `present_focus_backdrop` 的整屏覆盖判断在 `read_live_window = true` 时还会同步读一次 live window；缓存失效时它得不到事实，当前按“不覆盖”处理。它不会直接阻塞气泡显示，但会让“整屏窗口是否画边框”的判断依赖这一代缓存，且让代码路径继续呈现为“先读后画”。

### 已排除

- 不是每个 Space 的 backdrop 窗口重建问题：`present` 对 `placed_rect` 未变的情况早返回，窗口按 Space 复用。
- 不是第一次进入 Space 的惰性建窗问题；该情形明确排除在本次范围外。

## 决定

采用 **A + B**，且 A 先生效、B 补全事实：

- **A：先按树几何摆放。** 焦点切换时，`FocusBackdropPlacement::for_tree` 算出的几何立即发布给 backdrop，不再让 live-window/coverage 读取挡在展示之前。整屏覆盖判断不能阻止气泡先出现。
- **B：扩展后台维护的焦点事实与每窗最近事实缓存。**
  - 每窗保留最近一次成功的 live-window 事实（frame、`is_full_screen` 等），该事实在 snapshot invalidate 后仍可用。
  - 后台维护当前 focused-window 事实；焦点采纳（`check_and_update_focus`）与 backdrop 的覆盖判断优先使用这些事实，不必等一份全量快照。
  - AX `AXFocusedWindowChanged` 通知在后台观察线程中刷新 focused-window 事实，不触发一次全量窗口快照；刷新失败时保留上一次可用事实。
  - 未知（从未成功读取、或事实已明确过期到不可用）时：立即显示树几何；绝不以“未知即隐藏/阻塞”处理。
  - 已知且为整屏/覆盖时：按现有策略不画气泡或隐藏气泡；只在已知事实成立时隐藏。
- **两条焦点路径都覆盖：** Spool 焦点命令，以及系统焦点变化（应用激活、点击）。
- **测试 seam。**
  - 主 seam：现有 `EngineHost` 行为 seam，通过 fake desktop/backdrop 观察焦点采纳和 backdrop 发布顺序，不新增 public platform seam。
  - 次 seam：`WindowSnapshotCacheState` 的状态测试，验证“最近事实在 invalidate 后仍可用 / 最新 publish 胜出 / 未知语义”。
- **首次进 Space 惰性建窗**不纳入本 spec。

## 依据

- 用户可见延迟的主要组成部分是“主循环等待后台快照完成”，不是 backdrop 窗口创建，也不是（C 之后）持续同步 AX。
- 焦点事实是窄而稳定的读模型：一个 focused window + 每窗最近 frame/fullscreen 事实，足以支撑焦点采纳和覆盖判断；不需要为 backdrop 再造一条同步读路径。
- “未知时先显示树几何”符合最小惊讶：焦点已经变了，用户应先看到气泡移动到新槽位；只有确定窗口整屏覆盖时才应隐藏。
- 现有 EngineHost 已有焦点行为测试与 fake backdrop 记录，适合在不增加新 public seam 的前提下锁定顺序与降级语义。
- 后台快照本身已统一维护窗口、focused 与 hidden 事实；扩展其“最近事实”是顺着现有数据流做深，而不是新增第二套读取系统。

## 测试决策

- 好测试只验证外部行为：焦点命令或系统焦点事件后，backdrop 在当前 tick 即发布新树几何；快照 pending / invalidated 不影响这一结果。
- 未知覆盖事实时气泡保持可见；已知整屏事实时才隐藏。
- `WindowSnapshotCacheState` 的测试只断言状态对外可观察的结果：失效后仍能拿到最近事实、后一次 publish 覆盖前一次、没有事实时返回未知。
- 不测私有方法或内部字段顺序；不在 fake 中重算期望几何，几何期望来自树与已知槽位。

## 不在范围内

- 首次进入某 Space 时惰性创建 backdrop 窗口。
- 真机性能采样、视觉观感验收、WindowServer 基线对照。
- 用动画或人为延迟掩盖滞后。
- 改变 Focus Owner 语义、Space/Focus 命令语义或 backdrop 的视觉规格。
- 其他 AX/CG 读取路径（restore、capture、split handles 等）的重构。
