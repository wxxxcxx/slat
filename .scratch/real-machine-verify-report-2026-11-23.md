# 真机验收执行报告 — 2026-11-23

- 执行分支：`wxxxcxx/rm-verify`
- 执行 commit：`4f644ac25c93bf7f638aba37234b7e0fddac7cf8`（clean worktree，单显示器）
- 主机：macOS `27.0.1` build `26A434`，arm64，host `orca`
- 显示器：1 块，`37D8832A-2D66-02CA-B9F7-8F30A301B230`，1470×956
- 活动 Space：`#1`；活动 ordinary Space 数：`1`；Known Spaces：`[1, 3794]`
- 权限：Accessibility granted，Screen Recording granted
- profile：`accessibility` PASS、`screen_capture` PASS；`active_multi_space`、`multi_display`、`display_move_targets`、`window_space_write` 全部 BLOCKED
- 共享前置错误：`AX window notification set mismatch: expected {appeared,minimized,moved,resized,restored,vanished}, got {}`

## 守护进程说明

`.build/product/spool run` 未能启动：`/tmp/spool.sock.lock` 已被另一个 worktree 的 `target/debug/spool`（pid 61182）占用。按其约束，没有终止该 daemon；`spool status` / `spool tree` 读取的是这个既有 daemon（Version 0.3.0，Managed Windows 4，Engine Loop 60.0 Hz target / 59.7 Hz actual）。所有 RM case 使用 runner 自己的临时 socket/config，不受影响。

## 逐票状态

| Ticket | 状态 | 证据 / Run ID |
| --- | --- | --- |
| `standin-switch/03`（RM-VISUAL-002） | **等 owner 人工看**：自动准备完成，人工视觉未执行 | prepare `20261123T222420-79539`（PREPARED） |
| `standin-lifecycle/02` | **BLOCKED（multi-space 不可用）**：活动 ordinary Space 只有 1 个 | preflight；core `20261123T222558-81531` |
| `drag-to-slot/02`（RM-VISUAL-003） | **等 owner 人工看**：prepare 完成；自动 `RM-INPUT-002` 被 AX 前置阻塞 | prepare `20261123T222543-81391`；core `20261123T222558-81531` |
| `engine-loop/04` | **BLOCKED（AX 前置）** | `RM-RECON-001` `20261123T222318-78559`、`RM-PERF-003` `20261123T222331-78767` |
| `global-reconcile/06` | **BLOCKED（AX + 单屏 + RM-PERF-001 无 fixture）** | `RM-PERF-001` `20261123T222353-79089`（UNVERIFIED）、`RM-PERF-002` `20261123T222407-79297`、`RM-PERF-003` `20261123T222331-78767`、core `20261123T222558-81531` |
| `write-protocol/01` | **BLOCKED**：仍由 02 阻塞，阻塞边成立 | 02 BLOCKED（单屏） |
| `space-handles/03` | **BLOCKED（multi-space）**；`RM-SPACE-003` 引用已修正为 `RM-SPACE-001` + 建议补建 | core `20261123T222558-81531`（`RM-SPACE-001` FAIL） |
| `known-spaces/07` | **人工未执行**：4/5 prepare 完成；`RM-FAIL-001` 无法 prepare；`RM-DISPLAY-002` 单屏阻塞 | prepare `…81397`/`…79539`/`…81391`/`…81403`/`…81409` |
| `native-window-drag-swap/04` | **引用已修正**（`RM-DRAG-001`→`RM-VISUAL-004`+`RM-INPUT-002`）；`RM-VISUAL-004` prepare 完成；自动部分 AX 阻塞 | prepare `20261123T222544-81403`；core `20261123T222558-81531` |
| `global-reconcile/04` | **BLOCKED（single display）** | preflight `display_count = 1` |
| `write-protocol/02` | **BLOCKED（single display）** | preflight `display_count = 1` |
| `standin-space/03` | **BLOCKED**：multi-space 不可用；`RM-CAPTURE-002` 未注册 | `list` 无 `RM-CAPTURE-002`；preflight |
| `space-activation/05` | **BLOCKED**：02/03/04 仍 `ready-for-agent`；`active_multi_space` BLOCKED | ticket 状态；preflight |

### 本次可跑的 core 结果

`./scripts/real-machine-regression run --suite core --json` → run `20261123T222558-81531`：

- PASS：`RM-ENV-001`（1.237s）、`RM-CLEANUP-001`（0.227s）
- FAIL：其余 16 个 probe case，全部为同一 AX 前置错误
- 没有把 `test-system`、旧 run 或 deterministic 测试当作当前 commit 的 PASS

## 给 owner 的逐步操作清单

### 1. `standin-switch/03` — RM-VISUAL-002（prepare `20261123T222420-79539`）

1. 保持 daemon 运行；准备一个可来回跨越容器最小尺寸的受管平铺窗口。
2. real→替身：缩小容器到装不下窗口，观察切入帧：无桌面空帧、无跳动、无系统淡入淡出、无焦点转移；替身显示截图并叠加应用徽标（居中、定比、≤48pt）。
3. 替身→real：放大容器，观察真实窗口先显示再撤替身。
4. 尝试构造 `Snapshot(None)` 占位；无法稳定构造就记 BLOCKED 原因。
5. 截图或 3–10 秒录像，记录时间/窗口 ID/Space，执行 `verify RM-VISUAL-002 --result pass|fail|blocked --evidence <path> --json`。

