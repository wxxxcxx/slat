# 03: 真机验证 Space 切换、拖动中止与把手非激活

Status: ready-for-human
Blocked by: 01 — Split Handle 绑定 Visible Space 并中止跨 Space 拖动

**需要构建：** 真实 macOS Space A→B→A 中，用户看不到 A 的把手残留在 B；返回 A 后原数量、位置与比例恢复。拖动 A 的把手时切到 B，手势与 resize cursor 立即中止，B 不继续变形；点击把手前后 frontmost 应用焦点不变，把手不出现在 managed 窗口、Window Chain 或 Focus Owner 中。

- [ ] 真实 Space 切换与恢复由已注册的 `RM-SPACE-001`（Real Space switch and restore）覆盖 A→B→A 的当前/活动 Space 往返。`RM-SPACE-003` 在 runner 与 runbook 中**不存在**；Split Handle 的 on-screen、frame、collection affinity 与跨 Space 生命周期没有专用自动 case，建议补建 `RM-SPACE-003`（本次只登记建议，不实现 case）。（待人工验收）
- [ ] 合成或真实指针验证拖动中切 Space 后 cursor、Gate 与 ratio mutation 均停止，B 不继承手势。
- [ ] 点击/悬停把手不改变 frontmost 应用；Spool 把手不出现在 managed 窗口、Window Chain 或 Focus Owner。
- [ ] 原生全屏/缩放场景只有真实可调边界时显示把手；不新增 maximize 状态。
- [ ] 缺少 `macos-27`、`accessibility`、`input-monitoring`、`multi-space` 或 `skylight` profile 时结果为 `BLOCKED`，不得置为 resolved。
- [ ] 证据 JSON 位于本 feature 目录并满足 `spool-feature-evidence-v1`；人类视觉边界未观察时明确写 `UNVERIFIED`。

## Answer

### 2026-11-23 真机执行（BLOCKED）

- 执行 commit：`4f644ac25c93bf7f638aba37234b7e0fddac7cf8`（clean worktree），macOS `27.0.1` build `26A434`，arm64，单显示器。
- `./scripts/real-machine-regression preflight --json`：Accessibility 与 Screen Recording 均 granted；`display_count = 1`；活动显示器只有 `1` 个 ordinary Space（`active_ordinary_spaces = 1`）。
- `./scripts/feature-preflight --deep --json`：`multi-space` 档位 **BLOCKED**（需要活动显示器上至少两个 managed ordinary Space），理由为 `active_multi_space`。
- 因此本票要求的 A→B→A 真实 Space 往返无法构造：结果为 `BLOCKED (multi-space unavailable)`，不是 PASS。
- 同一环境下所有 probe case 还共享前置失败 `AX window notification set mismatch: expected {appeared,minimized,moved,resized,restored,vanished}, got {}`；`RM-SPACE-001` 在当前 commit 上会先撞到该失败（core suite run `20261123T222558-81531`）。

### 引用修正

- 原第一项引用的 `RM-SPACE-003` 在 `scripts/real-machine-regression` registry 与 `docs/agents/real-machine-regression.md` 中都不存在；已改为指向实际存在的 `RM-SPACE-001`，并为 Split Handle 专用的 collection-affinity 观察建议补建 `RM-SPACE-003`。
- 待 `multi-space` 环境可用、且 probe 前置恢复后，重跑 `RM-SPACE-001` 并补上人工 Split Handle 观察。

### 2026-11-24 自动契约更新

`851ac8fb` 之后，`RM-PERF-002` 的自动窗口契约已通过：`split_handle_window_contract=pass nonactivating:true first_mouse:true transient:true ignores_cycle:true can_join_all_spaces:false`（run `20261124T150549-89588`）。该 run 后续因探针读取 handle 窗口时 AX 快照 warming 而失败，与本票的 Space 切换/非激活人工项无关。人工项仍未执行。
