# 02: Space 切换 Toast 发点解耦（快捷键发起即预发 + 原生切换通知入口即发）

**需要构建：** 将 Space 切换的 `3 / 4` Toast 触发点从整趟 reconcile 末尾彻底移除，改为按两条路径即时触发：通过 spool 快捷键切 Space 时，在目标 Space 与所属显示器解析完成后、派发系统切换之前立即预发 Toast（连按多次靠 latest-wins 自动替换为最新目标，落地到达同一 Space 不重复弹出，切换失败或被拒时回退去重状态）；通过系统原生手势/快捷键切 Space 时，在 `SpaceChanged` 事件处理入口立即读取显示器 Space 条并发出 Toast，不再等待 AX 窗口快照重新采集、reconcile 布局同步或稳定/拖拽门。

**阻塞于：** 01: 独立跨 Space Toast 窗口与 Overlay 解耦

**状态：** ready-for-agent

- [ ] reconcile 末尾不再负责 Space 切换 Toast 触发，解除对 AX 窗口快照代门、布局同步与 `Settling`/`Dragging` 门的依赖
- [ ] spool 快捷键切 Space 在派发切换手势前即预发 `3 / 4` Toast 到目标显示器；随后同一 Space 落地通知到达时不重复发；若切换失败、被拒或未改变 Space，去重状态回退到实际当前 Space 使后续重切仍能触发
- [ ] 系统原生 `SpaceChanged` 在事件入口（AX 重注册与 `mark_dirty` 之前）即发出 Toast；确定性测试证明 AX 快照失效/预热中且 `on_tick` 未运行时 Toast 已发出
- [ ] 启动首次观察与单 Space 显示器保持静默，不误弹 Toast；`cargo test --workspace` 与 `./scripts/check` 全绿
