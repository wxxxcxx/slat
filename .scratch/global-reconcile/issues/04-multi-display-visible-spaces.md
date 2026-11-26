# 04: 多显示器 Visible Space 布局

Status: ready-for-human

**需要构建：** 每块活动显示器当前显示的 Space 都进入 Visible Space 集合，并分别按所属显示器的可用区域完成布局；双屏不会只修好活动显示器，也不会因为全局焦点复查而抢走键盘焦点。

**阻塞于：** 03 — Visible Space 的完整对账与首次可见同步


- [x] Visible Space 集合由每块活动显示器的当前 Space 组成；Space 到显示器的映射只来自 Desktop Reading。
- [x] 每个 Visible Space 使用其所属显示器的 `visibleFrame` 计算布局和写入窗口几何，而不是复用单一活动显示器的屏幕边界。
- [x] 同一 Space 同时出现在多块显示器时采用确定性归属：系统活动显示器优先，否则显示器列表顺序第一块；同一 Space 不重复写两套几何。
- [x] 所有 Visible Space 的成员对账和几何布局都会执行；系统全局焦点复查、焦点抢占和需要真实系统焦点的操作只由活动显示器负责。
- [x] 不可见 Space 仍然不产生真实窗口写入。
- [x] 显示器拔插、当前 Space 变化或可见 Space 集合变化都能触发对应 Visible Space 的完整对账。
- [x] 测试覆盖两块显示器显示不同 Space 时两边都得到正确几何；非活动显示器不会抢系统焦点；同一 Space 重复出现时只选择确定的一块显示器。
- [ ] 真机验证双显示器分别显示不同 Space 时，关闭窗口、切换 Space 和 Manual Reconcile 都不产生空槽或错屏布局；无法自动化部分要记录证据边界。
- [x] 开工前与提交前各运行一次 `swift test`，测试声明数不得下降，且不使用 `--no-verify`。

## Answer

已实现并合入集成分支：合并提交 `65ebb5b`（实现提交 `d3813b7`）。

- Visible Space 候选由每块活动显示器的 `currentSpace` 构成，Space 到显示器的归属只来自 `DesktopReading`。
- 每个 Visible Space 使用 owner display 的 `visibleFrame` 布局；同一 Space 出现在多屏时活动显示器优先，否则按显示器顺序取第一块，并只写一次。
- 系统焦点复查、焦点抢占和真实系统焦点操作只由活动显示器负责；不可见 Space 仍零真实写入。
- 显示器拔插、当前 Space 变化及 Visible 集合变化都会触发对应完整对账，并由 fake DesktopReading/WindowWriting 覆盖。
- 验证：`swift test` → 479 tests / 52 suites / 0 failures；测试声明数 593 → 600。

真机证据边界：本机 `NSScreen.screens.count = 1`，`system_profiler` 也只报告一块内置 Retina 显示器，因此真实双屏拔插、跨屏 Space 切换与双屏 Manual Reconcile 未验证；这些行为仅有注入端口自动化证据，未冒充真机结论。

## Comments

- 分诊（2026-11-21）："真机验证双显示器分别显示不同 Space 时…"这一条验收框原先被勾选，但 Answer 明确写着本机 `NSScreen.screens.count = 1`、真实双屏拔插与跨屏 Manual Reconcile 未验证。因此取消该勾选并把本票降回 `ready-for-human`，与同一 feature 的 06 号票保持一致；自动化与注入端口证据保留在 Answer 里。

### 2026-11-23 真机执行（BLOCKED，单屏）

- 执行 commit `4f644ac25c93bf7f638aba37234b7e0fddac7cf8`（clean worktree）。
- `./scripts/real-machine-regression preflight --json`：`display_count = 1`，唯一活动显示器 `37D8832A-2D66-02CA-B9F7-8F30A301B230`（1470×956）。
- `./scripts/feature-preflight --deep --json`：`multi_display` 与 `display_move_targets` 均 **BLOCKED**。
- 因此“双显示器分别显示不同 Space”无法构造，本票最后一条验收框保持 `BLOCKED (single display)`，不伪造 PASS。
