# 边框圆角 Auto/10.0 单一来源

Id: 18
Type: task
Label: wayfinder:task
Status: superseded（2026-10-24：active window border 功能已移除）
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

> 2026-10-24：窗口 border 与 dim 已从配置和运行时移除；本票保留为当时 border radius 收敛的历史记录。

## Question

`Config::border_radius` 已把非 macOS 26 的 `Auto` 转成 `Value(10.0)`，但 `systems.rs` 又重写 `Auto` 分支，并对 macOS 26 的 `Auto` 回退到同一个魔数 `10.0`。常量与 `Auto` 语义各存两份。

## 现状（只读核对，基线 `acc4d72`）

- `src/config.rs:413-428` `border_radius`：`Auto if macos_major_version()==26 → Auto`，否则 `Value(10.0)`。
- `src/ecs/systems.rs:1518-1521`：`Auto => cache.detected_border_radius.unwrap_or(10.0)`。

## 处理方向

不预设。让 `systems` 只处理 `Config` 已解析的 `Value`；或把 `Auto` 的检测收进 config。

## 边界

- 不改 macOS 26 下 `Auto` 的含义。

## 复核结论（2026-10-06，四模型）

GLM：两处 `Auto` 分支**互斥不重叠**——`config.rs:426` 处理非 macOS 26，`systems.rs:1519` 仅在 macOS 26 可达。真正重复的只有魔数 `10.0` 与「Auto≈10px」语义（`:1520` 还重复了 config 已做的 `.max(0.0)`）。范围收窄为常量收编。详见[第一轮汇总](../peer-review-round1.md)。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：`Auto` 在 macOS 26 与非 26 下的取值一致且来自单一来源。

## 处置（2026-10-08，轻量版雕琢流程）

按复核收窄为常量收编：`BorderRadiusOption` 新增命名常量 `AUTO_FALLBACK_RADIUS: f64 = 10.0` 与 `resolved_radius(detected) -> f64`（`Auto` 优先检测值、否则回退常量；`Value` 夹零）。`Config::border_radius` 的非-26 `Auto` 分支与 `systems.rs::overlay_border_params` 均引用它，删除重复魔数与重复 `.max(0.0)`。macOS 26 判断与两分支互斥关系不变。

## 验收（2026-10-08）

测试 `auto_border_radius_reads_one_fallback_on_every_macos` + `decorations::tests::auto_resolves_through_the_shared_fallback`（宿主分支断言与单一常量比对；非-26 分支由 `resolved_radius` 单测覆盖）。门禁：fmt；两套 clippy；`cargo test -p spool` **1495 通过 / 0 失败 / 2 忽略**。

## 遗留（非阻断）

- `macos_major_version()` 是缓存的真实 FFI 值，单进程内无法同时走 26 与非-26 分支；测试按宿主实际分支 + 单一常量断言。
