# Ticket 04: SkyLight 1325/1326 成对 Space Handover 与 AX 抢跑回合并

- Status: blocked
- Blocked by: 03-ax-tab-group-handover
- Requires: macOS SkyLight private notification (real-machine verification marked 待人工验收)
- Evidence: none

## 目标

在 Ticket 03 的双层身份架构与 `AXTabGroup` 瞬时令牌之上，接入 SkyLight `1325`（window join space）与 `1326`（window leave space）成对 Space Handover 信号，补齐「1 tab → 2 tab 新建」「关到剩 1 tab 后重开」「后台无 AX 通知切 tab」以及「AX 早到 ~40ms 抢跑时的事后撤销回合并」完整闭环。

## 范围

1. `spool-platform::skylight` 通知订阅：
   - 动态加载 `SLSRegisterConnectionNotifyProc`（以及对应注销符号，缺失时安全降级为无 handover 事件、不 panic）。
   - 订阅事件 `1325`（SpaceWindowCreated / join）与 `1326`（SpaceWindowDestroyed / leave），回调内仅做轻量非阻塞事件入队（绝不在 SkyLight 回调里执行 AX/重锁操作），投递到引擎事件源。
2. 纯逻辑 `SpaceHandoverTracker`（放进可确定性单测的领域/边界模块）：
   - 输入：`SpaceSurfaceEvent::{Join { space, surface, pid, at }, Leave { space, surface, pid, at }}` 与 `SpaceSwitchWindow` 标记。
   - 配对守卫：
     - 必须同 `SpaceId`、同 `ProcessId`、`leave.surface != join.surface`；
     - 两者时间差 ≤ 50ms（不依赖 Join/Leave 到达先后顺序）；
     - **Space 切换期间（及切换后短保护窗内）禁止配对**；
     - 同一时间窗存在多候选歧义时**放弃配对**（宁缺勿滥）。
   - 输出：`SpaceHandover { space, pid, from: SurfaceId, to: SurfaceId }`。
3. `spool-daemon` 消费 `SpaceHandover`：
   - 若 `from` 已绑定 `orig_logical` 且 `to` 尚未绑定 → 直接 `rebind_surface(orig_logical, to)`；
   - 若 `to` 因 AX 早到（~40ms）已被分配临时 `temp_logical` → 执行**事后回合并**：撤销 `temp_logical`（从 `WindowChain` / `KnownSpaces` 移除临时槽位），将 `to` 重绑回 `orig_logical` 并保持 `orig_logical` 原槽位与焦点/Monocle 状态；
   - 孤立 `Join`（无配对 `Leave`）不做任何合并（保证拖出 tab / 真新窗独立占槽）。
4. 确定性单元测试（驱动 `SpaceHandoverTracker` 与 mock `EngineHost`）：
   - 1→2 tab（无 `tab_group_hash`）成对 1326+1325（以及乱序 1325+1326）在 50ms 内配对并重绑原 `LogicalWindowId`；
   - AX 早到已建临时 `LogicalWindowId`，40ms 后 1325/1326 到达 → 正确撤销临时槽位并回合并到原槽位；
   - Space 切换期间同 pid 的 1325/1326 → 禁止配对；
   - 超过 50ms 或多候选歧义 → 放弃配对；
   - 孤立 1325（拖出 tab）→ 保持独立槽位；
   - 后台应用切 tab（无 `ApplicationActivated` / `AXFocusedWindowChanged`）→ 仅凭 handover 完成静默表面重绑，不触发 reflow。
5. 真机验证：本票实现不自行操作桌面 GUI，真机验证项记 `待人工验收`。

## 不做

- 不引入任何几何/标题启发式回退。
- 不在 SkyLight C 回调内直接调用 AX API 或持有引擎重锁。
- 不修改 `spool-ipc` 协议。

## 验收标准

- [ ] `SpaceHandoverTracker` 与 daemon 消费链路全部 6 类确定性单测通过。
- [ ] `SLSRegisterConnectionNotifyProc` 符号缺失或注册失败时优雅降级（日志可见，不 panic，Ticket 03 的 `AXTabGroup` 仍正常工作）。
- [ ] `cargo test`、`cargo clippy --all-targets`、`scripts/check-workspace` 全绿，符合行数与 lint 规范。
- [ ] 真机 Finder / Ghostty 实测：待人工验收。
