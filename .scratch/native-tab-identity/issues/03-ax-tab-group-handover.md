# Ticket 03: `AXTabGroup` 瞬时令牌采集与 Native Tab 切表接管闭环

- Status: blocked
- Blocked by: 02-daemon-window-identity-registry
- Requires: none
- Evidence: none

## 目标

通过公开 Accessibility API 采集直接子 `AXTabGroup` 的瞬时令牌（`CFHash`），在 `spool-daemon` 接入 native tab 切换的表面重绑，彻底消除布局后点击 Finder / Ghostty 已有 native tab 导致的驱逐、重排、抢跑闪烁与焦点/Monocle/Stand-in 错位。

## 范围

1. `spool-platform::accessibility`：
   - 新增直接子元素读取封装，仅当窗口 `AXChildren` 中存在**恰好一个** `AXRole == "AXTabGroup"` 直接子元素时，读取其 `CFHash` 作为 `tab_group_hash: Option<u64>`（读取失败或 `-25202` 返回 `None`，不报错中断）。
   - `AXWindowFacts` 与 `LiveWindow` 增加 `tab_group_hash: Option<u64>` 字段，在 `read_facts` 中填充。
2. `spool-daemon` 切 tab 接管与全链路保护：
   - `WindowIdentityRegistry` 增加 `match_tab_group(pid, tab_group_hash) -> Option<LogicalWindowId>` 与令牌更新方法（当 `tab_group_hash` 变为 `None` 时仅清令牌，**绝不销毁 `LogicalWindowId`**）。
   - **`place_appeared_window` 拦截抢跑**：当新表面 `new_surface` 携带 `(pid, Some(hash))` 且命中已有 `LogicalWindowId`（其旧表面已 off-screen 或即将离开）时，直接执行 `rebind_surface(logical_id, new_surface)` 并复用原槽位，不插入新槽。
   - **`reconcile_membership` 保护**：新表面先与已有 `LogicalWindowId` 按 `(pid, tab_group_hash)` 做重绑；对已重绑的旧表面（`is_retired_surface`）直接忽略，不从 `KnownSpaces` 移除 `LogicalWindowId`，不触发 `WindowGone` reflow。
   - **`liveness` 保护**：`liveness` 轮询对 `is_retired_surface(surface)` 或在同拍已被接替的旧表面不触发 `evict_dead_window`。
   - **焦点 / Monocle / Stand-in 连续性**：
     - 切 tab 后 `FocusChanged(Some(new_surface))` 映射到同一 `LogicalWindowId`，`FocusOwner` 与 `MaximizeState(Monocle)` 目标不丢失、不退出 Monocle；
     - 已呈现的 Stand-in 逻辑归属保持不变，不销毁重建，仅更新底层关联表面引用。
3. 确定性单元测试（无需真机）：
   - 已有 2+ tab 窗口点击切 tab（`old_surface` off-screen + `new_surface` on-screen + 同 `(pid, tab_group_hash)`）：槽位索引、宽比、链长度不变，无 `WindowGone` reflow；
   - 多 tab 新增与关闭非最后 tab：不新增多余槽位；
   - 关到剩 1 个 tab（`tab_group_hash` 变为 `None` / `-25202`）：`LogicalWindowId` 与槽位完整保留；
   - 拖出 tab 独立成窗（新表面无同 `tab_group_hash`）：分配新 `LogicalWindowId` 并独立占槽；
   - 同 app 两个逐位同 frame 的独立窗口（无 `tab_group_hash` 或不同 hash）：**绝不误合并**；
   - Monocle 状态下切 tab：不退出 Monocle，焦点保持在当前 `LogicalWindowId`；
   - Stand-in 状态下切 tab：不销毁重建替身。

## 不做

- 本票不实现 SkyLight 1325/1326 私有通知（留待 Ticket 04）。
- 不做真机自动化操作（真机验收在 spec 收尾按需进行并标 `待人工验收`）。

## 验收标准

- [ ] `AXWindowFacts` 正确采集直接 `AXTabGroup` 的 `tab_group_hash`，无 tab group 或 `-25202` 时安全返回 `None`。
- [ ] 上述 7 类确定性单测全部新增并通过。
- [ ] `cargo test`、`cargo clippy --all-targets`、`scripts/check-workspace` 全绿，符合行数与 lint 规范。
