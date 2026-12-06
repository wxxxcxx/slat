# 04: 焦点真值化——删除内存焦点，两个来源（事件轨迹 + 实时查询），fail-closed

**需要构建：** 焦点只有一个真值：系统。键盘方向导航、swap、floating toggle、space/display move、`spool status`、`rules explain` 都基于真实焦点工作；切过 App、点过别的窗口或焦点在非受管窗口时，命令明确不操作并留下一条有界诊断，而不会作用在旧窗口上。引擎里不再有第二份焦点记录，同一 App 内切窗后的第一条命令也立刻正确。

**阻塞于：** 03「FocusChanged 领域事件与 Overlay 焦点发光环」

**状态：** ready-for-agent

**依据：** `.scratch/focus-truth-monocle/spec.md` §实现决策 C

- [ ] `KnownSpaceState.focus_owner` 与 ContainerTree 的持久焦点指针删除；domain 函数改为把焦点作为参数接收（`FocusOwner` 保留为一次解析的纯值），ContainerTree 只在单趟布局内携带焦点输入
- [ ] 两个合法来源：daemon 持有的「上一个焦点事件」`Option<WindowId>`（只由 `FocusChanged` 写入，命令永不写）供连续消费者（布局 Focused Container、EngineFacts 快照、Monocle、环去重、焦点窗口关闭后跟随）；`focused_window_now()` 供命令开始时的来源解析、IPC `status`、`rules explain`
- [ ] fail-closed：实时读错误、`None`、或焦点不在受管窗口时，需要焦点的命令不操作并记一条有界诊断；不回退任何旧值；`status.focused_window_id` 读失败为 `null`
- [ ] 命令激活目标后把自己刚激活的窗口显式传给后续步骤，不回读系统
- [ ] `FocusGuard` 收缩：删除 `suppressed_system_focus` 与对应重放逻辑（自己发起的激活同样要播环），保留有界读失败诊断与非标准窗口（sheet/dialog/菜单等）分类过滤
- [ ] 60 Hz tick 路径不调用 `focused_window_now()`（焦点来自事件轨迹）；`present_backdrop` 已不读焦点（票 02），其余调用点在票内逐处核对
- [ ] 测试：同一 App 切窗后导航/swap 作用在新窗口；焦点在非受管窗口时命令不操作且出诊断；读失败不回退旧值；焦点窗口关闭后按事件轨迹跟随邻居；`status` 与真实焦点一致
- [ ] 真机项登记为 `待人工验收`：切过 Chrome 再按方向键不作用于旧窗口、`status` 与系统一致
- [ ] `cargo test -p spool-domain -p spool-platform -p spool-daemon -p spool-cli` 全绿，`./scripts/check` 绿；未修改 `docs/`、`GLOSSARY.md`、`crates/spool-config`、`.scratch/focus-truth-monocle/spec.md`
