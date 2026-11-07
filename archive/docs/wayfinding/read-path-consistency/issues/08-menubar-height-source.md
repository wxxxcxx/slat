# 菜单栏高度单一来源

Id: 08
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

菜单栏（含 notch）高度有两套来源与两套组合规则：ECS 用私有 API + safe area 且不裁剪，Bar 用 `frame − visibleFrame` + 状态栏厚度并裁剪到 `[18, 64]`。同一块屏可能得到不同的「可用顶部」。

## 现状（只读核对，基线 `acc4d72`）

- ECS：`src/manager.rs:770-771` `SLSGetDisplayMenubarHeight` → `Display.menubar_height`；notch `src/ecs/display.rs:323-327`；合成 `src/manager/display.rs:144-148`（`override.unwrap_or(menubar).max(notch)`，不裁剪）。
- Bar：`src/bar/placement.rs:16-24` `menu_height`（`screen.y + screen.height − visible.y − visible.height` 与 `safe_top` 取大，`clamp(18,64)`，回退 `NSStatusBar` 厚度）；输入 `src/bar/appkit.rs:867-868`。

## 处理方向

不预设。候选：一个来源，两种表示（点值 / 裁剪策略）显式；或让 Bar 读 ECS 的值（需保留 Bar 独立于 ECS 运行的能力）。

## 边界

- 不改 notch 与菜单栏的取舍规则。
- 依赖 D2（02 号票）确定坐标系后再统一数值口径。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：同一屏上布局视口顶部与 Bar 面板顶部一致（一致性判据＝权威带 B 经单裁剪点后的绘制值；B∉[18,64] 时按「两种表示」显式分裂并 warn）。

裁决 D-1（2026-10-07，用户）：采用 **(a) 激进**——把 Cocoa `frame−visibleFrame` 顶边差作为观测并入 ECS 组合，菜单栏带成为全仓唯一权威值；该并入改布局数值，**以 AC-11 真机 SLS 读数记录为结案前提**，且须与「通道 + 单裁剪点」搬迁分离提交、可独立回退。

## 裁决与实施（2026-10-07，雕琢流程）

三规划并行 → 选优（Borda：方案 B 胜出，均分 63.5/70）→ 两轮质证修订 + 最终质证 → 主审收敛；用户确认终版并裁 **D-1=(a)**。方案：

- **唯一来源**：`Display::menubar_height()` 是全仓唯一权威带值；经 `QueryStateParams::menu_band_by_display` → `BarStateParams::extract` 以 `BarDisplay.band: Option<i32>` 纯数据通道进 Bar 快照（`Some(0)` 与 `None` 区分「权威 0」与「未投影」）。
- **唯一组合规则**：新纯函数 `src/manager/band.rs::menu_band_points`（`BandObservation`）；ECS 与 Bar fallback 调同一函数。D-1(a) 下 ECS 观测集含 Cocoa 顶边差。
- **两种表示**：布局用不裁剪精确整点带（`safe_area`/`checked_viewport`）；Bar 用同一整数带 + 绘制包络 `[18,64]`，裁剪收敛到 `BarPreferences::for_menu_height` 一处。
- **Bar 独立**：`band=None` 时走 Bar 自带观测（同一规则）fallback，永不因 ECS 缺席停产。
- **分裂可诊断**：`Bar` 按 `(display_id, band, drawn)` 签名节流发一条 warn。
- 文档同 change：CONTEXT（Menu-Bar Band）、BAR、ARCHITECTURE、CONFIGURATION（px→points + 同时移动 Bar 面板）。

### 分离提交（spec §8 风险 1/2）

「通道 + 单裁剪点」搬迁与「Cocoa 顶边差并入（(a)）」分两个提交，后者可独立回退。**top_inset-only 改动**（回退=摘除下列各行即回到 (b) 形态，其余不动）：

- `src/manager/display.rs`：字段 `top_inset_observation`（声明+doc）、`Display::new` 初始化、`menubar_height()` 的 `top_inset: Some(...)`（回退改 `None`）、`set_top_inset_observation` setter、AC-12 测试 `a_cocoa_top_inset_reserves_the_layout_band`。
- `src/ecs/display.rs`：`read_display_properties_trigger` 内 Cocoa 顶边差读取闭包与「读到才写」写入。
- 文档：BAR/CONTEXT 中各一句对 Cocoa 顶边差的枚举。

### 验收（2026-10-07）

阶段 6 双评审（A 通过 / B 通过，零高严重）；两位均做变异证伪并字节还原（去权威直通→多测红；去节流清表→AC-13 红；把 `[18,64]` 加回布局→5 测红）。门禁：`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool` **1460 通过 / 0 失败 / 2 忽略**；`cargo test --workspace` **1598 通过 / 0 失败**（1460+24+9+99+6）。

### 遗留（非阻断；结案前提）

- ~~**AC-11 真机**（结案前提，(a) 必需）~~：2026-10-09 已记录，七项判据全过。关键读数：**非菜单栏拥有屏的 SLS 返回 30**（不是 0）；WindowServer 在**两块屏都画菜单栏窗口**（内置 33pt、外接 30pt），预留比窗口高 1pt，合成带 34/31；`drawn == band`、151 秒内 0 条 split warn；缝为 `带底 + padding.top` 且无重叠；自动隐藏开关后布局回到逐帧一致的先前帧。读数工具与记录表：[`scripts/probe-menubar-band.m`](../../../../scripts/probe-menubar-band.m) + [AC-11 实录](../../../reviews/evidence/menubar-band-ac11-2026-10-08/README.md)。
- AC-3/AC-12 的 Bar 腿为组合覆盖（mock 屏无顶边差），由 AC-8 通道 + 直通测试链式覆盖。
- `locate_dock` 的带输入随 `top_inset` 变化（(a) 的预期连带，真机留意）。

## Resolution

2026-10-09 真机结案。唯一来源与唯一组合规则（`Display::menubar_height()` 经
`menu_band_points`）在外接屏 + 内置刘海屏上给出与 Bar 绘制值一致的带（34 / 31），
非菜单栏拥有屏的 SLS 读数为 30 已记录，(a) 的 Cocoa 顶边差并入得到确认：外接屏
的可见预留（31）高于其 SLS（30），合成带取前者，与 WindowServer 实际绘制的菜单栏
窗口（30pt + 1pt 分隔线）一致。

判据 2/3/6 按"带 + padding"接受：用户配置 `padding = 4`，实测缝隙恰为 4pt、
无重叠（`窗顶 = 带底 + padding.top`，两块屏精确成立）。用户 2026-10-09 选择接受该
读数而非把 padding 临时置 0 再测，故本票据此结案。

读数同时暴露并修好了 AC-11 探针自身的缺陷：`NSScreen.visibleFrame` 是每进程状态，
命令行探针读到的外接屏预留是过期值（0），与 daemon 同秒读到的 31 矛盾。探针现增补
WindowServer 菜单栏窗口核对，`scripts/probe-menubar-band.m`。
