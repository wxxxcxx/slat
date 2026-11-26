# Spool Space Handles 规格（比例调节把手属于某个 Space）

> **Status:** `ready-for-agent`

## 问题陈述

Split Handle 已经从 Window Chain 与 Slot Profile 派生，平台层也已经按 Space 保存窗口实例，但生命周期仍不完整：

1. 显式切 Space 不立即收敛旧 Space 的把手，依赖后续系统事件或下一趟对账。
2. Visible Space 的把手只在布局路径顺带刷新；不应用布局的同步可能留下过期的可见性或几何。
3. 活动 Split Handle 拖动没有绑定 Space；它依赖全局 `SpaceChanged` 取消，显式切换或焦点驱动的 Space 变化可能让同一手势短暂作用于新的当前 Space。
4. 多显示器时，把手的可显示集合没有集中表达为“每个 Visible Space + 它的 owner display + 可调边界”，难以证明空 Space、仅浮窗 Space 或无平铺窗口的屏不会残留把手。
5. 现有术语只说“边界存在就一直可见”，没有表达 Visible Space 限定；焦点与 maximize 的交互也未记录。

## 解决方案

把 Split Handle 视为某个 Space 的附属呈现，而不是 daemon 全局浮层：

- 每个 Known Space 的把手由该 Space 的 Window Chain 与 Slot Profile 派生；把手本身不是持久状态。
- 一个 Space 只有作为 Visible Space 时才呈现自己的把手；**窗口实例按 Space 常驻**，切走时由 macOS 的 Space affinity 自动隐藏（daemon 不 `orderOut`、不销毁），切回时在同一帧显示并按原 Chain、Profile 和几何恢复。见 ADR-0028。
- 各 Visible Space 按各自 owner display 的 `visibleFrame` 独立计算；同一 Space 出现在多个显示器的数据中时只使用唯一 owner display。
- 没有可调 Split 边界的 Space 不产生把手；只有浮窗或没有平铺窗口的屏自然没有把手。
- 活动拖动绑定开始时的 Space。该 Space 离开 Visible Space、归属显示变化或显式切走时，结束手势、收起把手、复位 cursor、释放 Gate，且不把拖动状态带到新 Space。
- Split Handle 使用与替身一致的 Spool-owned、非激活呈现语义：不抢键盘焦点，不进入 Window Chain、Floating Layer、Focus Owner 或 managed Window Class，不参与窗口层级与焦点判断。

## 用户故事

1. 作为一个在多个 Space 之间切换的用户，我想让每个 Space 只显示自己的比例把手，以便切走时看不到旧 Space 的控件。
2. 作为一个反复切换 Space 的用户，我想在切回原 Space 时复用原来的把手位置与比例，以便布局状态保持稳定。
3. 作为一个调整过比例的用户的，我想让每个 Space 的比例独立保存，以便一个 Space 的拖动不会改变另一个 Space。
4. 作为一个拖动把手时切换 Space 的用户，我想让本次拖动立即中止并收起，以便它不会在新 Space 继续生效。
5. 作为一个拖动途中切换 Space 又切回的用户，我想看到该 Space 已生效的比例与完整把手，而不是恢复一个隐藏的拖动会话。
6. 作为一个使用多块显示器的用户，我想让每块显示有平铺窗口的屏显示自己 Visible Space 的把手，以便多屏布局可分别调整。
7. 作为一个在多屏上显示不同 Space 的用户，我想让切换一块屏幕的 Space 不打断另一块屏幕上无关的拖动，以便多屏操作保持局部性。
8. 作为一个显示空 Space 或仅有浮窗的用户，我想让该屏没有无意义的 Split Handle，以便控件只出现在可调整的平铺边界上。
9. 作为一个在同一 Space 内把焦点移到浮窗的用户，我想让原有平铺把手保持可见，以便焦点变化不会造成控件闪烁。
10. 作为一个把焦点移到另一个 Space 的用户的，我想让可见性随 Space 切换收敛，而不是由 Focus Owner 单独决定，以便把手始终表达布局结构。
11. 作为一个使用 macOS 全屏或窗口缩放的用户，我想让把手仍由 Chain 与 Profile 的可用边界决定，以便系统行为不会形成第二套布局真值。
12. 作为一个使用键盘操作的用户，我想让点击或悬停把手不抢走当前应用焦点，以便调整比例不中断输入。
13. 作为一个使用窗口切换器的用户，我想让把手窗口不进入应用窗口循环，也不成为 managed 窗口或焦点目标，以便层级判断仍只看见真实业务窗口。
14. 作为一个切换 Space 后立即观察桌面的用户，我想让旧把手随 Space 隐藏，而不是等待下一次完整布局，以便不出现错位或闪现。
15. 作为一个排障的开发者，我想让可观察行为在现有 host/presenter seam 上确定性地记录，以便不必为每个 Space 新建专用管理器。
16. 作为一个维护者，我想让术语和 ADR 明确“附属呈现不是持久状态”，以便未来不会把手把复制进 Known Space 的业务状态。
17. 作为一个只在单显示器上工作的用户，我想让单屏多 Space 的行为先独立正确，以便多屏增强不成为基本 Space 隔离的前置条件。

