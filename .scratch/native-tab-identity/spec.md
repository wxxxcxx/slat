# Spec: 双层窗口身份分离与 macOS Native Tab 连续性

- Status: in-progress
- Item: #194
- Decision: Owner 明确采用「双层身份分离（Domain 持稳定 `LogicalWindowId` + Platform 持易变 `SurfaceId` + Daemon 唯一 `WindowIdentityRegistry` 双向绑定）」完整 4 票路线。

## 1. 问题与背景

在 macOS 上，Finder、Ghostty 等使用 AppKit native tab 的窗口会为每个 tab 分配独立的 `CGWindowID` 表面；切换 tab 时，`AXWindows` 与 `AXFocusedWindow` 切换到新选中 tab 的 `CGWindowID`，旧 tab 表面转入 parked（`is_on_screen = false`）或被 teardown。

当前 `spool` 将 OS `CGWindowID`（`WindowId(u32)`）直接充当领域布局身份，导致布局稳定后点击 Finder / Ghostty 的另一个 native tab 时：
1. 旧 tab 表面因 `!is_on_screen` 或 200ms `liveness` 轮询被当成已关闭窗口从 `WindowChain` 驱逐，触发 `WindowGone` reflow；
2. `place_appeared_window` 抢跑将新 tab 表面作为全新窗口插入布局并写几何，随后完整快照再次重排；
3. 槽位位置、焦点归属、Monocle 目标与 Stand-in（替身窗口）发生错位或破坏性重建。

## 2. 架构设计：双层身份分离 + 单一边界翻译官

### 2.1 类型边界（编译期隔离）

在 `spool-domain` 定义两类不可混用的身份类型：
- **`LogicalWindowId(pub u64)`**：Spool 拥有的稳定逻辑窗口身份。一扇原生多 tab 窗口在布局树里只对应一个 `LogicalWindowId`，跨 tab 切换、tab bar 收起/重开保持不变，只有逻辑窗口真正关闭时才结束。
- **`WindowId(pub u32)` / `pub type SurfaceId = WindowId;`**：macOS WindowServer 表面句柄（`CGWindowID`），仅用于平台快照、AX 事实、CG/SLS API、系统事件观察、几何回声抑制（`EchoLedger`）、appeared 写确认与底层代理窗口映射。

归属划分：
- **领域层（`LogicalWindowId`）**：`WindowChain`、`KnownSpaces`、`KnownSpaceState`（`first_seen`、`departure_slots`、`floating_layer`、`user_floating`、`layout_memory`、`MaximizeState`）、`FocusOwner`、`RuleDecisionLedger`、`SlotDragState`、`Stand-in` 逻辑归属与控件状态、`ContainerId::Floating(LogicalWindowId)`。
- **平台与 OS 交互层（`SurfaceId`）**：`WindowSnapshot`、`AXWindowFacts`、`LiveWindow`、`SystemEvent`、`WindowFactChange`、`liveness`、`SessionPoll`、`EchoLedger`、`appeared_write_confirmations`、`ProxyRegistry`。

### 2.2 唯一边界翻译官：`WindowIdentityRegistry`（位于 `spool-daemon`）

维护 `LogicalWindowId <-> active SurfaceId` 双向映射及瞬时元数据：
- 单调递增分配 `LogicalWindowId`；
- 记录每个 `LogicalWindowId` 当前绑定的 `active_surface: SurfaceId`、`pid: ProcessId`、瞬时 `tab_group_hash: Option<u64>`，以及刚被替换下线的 `retired_surfaces`（供 `liveness` / `membership` 识别并忽略已交接的旧表面，不触发 `WindowVanished` / `WindowGone` 驱逐）；
- **切 tab 时只发生边界重绑**：将 `logical_id` 的 `active_surface` 从 `old_surface` 切换为 `new_surface`，`spool-domain` 的 `WindowChain`、槽位索引、宽比、Monocle 目标、Stand-in 逻辑归属零变更、零重排、零 reflow；
- **IPC / RPC / CLI 兼容**：外部契约继续使用裸 `u32`（`CGWindowID`）。输出 dump/explain/undo 时通过 `registry.active_surface(logical_id)` 转为 `u32`；接收 RPC `windowId` 时通过 `registry.logical_id_for_surface(surface)` 反查 `LogicalWindowId`。

