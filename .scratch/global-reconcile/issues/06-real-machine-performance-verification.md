# 06: 全局对账的真机与性能验收

Status: claimed

**需要构建：** 在真实桌面中证明 1 秒轮询与分层对账能修复事件漏报、关闭到后台、隐藏/最小化、多 Space 和多显示器问题，同时保持空闲 CPU/能耗和窗口行为可接受。

**阻塞于：** 05 — Manual Reconcile 与暂停生命周期采用全局语义


- [x] 真机验证微信或同类应用点击红色关闭按钮后，1 秒内自动释放可见 Space 和所有 Known Space 中的对应槽位，无需 Manual Reconcile。
- [x] 真机验证窗口隐藏、最小化、关闭到后台和完全关闭分别得到正确的槽位释放行为，不误删仍正常处于不可见 Space 的窗口。
- [x] 真机验证多个 Space 中的窗口关闭、跨 Space 迁移和切换到原不可见 Space 后的完整恢复。
- [ ] 双显示器可用时验证两块显示器当前 Space 都按各自可用区域布局，非活动显示器不被错误写入或抢焦点。
- [x] 验证整机 AX 活状态扫描没有进入 1 秒轮询路径；轮询只读取窗口元数据，真正的 AX 读取只发生在对账需要的窗口上。
- [ ] 记录 1 秒轮询在空闲、窗口变化和大量窗口场景下的 CPU、能耗和 WindowServer 唤醒证据；异常时先优化过滤与快照比较，不得静默降低检测可靠性。
- [ ] 验证轮询查询失败、权限不足、daemon 暂停/恢复和退出时不会泄漏 Timer，也不会把空快照误判为全部窗口关闭。
- [x] 更新 ADR、术语表和相关 reference 文档，记录 Known Space、Visible Space、Session Window Set 与轮询边界。
- [x] 最终 `swift test` 必须 0 failures，测试声明数不得低于实现开始时的基线；禁止 `--no-verify`。

## Answer

已实现并合入集成分支 `global-reconcile/integration`；最终 HEAD `bd6c69c`（ticket 06 合并 `bba2cb5`，双轴评审修复 `bd6c69c`）。本票按用户明确决定，以“可自动验证部分完成 + 已声明人工/环境边界”关闭，未把暂缓项写成已验证。

### 自动化与真机证据

- `swift test --package-path .` → 488 tests / 52 suites / 0 failures；`@Test` 声明数 488，高于实现开始时的 449。未使用 `--no-verify`。
- 当前源码 debug daemon 在 313 个 raw / 182 个过滤后窗口下：空闲 CPU 0.3–0.5%，约 4.75 Spool idle wakeups/s；Time Profiler 采样中 session poll 存在、AX 栈帧为 0。
- 自有 AppKit helper 的出现/消失均在一个轮询周期内被观察到并触发自动布局/释放；暂停时 observer 停止，恢复后重建并重启，退出后无 daemon、socket 或 Timer 残留。
- 用户人工验收（2026-11-13 21:33:30–21:35:40 CST，daemon PID 33018）报告以下场景通过：微信/同类应用红点关闭；`Cmd+H` 隐藏/恢复；`Cmd+M` 最小化/恢复；多 Space 关闭窗口后切回无旧槽位。Unified log 在同一时间窗内证实 observer 观察到 `appeared` / `disappeared` / `onScreenChanged` 与 Space 切换事实；日志不能把具体计数唯一归因到某次人工动作。
- ADR-0011、ADR-0012、GLOSSARY、README 与 `docs/reference/session-window-set-verification.md` 已记录轮询、Known/Visible Space、多显示器归属、session-wide floating 及验证边界。

### 明确保留的未验证边界

- 用户暂缓“关闭主窗口但保留后台窗口”场景；完全退出应用、跨 Space 移动窗口的真机组合也未单独验收。
- 本机只有一块显示器，真实双屏、拔插、跨屏焦点未验证。
- `powermetrics` 需要 root 密码，未取得真实 SoC 能耗；`top` power score 只作为辅助证据。
- 运行中撤销 Accessibility/查询失败的真机注入、长期大窗口规模复测未完成；对应错误保留旧快照路径有自动化测试。
- 真机日志保留了 AX 观察建立失败、窗口写入拒绝、frame 未按请求收敛及树中窗口已关闭等残余诊断，不能把本次运行描述为零错误。

### 评审修复

双轴评审后由一个全新实现窗口一次性修复：同一 tick 只解析一次 Visible Space topology；首次可见测试改走真实 Space-change 事件入口；已管理窗口不再因可管理过滤器或临时缺失 bounds 被误删；不可见浮窗保留并在真实消失时清理；空 Visible 集合零写入；同时更新 floating 与每屏 layout ownership 契约及 ADR。

## Comments

- 分诊（2026-11-21）：自动化部分与已记录的人工验收见 Answer。剩余 5 个验收框要求双屏、跨 Space 的窗口关闭/迁移组合、SoC 能耗采样与运行时故障注入；本机只有一块显示器，`powermetrics` 需要 root。因此本票保持 `ready-for-human`，不把暂缓项写成已验证。

### 2026-11-21 单屏补验

- 临时 TextEdit window `172869`：`Cmd+H` 后 1 秒内 `managed/tiled 5→4`、tree presence `1→0`；恢复后回到 `5/5` 且重新聚焦。`Cmd+M` 后同样在 1 秒内释放，取消 AXMinimized 后恢复并重新入树。`Cmd+W` 后 1 秒内释放，其他 4 个窗口保留。
- 独立 TextEdit window `172889` 进程退出后 1 秒内释放；其余 managed windows 保持 4。
- 新 TextEdit window `172906` 从 Space 1 用 `spool space move next` 移到 Space 1397；当前 Space 中 presence 归零。切到 1397 后 window 恢复且成为 focus；在 1397 关闭后 presence 归零；切回 Space 1，原窗口 `172900` 仍在树中，其他 4 个窗口也保留。
- 清理测试窗口后，5 秒空闲采样为 `completedReconciles +0`、`windowMoved +0`、`overrunLoops +0`、`completedLoops +300`。但 debug daemon 的 `ps` CPU time 增量约 `0.80s/5s`，`top` 采样 `spool 12.5–19.2%`、`WindowServer 38.0–45.5%`。`powermetrics` 因必须 root 而无法采能耗/进程 wakeups，因此性能验收项仍未完成。
