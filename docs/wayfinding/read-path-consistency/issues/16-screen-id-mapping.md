# NSScreen 与 display id 映射抽取

Id: 16
Type: task
Label: wayfinder:task
Status: open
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
