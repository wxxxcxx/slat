# 「窗口可见」两个报告面同名不同义

Id: 22
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

「窗口可见」在两个报告面同名不同义：state 文档（`ecs/state.rs`，复核约 :313-315）的「可见」含 `space_visible` 与 sliver 重叠判定；inspection（`inspection/spool.rs`，复核约 :154）的 `visible` 是 `!hidden && !parked`，几何可见性另放 `on_screen`。同名两义，读者易混。

## 现状

- state 文档的 `visible` 与 inspection 的 `visible` 判据不同；07 号票已把 inspection 的几何归属显式化为 `state.display_id`/`on_screen`。

## 处理方向

不预设。命名区分（如把其一改名）或统一口径；评估对外契约（v3 字段名冻结）与 Lua/CLI 消费者。

## 边界

- 尽量不改 v3/wire 字段名；不动 07 已定的 `on_screen`。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：同一窗口在两个报告面的「可见」口径关系被显式断言（一致或按命名各自成立）。

## 处置（2026-10-08，重开并彻底解决：改名）

用户裁决「可以改字段名，不要只做一半」后重开本票。**彻底消除同名**：inspection **窗口行/列成员的 presence 字段 `visible` → `present`**；`--show` 叶子白名单 `state.visible` → `state.present`。Space/SpaceLayout 行的 `state.visible`（Space 可见性，与 state 文档 `SpaceState.visible` 同义）与 state 文档 v3 的 `WindowState.visible`（几何谓词）**不改**（互不冲突）。**不加兼容别名**：`--show state.visible`（窗口）现在被拒（`invalid_request`），`--show state.present` 生效。

- 三分口径：`state.present`（inspection 窗口 presence：`not minimized/hidden/parked`）/ `state.on_screen`（几何）/ `visible`（窗口面只属 state 文档的几何谓词；Space 面属 Space 可见性）。
- 更新：`src/inspection/spool.rs`（字段名+注释）、`crates/shared_types/src/inspection.rs`（白名单叶）、`crates/shared_types/src/state.rs` 与 `src/ecs/state.rs`（注释）、`src/tests/state.rs`（更名+键+AC-1/AC-2 断言）、`docs/NATIVE_INSPECTION.md`、`docs/QUERY_AND_SUBSCRIBE_FORMAT.md`。

## 验收（2026-10-08）

reviewer-a 通过：窗口面 `visible` 全改（grep 复核 0 残留）、Space 侧与 native 链未过改、白名单叶与新字段一致（AC-2 鉴别：`state.visible` 拒 / `state.present` 通）、值语义不变（AC-5 sliver 时 `present==true`）。测试更名为 `window_present_field_is_presence_not_the_state_visible_predicate`。门禁：fmt；两套 clippy；`cargo test -p spool` **1503 通过 / 0 失败 / 2 忽略**；`cargo test --workspace` **1503+24+9+99+6 全绿**。

## 遗留（非阻断）

- SpaceLayout 行无 inspection detail 测试锚定（列成员 `present` + 行 `state.visible`）；靠 grep 门防护，后续可补断言。
