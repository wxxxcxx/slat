# 变暗访问器收敛

Id: 17
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

非活动窗口变暗的三个访问器各自展开同一段「`decorations.inactive.dim.*` → `options.dim_inactive_*`」优先级链；`window_dim_ratio` 还用「是否配置了 color」判断这不是比例变暗。overlay 与 native 变暗可能给出不同答案。

## 现状（只读核对，基线 `acc4d72`）

- `src/config.rs:328-349` `dim_inactive_opacity`。
- `src/config.rs:351-361` `dim_inactive_color`。
- `src/config.rs:470-499` `window_dim_ratio`。

## 处理方向

不预设。一个内部 resolver，三个访问器薄包装。

## 边界

- 不改 overlay 与 native 变暗的分工。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：配置了 color 时三者的互斥关系一致（ratio 返回 None、opacity/color 生效）。
