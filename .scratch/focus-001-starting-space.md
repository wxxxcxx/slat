# RM-FOCUS-001：core 结果依赖起始 Space（2026-11-27）

- 运行时修复：`bb4055ce`；文档与收尾：本文件所在提交。
- 基线：`6ba640fb`（`main` 经 `6962bebb` 后 rebase）。
- 结论级别：探针 bug；产物代码未改。

## 诊断

`RM-FOCUS-001` 在起始 Space = Space 1 时 PASS，在起始 Space = 3987 时
FAIL（`right leaf focus bubble was not visible after placement`）。

机理：探针的本地 `EngineState` 用硬编码 `SpaceId(1)` 创建；`SystemBackdrop`
的 `SpaceAffinity` 却用真实 `visible_spaces()` 判定，per-Space 窗口只在自己的
Space 可见时 order-in（ADR-0024/0028）。桌面不在 Space 1 时 bubble 永不
order-in，`is_visible()` 为 false。产物侧行为正确。

最小复现（修复前）：

```sh
./scripts/real-machine-regression run --case RM-FOCUS-001 --json
# 桌面在 3987：FAIL 20261126T235755-48628
# 桌面在 1：PASS
```

## 修复（`bb4055ce`）

- `probe_engine(config, space)` 显式接收 Space；新增 `probe_space(desktop)` /
  纯函数 `active_display_space(displays)`，读活动显示器的当前 Space（与
  backdrop 使用同一份显示器清单）。`probe_focus`、`probe_floating`、
  `container_geometry_for` 全部使用它；探针不再硬编码 Space id。
- `prepare_rule_space` 泛化为 `prepare_probe_space`：除只读的 `RM-AX-001` /
  `RM-DESKTOP-001` 外，每个 fixture case 在 helper 启动前把活动显示器切到
  **规范 user Space**（该显示器 managed 顺序中的第一个 `UserDesktop`），
  case 结束后切回原 Space。切不过去 / 读不到 / readback 不一致 → `SKIPPED`
  带 `space-prep:` 原因，runner 记 `BLOCKED`，不记 `PASS`。
- 探针发出 `space_preparation`（`status`、`original`、`prepared`、`switched`），
  runner 写入 case 记录的 `spacePreparation`（`cases.jsonl` / `manifest.json`）。
- 文档：`docs/agents/real-machine-regression.md` 新增「前置桌面状态」并更新
  `RM-FOCUS-001`；`docs/agents/desktop-testing.md` 记录新的 evidence 字段。

确定性测试：`active_display_space` 4 条、`canonical_user_space` /
`user_space_ids` 4 条；`cargo test -p spool-platform`（176 + 91）通过，
`./scripts/check` 通过。

## RM-FOCUS-001 证据（修复后，`0dfa3d0c`）

起始 Space 3987（探针切到 1，结束后恢复 3987）：

| # | run id | 结果 |
| --- | --- | --- |
| 1 | `20261127T001641-62511` | PASS |
| 2 | `20261127T001656-62745` | PASS |
| 3 | `20261127T001711-63652` | PASS |

起始 Space 1（已在规范 Space，不切换）：

| # | run id | 结果 |
| --- | --- | --- |
| 1 | `20261127T002248-70204` | PASS |
| 2 | `20261127T002302-70391` | PASS |
| 3 | `20261127T002315-70632` | PASS |

修复前对照：Space 1 PASS `225128-4858` / `225146-5048` / `225159-5165` /
`225212-5248`；Space 3987 FAIL `225947-8465` / `225954-8545` / `230004-8621`；
基线 `3dbe1ef0` on 3987 FAIL `231307-15400` / `231315-15472`。

## 两次 core 的差异解释

- 起始 Space 3987：run `20261127T001732-64216`，19 PASS / 3 FAIL / 4 BLOCKED。
  FAIL 中 `RM-INPUT-001`、`RM-INPUT-002` 是被外部 SIGKILL 打断（exit -9，无
  `case_result`；同一波也打死了同一段的其他 probe）。单独重跑均 PASS：
  `20261127T002204-68460`、`20261127T002224-69151`（从 3987）；从 Space 1
  也 PASS：`20261127T002121-67719`、`20261127T002140-67891`。计入重跑后
  该次为 21 PASS / 1 FAIL / 4 BLOCKED。
- 起始 Space 1：run `20261127T002332-71432`，20 PASS / 2 FAIL / 4 BLOCKED。
  FAIL 为 `RM-WRITE-001`（`AXWindows timed out`）与 `RM-PERF-003`（合成标题栏
  拖动未移动窗口）。

PASS/FAIL 集合差异仅四项，且都不是起始 Space 引起的：

1. `RM-WRITE-001`：3987 run PASS，1 run FAIL（AX 写入超时）；单独重跑
   `20261127T002757-74940` PASS。更早一次 3987 run 也超时，说明与 Space 无关。
2. `RM-PERF-003`：3987 run PASS，1 run FAIL（合成拖动未生效）；单独重跑
   `20261127T002725-74672` PASS。
3. `RM-RECON-001`：3987 run FAIL（40 次轮询内 frame 未收敛），1 run PASS；
   issue #101 的已知偶发，本次不改。
4. `RM-INPUT-001` / `RM-INPUT-002`：仅 3987 run 被外部 SIGKILL 打断；重跑
   两个起始 Space 都 PASS。

其余 case 与 4 项缺第二显示器的 BLOCKED（`RM-FOCUS-002`、`RM-DISPLAY-001`、
`RM-DISPLAY-003`、`RM-DISPLAY-004`）完全一致。`RM-FOCUS-001` 在两边的 3 次
全部 PASS。
