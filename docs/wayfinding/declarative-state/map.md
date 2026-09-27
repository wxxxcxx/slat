# Spool 声明式状态模型与迁移边界

Label: wayfinder:map
Status: resolved

> **2026-09-16 后续**：本图的恢复线（24 号票保存半、26/28/29 号票、25 号票 2026-09-15 裁决）已被 [ADR 0010](../../adr/0010-runtime-state-rebuilt-from-rules.md)（state 只在运行期存在）与 [ADR 0011](../../adr/0011-realization-outcomes-and-alignment.md)（结局三分类 + 对齐显示值）取代；落地与票面更新见 [运行期状态与实现对账](../runtime-state/map.md)。本图其余结论（列宽、高度、焦点激活、归属、浮动帧的运行时模型）仍然有效。

当前导航（2026-09-24）：列宽、stack 高度、焦点、Space 归属及浮动帧的运行期切片已有实施记录。跨重启保存/候选/导入线已由 [runtime-state 03](../runtime-state/issues/03-retire-persistence.md) 退役，不再是下一片。仍开放的是 [27 号平台事实研究](issues/27-window-identity-verification.md) 与 [运行期地图](../runtime-state/map.md) 列出的剩余项。Native tab 和相关焦点/边框的局部真机结果见 [9 月 20 日验收](../../reviews/native-tab-presentation-acceptance-2026-09-20.md)，不代表所有显示器/窗口模式都已覆盖。

## Destination

明确意图、观测和协调状态的归属与写入权限，确定外部操作、失败和生命周期政策，形成首个完整迁移切片的可实施规格及验收标准。覆盖布局、焦点和 Space 归属，本轮止于规划。

## Notes

- 本地 Markdown tracker；操作见 [tracker 约定](../../agents/issue-tracker.md)。通过子票 Status、Assignee、Blocked by 查询 frontier，不在此复制开放票列表。
- 以 [ADR 0006](../../adr/0006-declarative-state-driven-window-management.md) 为方向基线；术语见 [领域词汇](../../CONTEXT.md)。代码现状不是完整目标模型。
- 每轮读取 woz-wayfinder、woz-domain-modeling，设计模块时结合 woz-codebase-design；人类问题用 woz-grilling。以已读技能和用户持续授权为准，无需重复读取。
- 历史规划采用三专家政策；用户已取消该策略，后续直接推进，不启动三专家投票。历史专业建议不等于用户逐项亲自确认。
- 专家分歧已按用户要求逐项用具体例子解释，并分别获得用户裁决；19张决策票全部解决，规划地图关闭。
- 开发期无需旧兼容；完整跨重启恢复扩展、安装部署和实际桌面验收不在规划轮范围。用户随后已授权首片代码实现。
- [状态归属与迁移规格](spec.md)是已定稿的实施导航，决策细节只存子票；首片进展和验证见 [实施记录](implementation.md)。

- 列宽与排列/stack高度已提交；焦点切片的代码差距、实施边界和验收见 [焦点偏好、激活请求与实际焦点的完整迁移切片](issues/21-focus-activation.md)。用户继续授权后已实现焦点切片；最新验证见实施记录。

## Decisions so far

- [焦点请求的终态语义：临时撤离、per-Space 否决与请求终结](issues/30-focus-request-terminal-semantics.md) — 用户 2026-09-26 裁决修根因：临时撤离改记非终态 `Withdrawn`（不再把 `Confirmed` 写成 `Invalidated`）、让权否决落到每 Space 记忆而不改写 `preference`、抑制谓词按 Space 收敛、探针耗尽落终态、门卫丢弃补日志；13/15/21 号票的一次尝试与让权政策一位不动。

## 历史规划决策与实施记录

以下保留规划演进。涉及保存/候选/导入的决定均已被 ADR 0010 取代；不得据此重新开启恢复实现。

- [范围、开发期原则与决策授权](issues/01-scope.md) — 确定规划终点、无旧兼容和专家共识自动推进授权。
- [外部操作如何取代旧意图](issues/02-external-policy.md) — 外部操作按领域政策接纳，未知不覆盖且不无限纠正。
- [能力约束下如何保留意图与派生有效目标](issues/03-constraints.md) — 保留原始意图，可信约束派生有效目标。
- [暂时失联与确认销毁的意图寿命](issues/04-lifecycle.md) — 暂缺保留、销毁终止对象意图；独立规则不随对象消失。

