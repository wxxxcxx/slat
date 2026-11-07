# 窗口所属显示器的统一判定

Id: 07
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

「某窗口属于哪块显示器」有四种判定（面积重叠 / 最近视口 / strip 成员 / strip 归属+frame），跨屏或屏外窗口会得到不同归属；inspection 甚至可能在同一行里报出自相矛盾的 `display_id` 与 `on_screen`。决定一个统一入口与显式的成员关系用途。

## 现状（只读核对，基线 `acc4d72`）

- `src/ecs/state.rs:29-45` `window_visibility`：最大面积重叠。
- `src/ecs/exit_restore.rs:70-89` `nearest_viewport`：最大重叠，再按平方间距、id。
- `src/ecs/focus.rs:838-843`：由包含该窗口的 strip 反推屏（成员关系）。
- `src/inspection/spool.rs:130-134`：`display_id` 取 strip 归属，`on_screen` 取 frame 面积。

## 处理方向

不预设。抽一个「frame → 显示器」纯函数；成员关系与几何各保留显式用途并命名。

## 边界

- 不改布局以成员关系为权威（`src/ecs/layout.rs:685` 的注释）。
- 依赖 D2（02 号票）先确定「显示器矩形」的坐标系。

## 复核结论（2026-10-06，四模型）

GLM：`focus.rs:838-843` 的 strip 成员反推是**有意**的布局权威，不应计入待消除项。真正待修的两点：inspection 同一行 `display_id`（strip 归属）与 `on_screen`（frame 面积）双源；「最大面积重叠」算法两份拷贝（`state.rs:29-45` vs `spool.rs:136-147`）。详见[第一轮汇总](../peer-review-round1.md)。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：跨屏与屏外窗口在各报告面归属一致——同一行的**几何**归属 `state.display_id` 与 `on_screen` 由同一次最大重叠计算得出，不存在 `on_screen==true` 而 `state.display_id` 与 observed 帧不相交的行；**成员**归属 `layout.display_id` 允许与 observed 帧不相交，且必须与几何归属在同一行同时可见（裁决 G-1，2026-10-07）。

## 裁决与实施（2026-10-07，雕琢流程）

三规划并行 → 选优（Borda 持平于 A/B，用户裁决取 **B 彻底·单源**）→ 两轮质证修订 → 定案（终版 spec 经用户确认，含 G-1）。实施：

- **唯一几何原语** `src/ecs/display_attribution.rs`：`best_overlapping_display`（`screen_area` 重叠面积最大者胜；面积并列取最小 display id，`fold` 比较 `(area, Reverse(id))` 而非 `max_by_key`；无正面积 None；返回交集矩形）+ `shows_more_than_sliver`。**两份手写拷贝删除**：`state.rs` 删私有 `window_visibility`（同步删 `:8-9` import），`inspection/spool.rs` 内联循环改调原语。
- **两权威并列命名**：v3 `WindowState.display_id` 保持**几何**义（不改名/版本）；inspection `layout.display_id` 保留**成员**义；inspection 新增 `state.display_id`（几何，与 `on_screen` 同一次计算）；`shared_types` 白名单成对追加 `state.display_id`/`state.on_screen`（native 源仍拒绝）。
- **`nearest_viewport` 正重叠档并入原语**（只用原语取 id、回查候选得视口；零重叠「间距²→id」兜底保留；capture `screen_area`/restore `checked_viewport` 候选源逐字不动），经证为**逐位等价**（正重叠候选距离项恒 0）。
- **G-1**：验证句先按新口径改写（首个提交只改票据文本 `8dd67e7`），再动代码。

## 验收（2026-10-07）

阶段 6 双评审（A 通过 / B 通过，零高严重）；两位均独立做回退/变异验证证实鉴别力（摘除白名单两叶 → 6 个系统测试 + AC-10 红；`>`→`>=` → 恰-sliver 两面红；去 `Reverse(id)` → AC-1(a) 红），并字节还原。门禁：`cargo fmt --all --check`；`cargo clippy -p spool --all-targets -- -D warnings`；`cargo clippy --workspace --all-targets -- -D warnings`；`cargo test -p spool` **1446 通过 / 0 失败 / 2 忽略**；`cargo test --workspace` **1446+24+9+99+6 全绿**。

## 遗留（非阻断）

- 唯一行为变更（有意）：面积并列（窗口骑缝）时归属由「哈希迭代序（不可复现）」改为「最小 display id（可复现）」，并连带两报告面布尔位；AC-4 夹具钉死。
- AC-2 读 inspection `layout` 组而非 `layout.display_id` 叶（该叶从未在白名单，未新增过滤字段）——成员/几何并列验证效力保留。
- 实现细节：`spool.rs` 内层绑定 `display_id` 与成员 `display_id` 同名遮蔽（外观，非缺陷）。
