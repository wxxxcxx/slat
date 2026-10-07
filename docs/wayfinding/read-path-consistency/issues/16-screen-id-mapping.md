# NSScreen 与 display id 映射抽取

Id: 16
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

「读 `NSScreenNumber` 键并转 `u32`」这段映射在同一仓库出现四份。当前语义相同，但过滤/去重策略可能各自演化。

## 现状（只读核对，基线 `acc4d72`）

- `src/util.rs:409-415` `read_screen_property`。
- `src/bar/appkit.rs:1199-1209` `screens_by_id`。
- `src/overlay.rs:632-643` `screen_frames`。
- `src/platform/inspection/topology.rs:40-48`。

## 处理方向

不预设。抽一个共享函数。注意 inspection 的平台边界：它不得依赖 ECS，抽取位置需满足该约束。

## 边界

- inspection 保持独立，不引用 ECS 类型。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试（或沿用）：四处映射对同一组 NSScreen 返回相同结果。

## 处置（2026-10-08，轻量版雕琢流程）

抽唯一 `src/util.rs::screen_display_id(&NSScreen) -> Option<u32>`（读 `NSScreenNumber` 转 `u32`）；`read_screen_property`、`bar/appkit.rs::screens_by_id`、`overlay.rs::screen_frames`、`platform/inspection/topology.rs` 四处改调它，各自过滤/去重/截断策略保留。`util.rs` 无 ECS 依赖，满足 inspection 平台边界。`examples/overlay_render_probe` 补 `mod util` 桩以保持编译。

## 验收（2026-10-08）

结构锁测试 `src/tests/screen_id_mapping.rs`：`NSScreenNumber` 键在生产代码只出现在 `util.rs`，四个调用点各含一次 `screen_display_id(&screen)`（变异：overlay 改回内联→两测试红）。门禁：fmt；两套 clippy；`cargo test -p spool` **1492 通过 / 0 失败 / 2 忽略**。