- [意图、焦点记忆与原生事实分别由谁写入](issues/05-state-ownership.md) — 分领域唯一 writer，Space 焦点记忆与 Session 激活/观测分离，归属与排列原子转移。
- [空列清理、Space 删除与窗口再归属如何保留布局](issues/08-topology-lifecycle.md) — 删除真空列、按确认归属确定性合并；拆分宽度另票记录。
- [外部变化与能力约束使用什么接纳证据](issues/06-evidence.md) — 回声、外部调整和约束分别取证，稳定读回不吞掉未满足意图。
- [最新意图的执行资格、重试和回执如何协调](issues/07-reconciliation.md) — 领域原子接纳、相关版本执行、有界重试及接纳/实现/保存分离。
- [来源不明的焦点竞争是否终止旧激活意图](issues/13-focus-yield.md) — 新鲜稳定竞争证据成立后让权，旧激活终态不复活。
- [配置、脚本与新格式恢复怎样形成初始意图](issues/09-state-import.md) — 显式字段与继承默认分开，新格式保存意图，导入不能覆盖本会话编辑。
- [首切片是否自动恢复跨进程窗口绑定](issues/16-first-slice-restore.md) — 首片仅持久化与导入基础，不提供真实跨进程恢复。
- [列宽意图、列身份与约束求解怎样表示](issues/17-layout-intent.md) — 显式逻辑槽宽、稳定列身份、同口径约束求交，禁止frame反向决定意图。
- [首个完整迁移切片及后续次序怎样验收](issues/10-migration.md) — 后台列宽端到端迁移，旧writer一并替换，后续排列/焦点/归属按依赖推进。
- [Space 拆分后的子列是否继承宽度意图](issues/11-split-width.md) — 用户确认复制原始宽度意图，子列独立演化。
- [外部几何接纳采用哪种稳定采样默认值](issues/12-stability-default.md) — 用户确认按窗口防抖，新相关事件延后计算，静默150ms后新鲜读回。
- [几何重试与被动确认采用什么预算](issues/14-retry-budget.md) — 用户确认含首次共3次尝试，250ms/1s/5s只读检查，提前成功即结束。
- [稳定竞争成立前是否允许焦点重试](issues/15-focus-retry.md) — 用户确认每次明确聚焦只尝试一次，之后只读，新操作才可再次发起。
- [新列默认宽度来自配置还是接纳时观测](issues/18-column-initialization.md) — 用户2026-09-13纠正：无明确设置或宽度规则的新列一次性采纳初始逻辑宽度，之后保留Absolute意图。
- [动画在终点前失败如何计入尝试预算](issues/19-animation-budget.md) — 用户确认开始实际调整即占一次，中途失败也计数，整段动画不逐帧扣次。

- [排列与 stack 高度如何成为独立意图](issues/20-stack-height.md) — 三专家一致采用项权重与纯派生，贯通后台排列、版本门和嵌套保存。

- 排列/stack高度切片已按20号票完成并记录，进展与验证见 [实施记录](implementation.md)。用户随后指示不再使用三专家策略。地图原19张票与20号票保持历史结论，实施期决策单独记录。

- [焦点偏好、激活请求与实际焦点的完整迁移切片](issues/21-focus-activation.md) — 已核对独立版本、单次尝试、让权证据与入口替换；焦点与后续目标 Space 归属切片均已实施（见 23 号票）。
- [目标 Space 归属的不变量与修复](issues/23-space-membership.md) — 用户裁决：归属必须始终指向存在的用户 Space；编辑当场拒绝或当场尝试（2 秒、不重试）；外部事件触发状态修复且不写原生；保留与否按「用户无法便宜重试且卡住常见持久」判据。已实施、验证并推送（6 笔）。
- [浮动窗口的完整迁移切片](issues/24-floating-windows.md) — 用户已裁决六项；已实施：帧权威切换（意图 + 约束派生 + 修复，不写原生）、保存与候选隔离；9+1 条测试，验证并推送。
- [跨重启恢复的入口票](issues/25-cross-restart-recovery.md) — 恢复地图的入口：身份连续性证据、恢复域与顺序、候选 vs 自动绑定、停机冲突、版本策略、呈现影响。用户 2026-09-15 已按票中七项倾向裁决；入口与所有者、Space 归属、焦点记忆三个域已实施（26/28/29 号票）。
- [恢复：每 Space 焦点记忆的候选与导入](issues/29-recovery-focus.md) — 第三个恢复域：保存每 Space 的偏好与逻辑选择，经同一入口按角色逐条证明后导入；无法解析的提示省略而非写成 null。已实施。

## Not yet specified

原规划的 19 张决策票已解决。后续实施已经进行；当前开放工作见上方导航，不应将规划关闭等同于所有实现和验收完成。

## 原规划范围与后续取代

原规划不包含安装部署和真机动作；后续实施与验收记录按各自版本判断，不能把规划时的“尚未执行”读作项目当前状态。旧格式迁移、跨 daemon 自动绑定和完整恢复原本在规划外，现已由 ADR 0010 明确退役，跨会话偏好改用规则。新增规则仍由用户明确暂缓，见 [runtime-state 04](../runtime-state/issues/04-rule-gaps.md)。
