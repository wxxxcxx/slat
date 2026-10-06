# Display::bounds() 的坐标系归属

Id: 02
Type: task
Label: wayfinder:task
Status: resolved
Assignee: codex
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

`Display::bounds()` 的 `min.y` 被加上了 `menubar_height()`（「菜单栏以下」语义），但同一个矩形被拿去和未偏移的原始 AX/CG 坐标比较。决定「显示器矩形」在全仓库指全帧还是菜单栏以下，并让两个语义各自有名字。

## 现状（只读核对，基线 `acc4d72`）

- `src/manager/display.rs:138-142`：`bounds()` 在 `min.y` 加 `menubar_height()`。
- 被当作原始矩形用于：
  - `src/commands/display_navigation.rs:43`、`:54`（排序）、`:96`（`display_at` 对原始指针坐标做点包含）。
  - `src/ecs/state.rs:38`（`window_visibility` 与窗口 frame 求交）。
  - `src/inspection/spool.rs:138`（`on_screen` 求交）。
- 窗口 frame（`ObservedWindowFrame`）与指针坐标来自 AX / CG 绝对坐标，未偏移。

## 复核结论（2026-10-06，7 模型聚焦复核）

派发 7 个只读会话（Nemotron 3 Ultra / Muse Spark 1.3 / Big Pickle / Space Bunny / MiMo-V2.6-Flash / Ling 3.1 Flash / Fledge Alpha）。**7 份全部返回：6 份确认**（Muse、Space Bunny、Ling、Fledge、MiMo、Big Pickle）；**Nemotron 的判定不可采信**——它假设坐标系为 CG Y-up（菜单栏在高 Y 一侧），与仓库事实矛盾（`inspection/spool.rs:97` 与 `platform/inspection/topology.rs:99` 均标 `global_y_down`，其余 5 份也确认 Y-down）。其「修法」若照做会破坏现网语义；它还违规把报告写到仓库根目录 `display_bounds_verification.md`（已删除）。

四份有效结论的共识：

1. **确认**：`bounds()`（`manager/display.rs:138-142`）是「菜单栏以下」语义，却被当未偏移全帧使用；另一侧（AX `ObservedWindowFrame`、SLS/CG 指针）确为未偏移的 `global_y_down`。
2. **可复现错误**：菜单栏带内指针使 `display_at` 返回 `None` → `mouse_target_unavailable`；贴顶/落带窗口被 `window_visibility`/`on_screen` 判为屏外或归属错误；竖直相邻双屏的缝带无归属；`focus.rs:843` 鼠标跟随落点偏低 `menubar/2`。
3. **需收窄**：`display_navigation.rs:43/54` 的排序/方向排序在真实菜单栏高度下不可达为错误（`m ≤ ~64pt` vs 屏高 ≥ ~700pt），应降为「语义不一致」。
4. **文档未列的同类调用点**（≥4 份一致）：`ecs/mouse.rs` 全家族（`:125,478,483-484,492-493,505,509,538-539`）、`topology.rs:207` 的 `covers()`（其自身 doc 承认窗口原点可位于菜单栏带，与实现矛盾）、`focus.rs:843`、`focus/stacking.rs:130`、`exit_restore.rs:229`、`visible_floating_entities`（`commands.rs:319` + 7 入口 + `admission.rs:456`）、`state.rs:207` 的 `DisplaySet.frame` 对外序列化、`inspection/spool.rs:163` 的 `geometry.bounds` 与 `platform/inspection/topology.rs:99` 同名字段两值。
5. **建议方向**：三语义各命名 —— `full_frame()`（原始全帧）/ `below_menubar()`（现 `bounds()`）/ `usable_viewport()`（`checked_actual_display_bounds`）；把 `bounds()` 改名以强制编译器列出全部调用点逐一改判。哪些 `visible_floating_entities` 调用点该用全帧还是可用区，需一次语义裁决。

6. **表述修正**（MiMo）：review D2 写「大小与 x 一致」不成立——`bounds()` 同时把高度减少菜单栏高度 `m`，不只是 `min.y` 偏移；影响面比 D2 描述的更宽。
7. **修正第 3 条**（Big Pickle 反对降级）：`display_navigation.rs:54` 的方向排序判据是两屏 `Δm ≠ 0`，与屏高无关，**可复现**（`L m=38` vs `R m=24` 等高并排时 `select_display(L, North)` 会凭空选中 R）；只有 `:43` 的循环排序键应降为语义不一致。
8. **修正第 4 条**（Big Pickle）：`topology.rs:31-35` 的 doc 主动承认窗口原点可位于菜单栏带并用 overlap 主动容忍，`covers()` 残留走 fail-open（安全方向）——不是「与实现矛盾」，只需补 doc 说明 `displays` 存的是 below-menubar 矩形。
9. **规模与测试盲区**（Big Pickle 全量 grep）：共 **45 处** `Display::bounds()` 调用点（39 生产 + 6 单测）；`focus.rs:843` 是路径形式 `.map(Display::bounds)`，改名 grep 抓不到。测试盲区：`mocks.rs:594` 所有屏统一 `menubar = 20`，`display_navigation.rs:114` 单测 `menubar = 0`，故 `Δm ≠ 0` 的跨屏错误在测试里结构性不可达。

