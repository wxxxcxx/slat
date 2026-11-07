# 文档未完成事项汇总

整理日期：2026-09-24。范围：`docs/` 的索引、ADR、wayfinding 子票、研究和验收报告；不将证据目录中的运行日志、第三方项目 TODO、历史方案的步骤直接当作当前待办。本次是**文档交叉核对**，没有重新运行源码测试或真机验收。未找到后续关闭记录不等于已经证明当前代码仍有该问题。

判断顺序：后续具体实施/验收记录优先于早期计划与页首状态；`resolved` 可能只表示决策完成，`open` 也可能只是忘了更新。下面优先级为本次建议，不是用户新批准的实施顺序。

## 1. 明确缺陷，优先核实与修复

### 退出/重启导致窗口逐次缩窄

- **文档状态：已修复并验收通过（`f466e9a` 于 2026-09-27 入库，验收记录为 2026-09-25）。** 9 月 19 日真机记录在优雅退出/重启后平铺窗口缩窄约 `2×padding` 的缺陷，已由提交 `f466e9a`（整个恢复决策改在原生空间进行，只在 `WindowApi` 边界换算一次）彻底修复并附带回归测试（`exit_preserves_native_frame_with_nonzero_padding`、`exit_reports_the_native_startup_frame_in_the_padded_space`），验收见 [Refactor acceptance, 2026-09-25](refactor-acceptance-2026-09-25.md) 与 [运行期状态地图](../wayfinding/runtime-state/map.md)。
- 来源：[runtime-state 05](../wayfinding/runtime-state/issues/05-exit-restore-padding-space.md)、[9 月 19 日真机记录](window-management-live-test-2026-09-19.md)、[9 月 25 日重构验收](refactor-acceptance-2026-09-25.md)。

## 2. 已确定方向，仍有实现或设计工作

