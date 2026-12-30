# 07: 绞杀迁移——Maximize 进出与焦点退出策略

Status: ready-for-human
Blocked by: 05, 06
Requires: none

**需要构建：** 将 per-window Maximize（ADR-0023 Amendment）状态、进出命令与焦点自动退出策略迁入核心纯状态机：核心仅以 `Effect::Place`（目标窗最大化区域）与 `Effect::Hide`（同 Space 被挤出窗）声明意图，由平台层承接既有挤出/缩回替身动画与不可最大化窗口的收口，同时预留「隐藏目标窗时自动退出 Maximize」不变量并删除旧 Maximize 决策路径。

- [x] 核心状态机维护 per-Space Maximize 状态，处理 Maximize 进出、Maximize 期间平铺编辑 no-op 保护、以及聚焦同 Space 其他受管窗时自动退出 Maximize。
- [x] 确立并测试不变量：当目标窗离开或被视图隐藏时自动退出 Maximize，避免 Space 锁死。
- [x] 核心对 Maximize 进出仅输出语义级 `Place`（最大化目标窗）与 `Hide`（同 Space 其他非 pass-through 受管窗），并在退出时输出全量恢复的 `Place`；平台层据此执行既有挤出屏幕 / 缩回屏幕替身动画与 pass-through 窗口保留。
- [x] 明确「不可最大化窗口（`Unmaximizable`）」在语义边界上的收口方式（`WindowFacts::is_maximizable()` 能力位，非标准或不可调尺寸窗口返回 `CommandRejection::Unsupported`），并在测试中锁住该行为。
- [x] 核心与语义管道统一使用 Maximize 术语（旧 `engine_host/maximize/monocle.rs` 与 `slat-domain/known_spaces/monocle.rs` 待票据 10 全量拆轨时统一删除）；新增核心纯函数测试，既有 `slat-testkit` Maximize 回归测试全绿。
- [ ] 真机回归：Maximize 进出挤出/缩回替身动画、焦点切窗自动退出与拒绝 toast 无回归（`待人工验收`）。

## ADR-0048 §3 核心行数复核记录

与票据 08 合计核查见 `08-migrate-space-operations.md`。本次票据 07 新增 `maximize_commands.rs`（约 170 行），全部为纯 per-Space Maximize 状态迁移、焦点自动退出（ADR-0023 Amendment）、视图隐藏自动退出不变量与单窗填充矩形计算，零 IO、零时钟、零 `WindowLimits`、零动画中间态。结论：**接受新基线**。