## 实现决策

- **领域对象仍是 Split Handle**：不新增 `SpaceHandle` 类型。`SplitHandlePlacement` 继续描述一个可调边界；Space 归属由呈现调用与拖动上下文携带。
- **拖动绑定 Space**：Split Handle 拖动状态在开始时记录 SpaceID。每次 motion 和 mouse-up 都必须验证该 Space 仍是当前 Space，并仍具有对应的可调边界；不匹配时取消，不执行 ratio 调整或交互布局。
- **取消不是事务回滚**：拖动期间已应用于该 Space Slot Profile 的比例保留，并且取消时持久化；切换 Space 只终止后续指针事件、cursor 与 Gate，不恢复旧手势。理由是比例在拖动中已经是实时布局预览，隐藏 Space 后回滚会造成用户看不见的尺寸变化。
- **Visible Space 是唯一呈现集合**：刷新把手时遍历当前 Visible Space 集合，从每个 Space 的 projection 计算边界，以 owner display 的 `visibleFrame` 得出手把。排序策略不会产生重复 Space。
- **不应用布局也要刷新控件**：只做成员/可见性同步时仍更新可见 Space 的 placements；不能把控件生命周期附属于一次 settled/interactive layout。不可见 Space 的把手窗口由 macOS 隐藏，daemon 不 `orderOut`。
- **取消不等于销毁**：Space/Display 事件只取消手势并释放 Gate/cursor/feedback；把手窗口常驻，只有边界消失、Space 不再 Known 或 daemon 停止时才销毁（ADR-0028）。
- **显式切换立即收敛**：成功的 Space 或 Focus Display 切换在更新当前 Space 后，使用新的 Visible Space 数据立即刷新把手可见集，不等系统通知。
- **系统事件延后到事实收敛**：Space/Display 系统事件仍只置 Dirty Mark；下一趟同步读到新的 Visible Space 后，仅取消其所属 Space 已不可见的交互。这样另一块显示器上的无关拖动不会被全局 `SpaceChanged` 误杀。
- **焦点不是可见性条件**：Focus Owner 变化不隐藏可见 Space 的把手。焦点切到不可见 Space 时，系统可见性变化负责隐藏旧集合；多屏上两个 Visible Space 的把手可共存。
- **maximize 不引入独立状态**：仓库没有 Spool-owned maximize/maximized 状态。原生全屏通过成员对账离开 Window Chain；单个窗口没有相邻 Slot；只有真实可调边界存在时才有把手。不得用外部窗口 frame 猜测新的 maximize 模式。
- **平台呈现保持非业务窗口语义**：Split Handle 是 nonactivating panel，使用 transient、单 Space collection affinity、忽略窗口循环，不加入所有 Space；它不进入窗体模型、焦点选择或 managed Window Class。
- **最高测试 seam**：复用 `EngineHost` 的系统事件、tick、显式切换和 pointer 入口，用现有 `InteractionPresenting` 记录每个 Space 的 placements、retain 集合与 cursor/Gate 状态。Domain 只测试拖动绑定 Space 的纯状态约束；平台只测试 nonactivating/collection/window exclusion 属性。无机器可证明的视觉结论不能由 fake 冒充。

