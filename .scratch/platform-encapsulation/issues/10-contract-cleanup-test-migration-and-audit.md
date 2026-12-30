# 10: 收缩收尾——测试平移、双轨清理、核心不变量与行数审计

Status: ready-for-agent
Blocked by: 01, 09
Requires: none

**需要构建：** 完成绞杀者迁移的最终收缩：删除全部新旧并存的过渡适配代码，将引擎宿主中纯「命令→布局决策」行为测试平移为核心毫秒级纯状态机测试，对照核心硬不变量、十项泄漏清单与 3,200 行参考线完成复核并记录结论，以全量确定性套件绿灯和完整真机验收清单收口。

- [ ] 删除全部新旧双轨过渡适配代码与废弃旧路径，确认组合根（daemon）只保留装配与生命周期职责，不残留窗口管理决策逻辑。
- [ ] 将引擎宿主中「命令→布局/焦点/规则决策」类行为测试平移为核心纯状态机测试（零 mock、毫秒级）；平台层保留事件五条保证、替身与动画编排集成测试，并按仓库规则同步更新测试台账。
- [x] 逐项审计核心 crate：确认零违反硬不变量（无重试、超时、轮询、时钟、像素跟踪、AX 校验、动画中间态、平台失败 `Result`），十项泄漏清单全部闭环。
- [x] 统计核心 crate 生产行数并对照 3,200 行参考线；若超线，按 spec 规定记录复核结论（接受新基线 / 继续下沉 / 裁剪范围）。
- [x] 在最终代码树上运行完整确定性套件：`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build` 全部通过。
- [ ] 整理并登记本 spec 全部受影响真机回归用例为 `待人工验收` 清单，待人工执行真机验收后闭环（已整理 55 项清单于下文，待人工验收）。

## 当前进展与未完成项说明

- **已完成**：
  - `CoreMachine::handle_command` 补齐 `InsertFocused` / `InsertWindow` 并移除 `CommandRejection::NotImplemented`，全量 26 项 `CommandKind` 与 `PlatformEffectExecutor` 全量 15 项 `Effect` 均穷尽实现；`slat-core` 共 82 项纯函数测试（0.01s），`slat-daemon::semantic` 共 11 项平台集成测试。
  - 完成 `slat-core` 硬不变量与十项泄漏清单机械审计、3,200 行参考线复核、完整 7 项确定性门禁验证，以及 55 项真机验收清单整理。
- **待后续独立切流完成（对应前两项未勾选）**：
  - 生产 daemon 主循环仍运行于 `crates/slat-daemon/src/engine_host/`（49k 行 / 973 项受 `.scratch/rust-core-rewrite/test-ledger.toml` 保护的测试），`crates/slat-daemon/src/semantic/` 尚带 `#[cfg_attr(not(test), allow(dead_code))]` 未切换为唯一生产主循环。需另行按 `engine_host/` 子系统分批将生产主循环切流至 `SemanticTilingPipeline`、平移对应测试并同步更新 `test-ledger.toml`。

## ADR-0048 §2 硬不变量与 §6 十项泄漏清单审计

对 `crates/slat-core/src/` 全部 34 个生产 `.rs` 文件执行机械扫描（`rg` 检索 `std::(fs|net|os|process|thread|time)`、`Instant`/`Duration`/`SystemTime`、`unsafe`、`WindowLimits`/`LayoutMemory`/`WriteIntent`/`WriteKind`/`WriteAxes`/`Reach`/`WindowWriteError`/`ReadError`/`Indeterminate`/`StandIn`/`AXUIElement`/`CGWindow`/`SLS`/`NSWindow`/`sleep(`）：**生产代码 0 违规**（仅 3 处 doc 注释声明排除上述概念）。