**待真机确认**（Ling、Big Pickle）：`SLSGetDisplayMenubarHeight` 对非活跃显示器返回 0 还是系统值？刘海屏与外接屏的 `menubar_height()` 是否不等（决定 `Δm ≠ 0` 跨屏错误是否在真机出现）？方向不变。

## Resolution（实现完成，待验收）

三重命名经与用户讨论定为（避开与窗口 Frame 混用）：

- `Display::screen_area()` —— 全帧（原始 `CGDisplayBounds`）。
- `Display::safe_area()` —— 去菜单栏带（原 `bounds()`）。
- `Display::viewport()` / `checked_viewport()` —— 再去边距/Dock（原 `actual_display_bounds` / `checked_actual_display_bounds`）。
- `ActiveDisplay::screen_area()` / `ActiveDisplay::viewport(&config)` 同步改名。

**45 处改判**（39 生产 + 6 单测）：

- 用 `screen_area()`：`display_at`、`select_display` 排序与方向排名（含 `:54`，按 Big Pickle 保留为 bug 并修）、`window_visibility`、`on_screen`、`covers`、`focus.rs` 跟随求交、`focus/stacking`、`exit_restore` 选屏、`mouse.rs` 全家族、`visible_floating_entities` 各入口、`DisplaySet`。
- 有意保留 `safe_area()`：OSD 右上（`systems.rs`）、strip 初始原点（`native_space.rs`）、`viewport()` 的非法退化值、`display.rs` 的 notch/override 变更检测。
- 布局/滚动/鼠标继续用 `viewport()`。

**对外契约**：`shared_types::DisplaySet` 新增 `screen_area: Frame`（全帧，`#[serde(default)]`）；`frame` 保持可用区（去菜单栏带）原义，故 `float_at` 相对定位不变；Lua `display_of` 增加 `screen_area` 子表。

**行为变更**：菜单栏带内的指针与窗口现归其所在显示器（此前 `display_at` 返回 `None`、`window_visibility`/`on_screen` 判屏外）；`Δm ≠ 0` 的双屏不再被方向排序/横向 warp 误判为上下相邻。

**回归（有鉴别力，旧代码上失败）**：
`display_navigation_cursor_on_the_menu_bar_band_still_names_its_display`、
`display_navigation_direction_ignores_menu_bar_height_differences`、
`a_window_in_the_menu_bar_band_still_belongs_to_its_display`。

**验证**：`cargo fmt --all --check` 干净；`cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo clippy -p spool --no-default-features --locked -- -D warnings` 干净；`cargo test --workspace` = spool 1401 通过 / 0 失败 / 2 忽略，shared_types 24、其余 9/99/5 全绿。

## 验收（2026-10-06，GLM-5.3-Flash）

**通过**。三层命名与语义、45 处改判分类（命中/求交/排序 → `screen_area`；布局 → `viewport`；OSD/strip/退化 → `safe_area`）、`DisplaySet` 双字段与 `float_at`/Lua 消费方、三条回归的鉴别力均逐条核对无误；零遗留构造点、无旧名残留。四项门禁全绿（spool 1401/0/2，local_ipc 24，lua 9，shared_types 99，inspection 5；fmt 与两套 clippy 干净）。两条 x 轴等价观察项（`scroll.rs:403` 宽度、`tiled_visibility` parking 只比 x）无行为差异，不阻塞。

## 裁决（2026-10-06，用户）

1. **修复范围：全量改名审计。** `bounds()` → `below_menubar_frame()`，新增 `full_frame()`（原始 `CGDisplayBounds`）；按语义逐一改判全部 45 处调用点；补 `Δm ≠ 0` 的双屏回归。
2. **`display_navigation.rs:54`（方向排序）：保留为 bug 并修**（按 Big Pickle，`Δm ≠ 0` 可复现），用 `full_frame()`。
3. **`DisplaySet.frame`：两字段都给** —— 全帧与可用区并列，消费方自选。

## 处理方向

不预设。先确认真机行为（顶部菜单栏区域内的窗口应归哪块屏），再决定：给「全帧」与「可用区」各一个类型/方法名，命中与交集改用全帧。

## 边界

- 不改 `menubar_height` 的来源（见 08 号票）。
- 不重开 D1 的公式归属（见 01 号票）。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增回归：贴顶窗口与跨屏窗口的归属、`display_at` 点包含与原始 CG 坐标一致。鉴别力：恢复旧的 `bounds()` 偏移时测试应变红。