### 2. `standin-lifecycle/02` — 跨 Space 替身生命周期（BLOCKED，先建第二个 Space）

1. 在 Mission Control 新建一个普通 Space（活动显示器 ordinary Space ≥ 2）。
2. Space A 让容器进入替身态并记录窗口 ID。
3. 切到 Space B：确认替身随系统隐藏、B 不出现；停留 3–5 秒（≥2 个抓图周期）观察不穿透。
4. 切回 A：确认替身立即显示上一帧、随后新截图就地替换。
5. 分别触发关闭/最小化/放宽还原/切 Floating/关闭平铺，确认只在正确时机 dismiss。
6. 截图或录像后记录 Space、窗口 ID、时间。

### 3. `drag-to-slot/02` — RM-VISUAL-003（prepare `20261123T222543-81391`）

1. 准备聚焦平铺 Slot、≥2 个同 Space 有效目标、1 个 Floating 窗口。
2. 从 24×18 Slot Drag Handle 拖动：确认源高亮、所有有效目标非遮挡轮廓。
3. 依次悬停有效目标（更强 active）、空白、Floating、其他 Space：无效区域不得显示可投放状态。
4. 无效区域松手：反馈清空、Arrow 恢复、链/profile/focus/几何不变。
5. 有效目标松手：只交换源/目标内容、几何不变、focus 跟随源 WindowID、无残留 overlay。
6. 拖动中切 Space / 最小化/隐藏窗口：手势取消、无 stuck 布局闸门。
7. 截图后执行 `verify RM-VISUAL-003 --result pass|fail|blocked --evidence <path> --json`。

### 4. `engine-loop/04` — TextEdit save sheet（待 AX 恢复）

1. 等 `RM-AX-001` 前置恢复；准备 3 个受管窗口 + 临时 TextEdit 未命名文档。
2. 打开 Save sheet 再取消；记录每次 reconcile 的 dirty reason、目标/实时 frame、`LayoutWindowStatus`、写入结果。
3. 确认关闭只造成一次成员收敛，未关闭窗口不重复写入；连续两次 Manual Reconcile 第二趟零写入且链/profile/focus 不变。
4. 保留逐窗 diff 日志，判断是关闭生命周期还是持续约束不收敛。

### 5. `global-reconcile/06` — 性能与全局对账（待 AX + 第二屏 + root）

1. 第二块显示器 + 两个 ordinary Space 后重跑 `run --suite core`。
2. 用 `powermetrics`（root）采 SoC 能耗/wakeups，同时记录 daemon CPU、WindowServer CPU、停 daemon 后的 WindowServer 基线。
3. 注入查询失败/权限撤销，覆盖暂停、恢复、退出；确认保留上一有效快照。
4. 外部移动只触发所需对账；容差内重复 Manual Reconcile 零写入。

### 6. `space-handles/03` / `known-spaces/07` / `native-window-drag-swap/04`

- `space-handles/03`：需要两个 ordinary Space + AX 恢复；按票内清单观察 A→B→A 无把手残留、拖动中切 Space 中止、点击不改 frontmost。
- `known-spaces/07`：按 `RM-VISUAL-001/002/003/004` 与 `RM-DISPLAY-002` 的 prepare 目录逐项执行；`RM-FAIL-001` 需先在 runner 里补 human fixture。
- `native-window-drag-swap/04`：用真实 Chrome 拖标签，确认原生命中且无 Spool Slot 反馈（`RM-VISUAL-004`，prepare `20261123T222544-81403`）。

### 7. `global-reconcile/04` / `write-protocol/01/02`

- 接第二块显示器，使 `multi_display`、`display_move_targets` 变 PASS；再按 `write-protocol/02` 的 8 个条件完成 closeout。

### 8. `standin-space/03` / `space-activation/05`

- `standin-space/03`：先在 runner/runbook 补 `RM-CAPTURE-002`，再按票内 8 步采集 `standin-space` Notice。
- `space-activation/05`：先让 02/03/04 落地、具备第二个 ordinary Space，再按路径 A/B 各 5 次执行。

## 核实到的文档/工具缺口

1. `RM-SPACE-003`（`space-handles/03` 引用）在 runner 与 runbook 中都不存在；已改为 `RM-SPACE-001`，并建议补建专用 case。
2. `RM-DRAG-001`（`known-spaces/07`、`native-window-drag-swap/04` 引用）已随 ADR-0017 删除；已改为 `RM-VISUAL-004`（Chrome）+ `RM-INPUT-002`（Slot Drag）。
3. `RM-FAIL-001` 在 runbook 中是 `human-required`，但 registry 的 runner 是 `unverified`，因此 `prepare`/`verify` 直接拒绝；需要补 human fixture 或改 runner 分类。
4. `standin-space/03` 要求登记 `RM-CAPTURE-002`，但 registry 未实现该 case。
5. `space-activation/05` 的代码依赖 02/03/04 仍是 `ready-for-agent`，尚未落地。

## 清理

- 每次 run 后均执行 `./scripts/real-machine-regression cleanup`：`PASS`，无孤儿 daemon/helper/临时 bundle，无 run lock 残留。
- 未启动 SpoolApp；未终止任何非本次拉起的 daemon；未修改 TCC、显示器配置或系统设置。
