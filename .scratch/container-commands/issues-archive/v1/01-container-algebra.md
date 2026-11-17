# 01: Container 身份与树代数

**需要构建：** Tiling/Floating Container 的统一只读身份、split 子树交换、子树摘除/接纳与 `tree` 查询所需纯值模型。

Status: resolved

- [x] ContainerID 在一次 daemon 会话内跨 Space 稳定且唯一。
- [x] 交换任意互不包含的 Tiling Container，保留子树、ratio、ID 与位置槽位。
- [x] 祖先/后代、跨树和浮动容器交换明确拒绝。
- [x] 支持整棵子树摘除、源焦点回退和目标槽位 50/50 接纳。
- [x] `tree` payload 暴露 Space、Display、tiling/floating container、焦点与结构。

## Answer

- ContainerID 使用 `t:<node>` / `f:<window>` wire 形式；Tiling NodeID 由进程级 allocator 保证跨 Space 唯一且迁移后不变。
- `swap_containers` 交换任意互不包含的 Tiling 子树，拒绝祖孙关系；方向 swap 从 Focused Container 本身出发。
- `detach_container` 保留 sibling ratios、按前兄弟→父→首个剩余容器回退焦点；`insert_subtree` 在目标焦点槽位建立 50/50 split。
- `tree` RPC 暴露 Space、Display、tiling 结构、floating containers 与焦点。
