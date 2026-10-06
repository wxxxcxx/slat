# 边框圆角 Auto/10.0 单一来源

Id: 18
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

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