### 2.3 分层连续性信号（宁缺勿滥，拒绝几何启发式）

严禁使用「同 app + 同 frame」几何启发式合并窗口。只承认两类确定性信号：

1. **信号 1（即时、纯公开 AX）：`(pid, AXTabGroup CFHash)` 瞬时令牌**
   - `spool-platform` 读取窗口直接子元素中恰好一个 `AXTabGroup` 的 `CFHash` 作为 `AXWindowFacts.tab_group_hash: Option<u64>`；
   - `tab_group_hash` 是**瞬时分组令牌**而非持久主键：关到剩 1 个 tab 收到 `kAXErrorInvalidUIElement (-25202)` 时仅清空该 `LogicalWindowId` 的瞬时令牌，绝不销毁 `LogicalWindowId`；
   - 当新表面到达（`place_appeared_window` 或 `reconcile_membership`）且同 `pid` 下已有 `LogicalWindowId` 持有相同 `tab_group_hash`（且其旧表面已离屏/被撤下），立即执行边界表面重绑，拦截新窗口插槽与 `WindowGone` 驱逐；
   - 拖出 tab 独立成窗时，新窗口不共享原 `AXTabGroup` 令牌，自然分配独立 `LogicalWindowId`。

2. **信号 2（补齐 1→2 tab、关到剩 1 tab 重开、后台无 AX 切 tab）：SkyLight `1325/1326` 成对 Space Handover**
   - `spool-platform::skylight` 绑定 `SLSRegisterConnectionNotifyProc`，监听 `1325`（window join space）与 `1326`（window leave space）；
   - 配对守卫：同 `SpaceId`、同 `pid`、50ms 配对时间窗、**Space 切换期间禁止配对**、不依赖 1325/1326 投递顺序；
   - 若配对成 `old_surface -> new_surface`：
     - `new_surface` 尚未入表 → 直接重绑 `old_surface` 所属的 `LogicalWindowId`；
     - `new_surface` 因 AX 早到（实测 ~40ms）已被当成独立窗口建出临时 `LogicalWindowId` → 撤销临时 `LogicalWindowId`，将 `new_surface` 回合并到原 `LogicalWindowId` 槽位。
   - 孤立 join（未配对）= 真新窗或拖出 tab；歧义或迟到丢失事件不回退猜测，安全降级。

## 3. 拆分票据（严格串行，前票合入 main 后再开下一票）

1. `01-domain-logical-window-id.md`：`spool-domain` 引入 `LogicalWindowId` / `SurfaceId` 类型分离（纯重构，零行为变更，daemon 暂用 1:1 透传适配）。
2. `02-daemon-window-identity-registry.md`：`spool-daemon` 引入 `WindowIdentityRegistry` 并划清 `EngineHost` 领域态与表面态边界（纯重构，零行为变更）。
3. `03-ax-tab-group-handover.md`：`spool-platform` 采集 `AXTabGroup` 瞬时令牌 + `WindowIdentityRegistry` 接管与 `liveness`/`membership`/`place_appeared_window`/`Monocle`/`Stand-in` 全链路保护 + 确定性单测。
4. `04-skylight-space-handover.md`：`spool-platform::skylight` 接入 1325/1326 成对 Space Handover + AX 抢跑回合并 + 确定性单测（真机验收标 `待人工验收`）。

## 4. 非目标

- 不改变 `spool-ipc` 对外 JSON schema 与 Swift typeshare 协议。
- 不实现 Spool 自绘 Column Tabs。
- 不使用几何/标题/时间窗纯启发式合并独立窗口。
