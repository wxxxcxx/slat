# 03: Visible Space 的完整对账与首次可见同步

Status: resolved

**需要构建：** 引擎能明确计算 Visible Space 集合，对所有当前可见 Space 执行完整 Reconcile / Sync Tick 与实际窗口写入；不可见 Space 只做成员对账。一个 Space 首次变为可见时，无论是否收到额外窗口事实，都自动补一趟完整对账。

**阻塞于：** 02 — 所有 Known Space 的全局成员对账


- [x] 引擎通过 Desktop Reading 计算 Visible Space 集合，并为后续多显示器扩展保留集合语义，而不是继续假设只有一个全局当前 Space。
- [x] 对每个 Visible Space 执行完整成员对账、完整 Sync Tick、布局计算和真实窗口写入；对不可见 Space 只保留已有的内存成员对账。
- [x] 保存上一次 Visible Space 集合；新进入该集合的 Space 即使没有窗口集合变化，也强制执行一次完整对账。
- [x] Space 切换事件仍作为快速提示保留，1 秒窗口集合轮询作为漏报兜底；两条路径共用同一个 Dirty Mark。
- [x] 不可见 Space 永不调用真实窗口写入；可见 Space 的关闭、隐藏、最小化、AX 不可解析和后台残留窗口继续按完整不可管理规则处理。
- [x] Visible Space 完整对账后，关闭窗口释放的容器由剩余窗口填满；树、槽位、比例和嵌套结构在只发生成员变化时保持不重建。
- [x] 测试覆盖：可见窗口关闭后自动回流；不可见 Space 变为可见时强制完整对账；不可见 Space 零窗口写入；切换 Space 后完整恢复布局。
- [x] 测试覆盖：窗口集合无变化、Visible Space 集合变化时仍能触发正确对账且只执行一次。
- [x] 开工前与提交前各运行一次 `swift test`，测试声明数不得下降，且不使用 `--no-verify`。

## Answer

已实现并合入集成分支：合并提交 `dd84990`（实现提交 `befa08f`）。

- 新增集合化的 Visible Space 语义；所有 Known Space 做内存成员对账，所有 Visible Space 走完整 Sync Tick、布局与真实窗口写入。
- 保存上一 Visible 集合；新进入集合的 Space 即使窗口集合无变化也强制完整对账。Space 切换和 session 轮询共用同一个 Dirty Mark。
- 不可见 Space 不进入布局及真实写入路径；可见 Space 的关闭、隐藏、最小化、AX 不可解析和后台残留均释放槽位，剩余窗口回流。
- 成员变化保留树身份、槽位比例与嵌套结构；首次采用/重建按 Space 归属过滤，避免把其他可见 Space 的窗口混入。
- 验证：`swift test` → 472 tests / 52 suites / 0 failures；测试声明数 583 → 593。

本票布局仍复用活动显示器几何；每屏 visibleFrame、同 Space 多屏确定性归属和非活动屏焦点规则由 ticket 04 完成。
