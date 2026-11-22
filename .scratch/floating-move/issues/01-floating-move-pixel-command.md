# 01: Floating Move 像素命令与安全几何

**需要构建：** 用户可以通过 `spool floating move --dx N --dy M` 与 `FloatingMove { dx, dy }` Local IPC 精确移动当前浮窗。移动只改变真实窗口 origin，遵守 visibleFrame 与标题栏可见性约束，并被识别为 Spool 自身几何回声，不污染布局状态或触发 Reconcile。

Blocked by: none

Requires: macos-27, accessibility

Status: claimed

- [ ] `floatingMoveStep` 的内置默认与 Bundled Default 都是 24pt；有限正数可以覆盖，非法值触发现有整份配置回退。
- [ ] IPC 新增 `floatingMove` / `FloatingMove { dx, dy }`，两个参数都必须提供且必须是有限数；零值合法，非法输入在写入前整体拒绝。
- [ ] generated Swift Local IPC protocol 与 Rust wire contract 同步，现有 `spool-rpc-v1` schema 标识保持一致。
- [ ] CLI 提供 `spool floating move --dx N --dy M`；帮助、缺参、非法数、连接失败与 geometry outcome 输出遵循现有 CLI 约定。
- [ ] Tiling Domain 或 `None` 焦点返回 `noFloatingFocus`；不可移动窗口返回明确拒绝，均不产生写入或状态变化。
- [ ] 成功移动只写目标浮窗一次且只改变 origin；可在当前显示器 `visibleFrame` 容纳时完整留在其中，超大窗口仍保留至少 40pt 标题栏可见。
- [ ] 显示器事实不可读、目标 frame 不可读或参数非法时整体失败，不做部分轴写入。
- [ ] EngineHost scripted seam 证明 Floating Move 后 Window Chain、Slot Profile、Focus Owner、Floating Layer 栈序与 MRU 序均不变。
- [ ] 强 Dirty Mark 契约：匹配的 `WindowMoved` / `WindowResized` 回声被吸收，Scheduler 无可取 Dirty Mark、Reconcile 计数不增加且没有其他窗口写入。
- [ ] 反证覆盖：无关窗口的真实 `WindowMoved` 仍置脏；其他事实类型与超出抑制窗的回声不被吞掉。
- [ ] 配置、domain geometry、RPC、CLI 与 EngineHost 的确定性测试通过，并在同一提交更新覆盖账本（若有测试删除或改名）。
