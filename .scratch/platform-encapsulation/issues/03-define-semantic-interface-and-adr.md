# 03: 定稿核心双入口语义接口与平台保证 ADR

Status: ready-for-agent
Blocked by: 02
Requires: none

**需要构建：** 在核心 crate 内定义并导出语义级双入口协议（`handle_event(CoreEvent) -> Vec<Effect>` 与 `handle_command(CoreCommand) -> (CommandOutcome, Vec<Effect>)`），并以正式 ADR 与术语表更新固化边界契约：核心不变量为硬约束，平台层对事件流提供五条语义保证，布局 effect 只表达可见性意图而不暴露写入机制细节；此步为扩张期，与既有端口并存且不破坏任何现有路径。

- [x] 核心 crate 定义并导出 `CoreEvent`、`CoreCommand`、`CommandOutcome`、`Effect` 与纯状态机双入口骨架。
- [x] `WindowFacts` 仅包含自洽窗口事实，不携带 `WindowLimits`（三态渲染与尺寸限制判定整体归平台层）；`CoreCommand` 携带平台层入口刷新的焦点快照以承接 live-read fail-closed 语义。
- [x] `Effect` 中布局可见性意图只包含 `Place { id, frame }` 与 `Hide { id }`，不包含 `Park`、`Unpark`、`Reach`、`clamping`、`axes` 或 `interactive` 等平台写入机制字段；补齐 `Focus`、`Raise`、`MoveToSpace`、`SwitchSpace`、`CreateSpace`、`DestroySpace`、`MoveSpace`、`Minimize`、`Close`、`Fullscreen`、`QuitApp`、`WarpPointer`、`Notify`。
- [x] 编写正式 ADR 记录：核心硬不变量、3,200 行参考线触发机制、十项平台泄漏清单及其逐项堵法、五条平台事件保证（身份稳定、事实自洽、最终一致不回退、无回声、时序收敛）以及全量目标 effect diff 语义。
- [x] 同步更新 `GLOSSARY.md`：统一 Maximize 术语口径（退役 Monocle 命名），补充核心语义接口、焦点真值 vs MRU 焦点历史等词条。
- [x] 新旧接口并存阶段全仓编译、`./scripts/check` 与现有确定性测试全绿。
