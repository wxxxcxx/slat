# Native tab 展示连续性：诊断与修复方案

日期：2026-09-20。范围：分析与方案；本轮不修改运行代码、不重启 daemon。

## 结论

当前实现保留了独立窗口的 ECS entity，却没有完整保留它在交接期间的展示连续性。
两条路径需要一起修复：暂时不可操作被投影为边框/布局槽位消失；Bar 用会变化的原生 WinID 作为动画身份。
仍以 [ADR 0012](../adr/0013-space-handover-only-native-identity.md) 的成对 Space handover 为唯一跨 surface 身份依据，不引入几何、标题、应用名或出现时间差判据。

## 已验证证据与边界

复用本机正在运行的 daemon 日志，未执行新的桌面操作。原始来源：
[daemon.log](evidence/hidden-space-layout-acceptance-2026-09-20/daemon.log)。

| 已知切换 surface | 空边框目标区间 | 时长 |
| --- | --- | --- |
| Finder 80657 ↔ 80659 | 9 次 | 32–192 ms |
| Ghostty 74437 / 74439 / 74441 | 30 次 | 38–125 ms |

每个区间均为：原目标 → `frames=[(1, None, None)]` → 不同原生 ID、相同矩形的新目标。
复现程序及输出：[checker](evidence/native-tab-presentation-diagnosis-2026-09-20/check_border_trace.py)、
[Finder](evidence/native-tab-presentation-diagnosis-2026-09-20/finder-border-check.json)、
[Ghostty](evidence/native-tab-presentation-diagnosis-2026-09-20/ghostty-border-check.json)。checker 检出断档返回 1。
冻结输入为 [overlay-targets.log](evidence/native-tab-presentation-diagnosis-2026-09-20/overlay-targets.log)，
原日志快照及源码哈希见 [manifest](evidence/native-tab-presentation-diagnosis-2026-09-20/manifest.json)。

这是展示目标断档的真机证据，不是高速像素录像，也不证明 macOS 窗口本体缩小。
输入 ID 来自已知切换场景，相同矩形只用于检查展示不连续，不能用于推断 tab 身份。
现有日志未启用 handover/Bar 细节追踪，因此不声称逐次验证了交接配对或 Bar 的实际绘制坐标。

Bar 的独立最小测试也已复现：三个图标位置保持 10/40/70，只将中间 native ID 从 2 改为 22。
“不应启动内容动画”的回归断言失败；行为刻画测试通过，证实中间过程出现四个窗口绘制项，旧、新项都在 40–70 之间移动且透明度下降。
OMP 在 `/tmp/spool-pres-diagnosis` 副本添加测试，协调者审核夹具并独立重跑测试二进制，结果 1 passed / 1 expected failure，退出 101。
[测试补丁](evidence/native-tab-presentation-diagnosis-2026-09-20/bar-motion-regression.patch)及
[结果](evidence/native-tab-presentation-diagnosis-2026-09-20/bar-motion-regression.log)已留存；未向当前运行源码加入测试或修复。

## 代码链路

1. `src/ecs/reconcile.rs::suspend_window` 插入 `WindowUnavailable`、移除 `ObservedWindowFrame`；必要时让布局投影失效。
   `FocusCoordinator::suspend` 保留 Space selection，所以不是简单的“忘记选择窗口”。
2. `src/ecs/params.rs::Windows::get_tracked` 排除不可用窗口。
   `src/ecs/systems.rs::resolve_overlay_target` 因不可用或没有观察帧返回 `Ok(None)`，随后 `update_overlays` 发布空目标。
   `src/overlay.rs::update` 将 presentation 清空，后继 surface 到达后重新创建。
3. `src/bar/state.rs::window_record`、`src/ecs/layout.rs` 的布局投影也会排除标记为失效的不可用窗口。
   因此临时缺席可能导致列收缩、Bar 重排。此额外放大路径由代码确认存在，尚未逐帧证明它参与上述每次切换。
4. `src/ecs/handover.rs::replace_target` 保留 entity/列/意图，但替换 Window 的原生 ID。
   `src/bar/motion.rs::VisualItem::key` 用原生 ID 匹配动画；`advance` 把 ID 替换视为旧图标退出、新图标进入。
   `entry_rect` 取同 Space 最后一个窗口图标的位置，位于中间的图标因此会向末尾移动/从末尾移入。