| ADR-0048 审计项 | 结论 | 证据 |
| --- | --- | --- |
| 1. 无 IO 与无平台框架 / 无 `unsafe` | PASS | `#![forbid(unsafe_code)]`，`scripts/check-workspace` 强制 `slat-core` 零外部运行时依赖 |
| 2. 无时钟、无超时、无轮询 | PASS | 无 `std::time` / `Instant` / `Duration` / 定时器或冷却计数 |
| 3. 无重试与无写后校验 | PASS | 无 `LayoutMemory`、无实时窗口帧、无写后确认状态 |
| 4. 无像素级交互跟踪 | PASS | 手势收敛为离散 `SwapSlots` / `SetSlotProfileRatio` 命令 |
| 5. 无 `WindowLimits` 与无动画中间态 | PASS | `WindowFacts` 不含尺寸限制；三态与替身飞行严格位于 `slat-daemon::semantic` 及以下 |
| 6. 无 `Result` 式平台失败 | PASS | `handle_event` / `handle_command` 与 `Effect` 均无平台 `Result` 错误枚举 |
| ADR-0048 §6 十项泄漏清单（#1–#10） | PASS | `slat-core` 协议与状态机内零泄漏；全部 10 项在 `slat-daemon::semantic` 语义边界以下吸收 |

## ADR-0048 §3 核心行数复核记录

- **实测生产行数**：`slat-core` 共 **5,358 行**（34 个生产文件，最大单文件 `protocol/machine.rs` 393 行，全部低于 500 行硬上限）。
  - 基础领域模型（`ids` / `geometry` / `layout_params` / `chain` / `floating` / `focus` / `display` / `navigation` / `rules` / `space_lifecycle`）：2,621 行
  - 语义双入口协议与纯状态机（`protocol/*`）：2,676 行
  - Crate 入口与导出（`lib.rs`）：61 行
- **复核结论**：**接受新基线（5,358 行）**。超出 3,200 行参考线的部分完全来自已迁入 `slat-core` 的既有纯领域模块（多屏归属与 Space 导航解析、窗口规则匹配与账本、Space 生命周期目标解析）以及全量 26 项语义命令状态机；经机械扫描确认零平台或呈现知识渗入，不存在可下沉或应裁剪的泄漏代码。

## 真机回归待人工验收清单（`待人工验收`）

基线 `25bba7cf` 至今，经 `./scripts/real-machine-regression run --dry-run --changed 25bba7cf --json` 共识别 55 项受影响 case，按能力域汇总如下（需在真实桌面环境按 `docs/agents/real-machine-regression.md` 执行）：

- **基础环境与探针**：`RM-ENV-001`、`RM-CLEANUP-001`、`RM-FAIL-001`、`RM-AX-001`、`RM-DESKTOP-001`、`RM-WRITE-001`、`RM-EVT-001`
- **平铺、焦点、热键与配置**：`RM-FOCUS-001`、`RM-FOCUS-002`、`RM-UNDERLAY-FOCUS-001`、`RM-INPUT-001`、`RM-INPUT-002`、`RM-PROFILE-001`、`RM-RECON-001`
- **窗口动作、Maximize、全屏与 Stage Manager**：`RM-WINDOW-MAXIMIZE-001`、`RM-FULLSCREEN-001`、`RM-CLOSE-QUIT-001`、`RM-STAGE-001`
- **Space、多屏与窗口规则**：`RM-SPACE-001`、`RM-SPACE-002`、`RM-SPACE-003`、`RM-BG-SPACE-LAYOUT-001`、`RM-SPACE-LIFECYCLE-001`、`RM-DISPLAY-001`、`RM-DISPLAY-002`、`RM-DISPLAY-003`、`RM-DISPLAY-004`、`RM-DISPLAY-005`、`RM-RULES-001`–`RM-RULES-006`
- **替身、三态渲染、拖拽与视觉**：`RM-CAPTURE-001`、`RM-SPLIT-HANDLE-001`、`RM-WINDOW-DRAG-001`、`RM-STANDIN-CLAMP-RETAIN-001`、`RM-STANDIN-REAPPEAR-001`、`RM-STANDIN-SPACE-MOVE-001`、`RM-STANDIN-SPACE-RECOVERY-001`、`RM-STANDIN-VISUAL-001`、`RM-VISUAL-001`–`RM-VISUAL-007`
- **复原、性能与 App 生命周期**：`RM-RESCUE-001`、`RM-RESTORE-001`、`RM-PERF-001`、`RM-PERF-002`、`RM-PERF-003`、`RM-APP-001`
