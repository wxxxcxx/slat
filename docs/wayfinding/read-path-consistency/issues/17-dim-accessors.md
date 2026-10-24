# 变暗访问器收敛

Id: 17
Type: task
Label: wayfinder:task
Status: superseded（2026-10-24：inactive dim 功能已移除）
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

> 2026-10-24：窗口 border 与 dim 已从配置和运行时移除；本票保留为当时访问器收敛的历史记录。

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

## 处置（2026-10-08，轻量版雕琢流程）

新增内部 `InactiveDim` + `Config::inactive_dim()` resolver，把优先级链（`decorations.inactive.dim.*` → `options.dim_inactive_*`，night 回退 opacity，color 经 `configured_rgb`）解析一次；`dim_inactive_opacity`/`dim_inactive_color`/`window_dim_ratio` 改薄包装，签名与返回语义（color 缺省/畸形→白或 0、ratio 互斥 None、不 clamp）不变。边界：不动 overlay/native 分工。

## 验收（2026-10-08）

测试 `dim_accessors_share_one_precedence_chain` 覆盖 legacy options/legacy color/decorations 覆盖/夜间回退，并钉「color 配置时 ratio 返回 None、opacity/color 生效」。门禁：fmt；两套 clippy；`cargo test -p spool` **1493 通过 / 0 失败 / 2 忽略**。