5. 两条 successor 接入路径均复制原窗口 padding 并刷新 frame，目前没有证据支持另改 padding 初始化。
   边框在矩形不变时仅 ID 变化本身不会触发几何插值；已证实的边框问题是中间空目标。

## 修复设计

### A. 独立窗口展示身份与原生操作句柄分开

- 内部展示身份使用完整 ECS entity（含 generation）或等价稳定标识；不能使用会随交接变化的 Window incarnation。
- BarWindow → ItemKind → VisualItem 贯穿稳定身份；动画按它匹配。WinID 仍作为当前命令目标单独传递。
- Overlay 同样区分逻辑展示身份、最后确认矩形、原生 ID 元数据。
  实施审查补充：原生应用 ID 不参与 overlay 的 OS 排序；排序操作针对 overlay 自己的窗口。
  旧实现用应用 ID 变化触发 `needs_order`，导致自己的窗口 alpha 归零后重新绑定、显示。
  因此应以逻辑身份变化决定重排，同一 entity 的 ID 替换不能触发此绑定事务。
- ID-only handover 的最终状态只改变原生绑定；动画自然推导为零位移，不增加特殊位移动画、不关闭普通动画。
- 审核 Bar 点击和拖动：交接后命令解析到当前绑定；pending 时禁止使用过期 native ID。公共 wire schema 无必要不变更。

### B. 统一表达交接待定期，保持投影而暂停操作

- 从现有 SurfaceAdmissions/retirement 生命周期派生 Ready / Pending / Removed 的展示决策，供布局、Bar、边框共同消费。
- Pending 保留原 entity 的布局槽位、图标顺序和最后确认的边框矩形；不把暂时缺席发布为真实删除。
- 保留现有 AX 写入、raise/focus、身份和 Space 保护；不得全局放宽 `AvailableWindows`。
- 保存的展示矩形不是新 surface 的 `ObservedWindowFrame`，不能将旧几何伪装为新原生观察事实。
- 成对 Space handover 确认后，在同一发布阶段更新原生绑定及归一化后继几何，再输出展示状态；不发起额外焦点请求。
- 无配对、明确反证、退出或现有期限到期，走原有删除/普通接入规则。待定展示不是身份认定。
- 复用现有有界 intake/retirement 生命周期；不另加延时、防抖窗口、重试续期或备用匹配算法。
- 全屏、最小化、真实删除等已确认状态必须照常移除投影；尤其不能回归刚完成的隐藏 Space 全屏收缩功能。

### C. 由状态变化自然决定动画

tab 切换不改变独立外框数量、列顺序和目标几何时，Bar/边框应连续保持原样。
真实窗口增删、宽高调整及 tab bar 显隐引起的真实几何变化仍交给既有状态动画处理。
不能通过固定所有边框尺寸或冻结整个 Space 的 Bar 来掩盖问题。

## OMP 实施与验收拆分

1. 先补回归：三个图标固定布局，仅中间窗口 native ID 变化；全过程只有三个逻辑图标，中间项不漂移、不淡出，操作绑定更新。
2. ECS 多帧用例：withdrawal → pending → paired successor，及事件反序/快速重复切换；断言稳定 entity、列、展示身份和边框，无待定原生写入/焦点副作用。
3. 完成 A/B 的共同状态出口，避免布局、Bar、Overlay 各自推测生命周期；按上面顺序修复生产路径。
4. 负例：无 handover 到期、相同应用/相同矩形的独立新窗口、WID 重用、应用退出、真实关闭、全屏进出和不可见 Space 重排。
5. `cargo fmt`、`cargo test -p spool`、`cargo clippy`；交接时运行 workspace 测试。
6. 真机 Finder/Ghostty：从输入前开始连续采集至稳定之后；覆盖左右切换、快速往返、关闭选中 tab、最后一个 tab、独立窗口对照。
   同步记录 handover 判决、逻辑展示 ID、原生 ID、边框目标、Bar item 坐标/透明度和焦点，并用连续录屏验证视觉结果。
   不以稀疏快照或最终布局正确代替过程验收。

实施由 OMP 负责；协调者复核代码、负例和真机证据。当前报告只完成诊断与方案。