## 测试决策

- 好测试验证用户可观察的最终集合与状态迁移，不断言 presenter 内部实现或 AppKit 对象数量增长。
- `EngineHost` 测试覆盖 A→B→A：A 不可见时其把手被隐藏，B 只收到 B 的 placements，返回 A 时复用 A 的原始几何与比例。
- `EngineHost` 测试覆盖显式 Space 切换和不应用布局的可见性同步，确保旧把手立即收敛，空/仅浮窗 Space 的 placements 为零。
- `EngineHost` pointer 测试覆盖拖动中其 Space 变为不可见：手柄结束、cursor 为 Arrow、Gate 不再阻塞、后续 motion 不修改任何 Space；另一 Visible Space 的拖动不受无关屏幕切换影响。
- Focus 测试覆盖同一 Visible Space 内 Focus Owner 变化不改变 Split Handle 集合。
- `SystemInteraction` 属性测试或系统 probe 覆盖 nonactivating、accepts first mouse、transient、`ignoresCycle`、非 `canJoinAllSpaces`、窗口循环排除及 managed/focus 集合排除。
- 真机环境可用时，用真实 A→B→A、拖动中切换与双屏不同 Visible Space 观察把手 on-screen、frame、数量和焦点；缺少 `multi-space`、`multi-display`、Accessibility 或 input monitoring profile 时保持 `BLOCKED`，不得写成 `PASS`。
- 先例：现有 `EngineHost` 的 Visible Space 同步与 Split Handle 当前 Space isolation 测试；系统 probe 的 Split Handle window attributes 与 pointer interaction。

## 不在范围内

- 新增最大化命令、持久化 maximize 状态或改变原生全屏语义。
- 改变 Slot Profile 的比例计算、min size、Gap、Split Handle 外观与命中尺寸。
- 把 Split Handle 变成可跨 Space 的全局浮层。
- 为中途取消的拖动引入事务日志或回滚协议。
- 支持同一 Space 在多个显示器重复呈现两套几何；仍以唯一 owner display 为准。
- 增加新 IPC/RPC、用户配置或 Swift App 业务逻辑。

## 补充说明

### 已定依据

- 把手是 Space 的附属 UI，不是全局浮层：平台窗口身份继续以 `(SpaceID, split, boundary)` 区分，Visible Space 决定是否呈现。
- 与替身窗口一致：非激活性、非 managed、非业务焦点与层级成员；不进入窗口观察事实。
- 拖动中切 Space：绑定 owner Space，失去可见性即中止；不跨 Space 延续手势。
- 多显示器：每个 Visible Space 使用唯一 owner display；没有平铺边界的屏不产生把手。

### grill 结论（最小惊讶原则）

- **焦点在别的 Space 窗口上**：不增加 Focus Owner 可见性门。若目标 Space 可见，其把手保留；若目标不可见，系统可见 Space 集合变化会让旧把手隐藏。把手表达布局结构而非焦点装饰，焦点变化不应引发闪烁。
- **maximize 交互**：不新增 maximize 状态。原生全屏/缩放最终只改变成员事实或可用 Split 边界；有边界则显示，无边界则隐藏。这样避免外部窗口 frame 成为第二套布局真值。
- **取消语义**：中止 = 停止指针跟踪、复位 cursor/Gate；**不 `orderOut`、不销毁把手窗口**，也不回滚已实时生效的 Slot Profile 比例。这是现有连续 resize 语义的最小惊讶延伸。见 ADR-0028。
- **多显示器取消范围**：只为拖动所属 Space/display 的可见性变化取消，另一块显示器上的无关 Space 切换不打断该拖动。
- **ADR/术语表**：新增 ADR-0022 记录“附属呈现而非持久状态”的跨层取舍；更新 Split Handle 定义，避免“全局常驻”的旧解读。ADR-0028（2026-11-24）进一步明确窗口常驻与 macOS 管理 Space 显隐。