| 项目 | 已有基础 | 文档明确剩余部分 | 来源 |
| --- | --- | --- | --- |
| 不可见 Space 的状态编辑与原生执行彻底分离 | 隐藏 Space 的宽高意图及原生布局写入已完成 | 方向/显示器边缘移动、原生操作及 `commands/admission.rs` 的可见 Space 选择仍有可见性门槛；下一片应逐项区分状态编辑与必须即时执行的操作，不能统一绕过原生保护 | [Native Inspection：Temporary boundary](../NATIVE_INSPECTION.md#temporary-first-version-mutation-visibility-boundary) |
| 稳定窗口访问层 | 调用普查仪表已实现，也有局部现场数据 | 完成有代表性的持续采集和分类；再决定 Known/Absent/Unknown 原因、能力快照 TTL/失效、按应用超时与退避/断路器、期望状态和有界复验契约。尚未形成后续设计票 | [访问层地图](../wayfinding/window-access-layer/map.md)、[调用普查](../wayfinding/window-access-layer/issues/01-call-census.md)、[可靠性研究](../research/ax-reliability-2026-09-17.md) |
| 统一日志与诊断 | `service logs`、若干定向诊断已存在 | 稳定事件名、run/operation 标识、失败链；统一有界异步存储与轮转；之后加入时间/级别/JSON/run 筛选。默认日志内容审计、丢记录和磁盘故障测试 | [日志计划](../LOGGING.md#log-information-plan-not-yet-implemented) |
| reconciliation 周期审计性能 | Bar 重复扫描、无谓重绘等已有修复 | 每秒审计仍被研究报告列为主要成本；完整耗时尚未归因，需决定审计语义再优化。修复后的点击到指示器端到端延迟未完整重测 | [Bar 延迟研究：限制](../research/bar-click-focus-latency-2026-09-12.md#limits-of-this-diagnosis) |

## 3. 尚待测量或裁决的研究

| 项目 | 尚待回答 | 边界与来源 |
| --- | --- | --- |
| 通用窗口准入规则 | `0x2/0x7`、attributes/tags 跨版本稳定性；第二支规则的实际命中对象；sheet 的 CloseButton；全屏列表行为；AXWindows 是否含子元素；最小化瞬间的事实冲突；Space membership 语义 | 需要联合候选记录、sheet 样本、mock 固件和明确降级策略。[待定七项与测试方法](../research/window-admission-rule-set-2026-09-18.md#6-规则待定项与测试方法) |
| 原生约束与私有读接口 | 原生约束采集器、约束/读回接缝是否值得落地；私有 API 的版本差异、无响应应用下读数、隐藏应用、frameBounds 与 selector 的确切含义；按数据判断懒取 AX 是否降低失效 | 属研究提案/验收缺口，不是已批准全部实施。旧文档中“非活动 Space 的 token 元素尚未验证”已有 9 月 18 日 Finder 补测，不能原样列为完全未知。[私有 API 研究 §8–9](../research/sip-on-private-api-2026-09-17.md)、[身份研究补测](../research/window-identity-2026-09-16.md) |
| 长期运行的窗口身份事实 | 极长会话/编号空间边界、AX 元素寿命与哈希复用等保证仍不足；身份票需按后续实验更新 | 已有 275 次循环未观察到编号复用；Finder 跨 AX 路径 hash 等价、AX 窗口号与 CG 对应已补测，不能继续当作完全没测。此票不再阻塞跨重启恢复，也不授权恢复旧的多判据 native-tab 方案。[27 号票](../wayfinding/declarative-state/issues/27-window-identity-verification.md)、[研究](../research/window-identity-2026-09-16.md)、[ADR 0013](../adr/0013-space-handover-only-native-identity.md) |

## 4. 实现已有，验收或覆盖仍未闭合

- **运行期对齐/Mission Control**：列宽、stack 高度、浮动拒绝诊断、取消会话准入闸门及推后判定已有实施记录。仍需真机验证概览期间继续写几何的行为；“新鲜稳定”当前采用连续两次相等并排除动画/手势，进一步强化尚无完成记录。启动保护的测试缺乏独立判别能力，文档已承认。[对齐票](../wayfinding/runtime-state/issues/01-alignment.md)、[准入票](../wayfinding/runtime-state/issues/02-admission.md)。
- **Native tab 扩展矩阵**：9 月 20 日 Finder/Ghostty 普通/快速切换、关闭、全屏焦点与隐藏邻窗已验收，不重复列为未完成；浮动窗口、多显示器全部排列、其他第三方 tab 实现仍未逐项真机覆盖。辅助面板插队的特定事件序列有回归测试，但最终真机未重新触发该干扰；隐藏窗口的 strip 匹配保护没有独立突变判别测试。[最终验收边界](native-tab-presentation-acceptance-2026-09-20.md#失败证据与覆盖边界)。
- **旧主程序审查的待核实假设**：目标显示器变化后的目标宽度准入、记录 tab group 外的原生关联、手势边缘 warp；空显示器指针导航是否应取消旧 pending follow。它们是旧报告的审查目标，未找到逐项关闭记录，不能宣称为已复现 bug；需要先检查后续重构是否已经覆盖。[最终 Remaining Scope](main-program-boundaries-2026-09-07.md#remaining-scope)。
- **正式发布门槛**：目标 macOS/硬件矩阵、显示器热插拔/AX 时序等完整桌面验收；Intel 原生 CI；Intel Nix 依赖支持及实际 Nix 构建；版本、最低 macOS、升级说明、签名/公证/分发要求。9 月 15 日只关闭了 Git flake 漏掉未跟踪源码的问题，ARM Nix 冷构建和 Intel lock 问题仍被记录为开放。9 月 20 日的局部真机成功不等于发布矩阵完成。[发布准备](release-readiness.md#release-decision)。

## 5. 明确暂缓或非承诺范围

- **规则字段扩充**：栈/tab 组合与顺序、列宽/高度偏好、每 Space 焦点、精确浮动位置、Space 归属。用户 9 月 16 日明确“都不先做”；保留待办，不应自动启动。[规则缺口票](../wayfinding/runtime-state/issues/04-rule-gaps.md)。
- **策略可选项**：系统 bundle 黑名单兜底、sticky 多 Space 布局归属、对已跟踪窗口实时撤销准入、所有动作能力菜单。文档只列边界或可选方案，不是当前已批准任务。[准入地图](../wayfinding/window-surface-admission/map.md)、[窗口策略](../WINDOW_POLICY.md)。
- 被明确否决的窗口管理器接口拆分和冗余 Submission 枚举，不列待办。[接口重构结论](window-manager-seam-deepening-2026-09-13.md)。

## 6. 文档状态清理（2026-09-24 已完成）

- ADR 0010 标记已实施；ADR 0011 区分核心实现完成与原生验收未完成。runtime-state 地图同步，03 持久化退役票关闭，01/02 明确仅剩证据与验收。
- 删除 01 票中浮动方案仍待选择的现行描述；02 票将已撤销写入屏障改为历史记录，明确推后判定已实施。
- CLI 设计/索引不再标 implementation in progress；保留不可见 Space 命令门槛等真实后续工作。
- AX 普查状态改为“局部实测已有，持续统计未完成”，不声称数据完全未采。
- 隐藏邻窗实施报告、两份早期 native-tab 失败报告、旧主程序审查及发布报告增加后续验收导航，旧版本证据仍保留。
- 声明式地图不再把已退役的跨重启恢复列为下一步。原有锚点研究已带 ADR 0013 取代标记，继续保留。
- resolved 命令准入子票的空复选框改为历史验收标准并链接实施状态，没有伪造本次测试结果。

本次仅清理文档。未关闭仍缺证据的原生验收、发布门槛、退出缩窄缺陷或用户明确暂缓的规则工作。

## 建议下一步

1. 先核实退出/重启缩窄问题，这是仍有明确真机缺陷记录的项目。
2. 文档状态已同步；后续按具体实施/验收记录维护，不重复实现已完成切片。
3. 补齐运行期对齐、Mission Control 与多显示器验收。
4. 做 AX/CG 持续采集，再决定访问层和准入规则；不要先堆叠新后备机制。
5. 其余实现与发布工作按需求单独排期，规则扩充继续保持暂缓。
