# 14: 迁移总审计与基线冻结

**需要构建：** 迁移账本中的每个旧 suite 都有终态；所有测试按模块接口组织，直接内部实现、假实现自测和结构断言已清理。整个测试套件重新形成可维护的深模块测试面。

**阻塞于：** 02、03、04、05、06、07、08、09、10、11、12、13

Status: resolved

- [x] 50 个原含测试文件全部标记为保留、合并、替换、删除或迁移，且没有无去向条目。
- [x] suite 名称按模块和契约命名，不再按 ticket 或缺陷批次命名。
- [x] 测试目录按模块组织，测试假实现只作为 adapter，不被测试自身。
- [x] 直接内部实现和运行时架构结构断言只剩有明确理由的例外。
- [x] `swift test` 全绿，冻结为实际 **250 tests / 44 suites / 250 个 `@Test` 声明**；250 是审计结果，不是 KPI，也没有已知行为覆盖缺口。
- [x] 曾经偶发失败的测试重新运行并记录结果；本轮连续复跑未复现，无需建立独立诊断项。
- [x] 提交规则、仓库规范和迁移账本相互一致，不使用 `--no-verify` 绕过。


## Answer

实现提交：`1439139355abfc01df8cc24998f8749140aa9f43`（`Audit test migration baseline and organize suites`）。
集成分支合并提交：`1a00232cd16899c619cdbf4eaf9fe85337116ff0`（`Merge test-surface-deepening ticket 14 migration audit`）。
Review-fix 合并提交：`e3d4c7106a404cec4e9587742962ff3cb3d0842e`（`Merge test-surface-deepening review fixes`）。

迁移账本审计：

- 50/50 行连续且均为终态（`K` / `M` / `R` / `D` / `X` 及其组合），没有 pending 或无去向条目；旧声明合计 **481**，终态声明合计 **250**，与实际 **250 个 `@Test` / 44 suites** 一致。
- 所有 `D` / `R` 行都写明替代接口、删除理由及覆盖是否保留。第 16 行显式记录 11 条值契约加 Lua suite 内 3 个场景，第 23 行的 15 条场景计数不重复计声明。
- 没有发现需要新增契约测试的真实覆盖缺口；本轮没有为数字增加测试，也没有删除测试。
- spec 中“约 270–300”的失效估算已改为 2026-11-13 冻结的 250 基线，并明确 250 是逐契约审计结果而非 KPI。

目录与结构审计：

- 将 20 个根目录测试/支持文件按实际模块迁到 `Coordinator`、`Tree`、`Layout`、`Floating`、`LuaConfig`、`IPC`、`UI`、`App`；既有 `Settings`、`System`、`TestSupport` 保持原位。
- 有意义地重命名了 `CoordinatorFloatingActionsTests`、`CoordinatorScreenCaptureTests`、`CoordinatorStandInPresenterTests`、`CoordinatorSyncTickTests`、`CommandInputContractTests`；SwiftPM 自动发现迁移后的测试，目录中没有空占位目录。
- IPC 下的 CLI 用户面测试同步修正了 `#filePath` 到 package root 的相对层级。
- 没有测试以 fake/recording 类型自身为断言对象；共享 double 位于 `TestSupport`，局部 fake clock 与 recording transport 只作为 adapter 驱动生产接口。直接使用 `TilingCoordinator.floatingLayer` 是公开接口，`StandInWindowBehaviorTests` 验证真实 AppKit 属性；二者是有明确理由的例外。

文档修订：

- `AGENTS.md` 补充冻结基线、非 KPI 口径和模块目录边界。
- `test-surface-deepening/spec.md` 更新状态、终态账本列、目录结构、验收判据和 250 的审计解释。
- 补齐 ticket 01 漏掉的现行规格：`.scratch/manual-reconcile/spec.md` 的“不得低于 394”历史规则已明确标记 superseded，并指向当前 migration-ledger 门禁。历史 ticket Answer 未改写。

验证：

- 开工前：`swift test` — **250 tests / 44 suites passed**。
- 提交前：`swift test` — **250 tests / 44 suites passed**。
- `./scripts/test-pre-commit.sh` — **4/4 hook tests passed**。
- 实现提交由钩子正常检查：`@Test declarations: 250 -> 250`，未使用 `--no-verify`。
- 已知偶发失败复跑：连续两次 `swift test` 均为 **250 tests / 44 suites passed**（分别约 5.9s、6.8s）；本轮完整运行（开工前、提交前、两次连续复跑及记录提交后最终复跑）全部全绿，未复现历史一次性失败。
- 提交后、汇报前已将 `test-surface-deepening/integration` 并入本分支；当时为 `Already up to date` 于 `1439139`。

残余风险：真实 macOS adapter/窗口行为仍依赖 ticket 中列出的真机验收；本轮只审计自动化可见的深模块接口与迁移闭环。

### Review fix follow-up

本次一次性修复已完成全部评审项，没有未执行项，因此没有 Fowler 判断题的拒绝理由需要保留。

- 14 个 ticket 的状态字段统一为可解析的 `Status: resolved`；`docs/agents/issue-tracker.md` 明确五个 triage 标签只用于初始状态，本地完成闭环使用 `resolved`。
- 迁移账本旧文件列逐行对齐初始提交 `edd8f7a`，恢复 `AppKitEventEntryTests`、`DisplayTypeTests`、`SpaceIDTests`、`SpoolOSTests`、`StandardWindowFallbackTests`、`WindowFilterTests`、`WindowSizeFilterTests` 等历史名称；机械检查为 50/50 行、旧声明 481、终态声明 250、实际 `@Test` 250。
- 删除直接调用协调器 internal `classify` 的分类缓存断言；分类由 `WindowClassifier` 公共契约覆盖。`WindowFilterOptions.admits` 和 `Window(windowServerEntry:)` 成为公共 aspect/initializer，过滤与字典转换测试不再直接调用 `WindowEnumerator` 助手。
- settlement 闸门的 `isApplyingFloatingGeometry` 是唯一内部 seam 例外，已写入 spec 与本轮 ticket 记录。
- 撤销 ticket 12 未要求的 `SystemEventSources.isStarted`/重复启动生产语义；测试只保留 start 注册与 stop 清理。真实临时 Unix socket 到 CLI reconcile 输出/退出码的路径已补齐。
- `scripts/test-pre-commit.sh` 抽出共享的 sample fixture、commit outcome 和 output assertion helper；`ScenarioWriter` 并入 `FakeWindowWriter`，`(LiveWindow, WindowLimits)` 收为 `ScenarioWindow`；restore failure 改为单一 `expectedMessage`/injection 映射；Space lifecycle 拆为四个文件；`stageTwo` 名称改为实际 size-probe 行为。

最终验证口径：**250 tests / 44 suites / 250 个 `@Test` 声明**。相对 252 的净变化是删除 2 条 internal classify 断言、删除 1 条未要求的重复启动测试、新增 1 条真实 socket CLI reconcile 路径；suite 减少 1 来自 Space lifecycle 外层聚合 suite 去除，并非删除测试文件覆盖。

Review-fix 合并后连续两次 `swift test`：**250 tests / 44 suites passed**。
