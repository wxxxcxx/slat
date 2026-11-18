# 07: 容器命令整体验收与清理

**需要构建：** 五组容器/Space/Display 命令形成完整、无遗留临时分支的交付面，并通过 deterministic、contract、E2E、system 与真机 core 回归。

Blocked by: 01 强类型热键命令与共享 action 描述；02 查看容器树并交换容器；03 切换 Focus Display 的 Space；04 切换 Focus Display；05 移动容器到 Space；06 移动容器到显示器

Evidence: .scratch/container-commands-hardening/evidence.json
Requires: accessibility, screen_capture, multi_display, active_multi_space, window_space_write

Status: resolved

- [x] 默认键位、CLI/help、Lua 示例、tree payload、ADR 与 spec 一致。
- [x] `swift test`、workspace tests、check、fast、contract、e2e、system 与 build 全部通过。
- [x] core 真机套件实际包含 Space/Display cases，缺 profile 时为 `BLOCKED`。
- [x] 当前 WIP 中不再需要的临时实现与重复算法被删除。
- [x] 每张 ticket 的 Answer 记录命令、profile 与证据边界。

## Answer

最终 closeout 修复与复验已完成；blockers Tickets 01–06 已全部 `resolved`，本票验收框全部勾选并关闭为 `resolved`。已完成的复验覆盖面如下：

- 默认绑定、CLI/help、Lua 与 tree：bundled `default.lua` 的 28 条绑定由 `check-doc-contracts` 与 `cargo test -p spool-config` 核对；`spool --help`、`spool tree --help`、`spool space move --help`、`spool display move --help` 均在无 daemon 依赖下以 0 退出；Lua action/字段互斥、RPC/CLI 参数、tree JSON 与文本渲染、ADR-0012/0013 和 container spec 由 workspace、contract、E2E 与文档契约测试覆盖。
- 确定性门禁：`swift test --package-path .`、`cargo test --workspace`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/test-system`、`./scripts/build` 全部 PASS；`test-system` 报告 `system_probe=passed` 且 cleanup 无残留。
- 真机 profile：`./scripts/feature-preflight --deep --json` PASS，`blocked = []`。
- Profile：`accessibility` PASS；`screen_capture` PASS；`multi_display` PASS；`active_multi_space` PASS；`window_space_write` PASS。
- 缺少任一必需 profile 时 runner/doc contract 要求 `BLOCKED`，不得写 PASS。
- Core：clean runtime code commit `06bfd33a617e3a4fc9ac53ac2a12163679da84f4` 上完整 core suite run `20261118T151323-55528` 为 16/16 PASS，包含 `RM-SPACE-001/002`、`RM-DISPLAY-001/003` 和 cleanup。
- 清理：worker 临时边界已拆成 protocol、supervisor、backend、macho 四个职责模块；目标范围搜索无遗留 `TODO`/`FIXME`/`HACK`/临时 workaround，重复 display move/verify 流程已收敛，`scripts/check-workspace` 继续锁定模块与依赖边界。
- 证据与 status：Tickets 01–06 的 Answer 记录当前命令、profile、run ID 与证据边界并已全部 `resolved`；本票验收框已全部勾选并关闭为 `resolved`。

最终 manifest 快照：runtime code commit `06bfd33a617e3a4fc9ac53ac2a12163679da84f4`；`RM-SPACE-002` run `20261118T151141-55126` duration `11.667s`、window IDs `150318,150319`；`RM-DISPLAY-003` run `20261118T151154-55192` duration `15.312s`、window IDs `150340`；full core suite run `20261118T151323-55528` 为 16/16 PASS（core 内 Space `150599,150600` / `11.138s`，Display `150638` / `15.158s`）。

- Profile：`accessibility` PASS；`screen_capture` PASS；`multi_display` PASS；`active_multi_space` PASS；`window_space_write` PASS。
