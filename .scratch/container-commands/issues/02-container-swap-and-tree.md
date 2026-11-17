# 02: 查看容器树并交换容器

**需要构建：** 用户可以查看当前容器结构和 ContainerID，并用方向或两个精确 ContainerID 交换同一树内两个互不包含的 Tiling Container 子树。

Blocked by: 01 强类型热键命令与共享 action 描述

Requires: none

Status: resolved

- [x] `tree` 输出 Space、Display、Tiling/Floating ContainerID、焦点与结构。
- [x] 方向交换从 Focused Tiling Container 本身开始，目标不再下沉到叶。
- [x] 显式交换保留双方 split 结构、内部 ratio、ContainerID 和父槽位 ratio。
- [x] 不存在、同容器、祖孙、跨树和 Floating Container 交换返回准确结果，不报假成功。
- [x] CLI、RPC、Lua hotkey、tree 输出和回归测试形成可演示闭环。

## Answer

- `tree` payload 为每个已初始化 Space 独立解析焦点。`focus_owner_for_space`
  与 `switch_space` 共用 `resolve_focus_owner`：先验证 remembered Tiling/
  Floating Container 仍属于该 Space，再按该 Space 的 tree focus 或 Floating
  entry point 回退。隐藏 Space 的 focused Container 被移除后，输出会与切回
  该 Space 实际采用的焦点一致。
- 原有容器交换实现已满足本票：方向交换从 Focused Tiling Container 的
  NodeId 开始；显式交换直接替换完整子树并保留内部结构、ratio、ContainerID
  和父槽位 ratio；不存在、同容器、祖孙、跨树和 Floating 均有独立结果。
- `tree_payload` 同时输出 `spaceId`、`displayId`、`current`、Tiling 结构、
  Floating ContainerID、window ID 与各层 focused 标记；CLI 人类输出与
  `--json` 使用同一 payload。RPC、CLI 与 Lua hotkey 的 `swap` 参数继续使用
  `direction` 或成对 `containerA`/`containerB`。
- 第一轮双轴 review 发现非当前 Space 可能暴露陈旧 remembered focus；修复后
  第二轮双轴 review 无高/中阻断项。低严重度残留仅为测试 helper 可复用性，
  以及 hidden Floating fallback 未新增专门回归。

定向验证：

```sh
cargo test -p spool-daemon tree_payload
cargo test -p spool-domain engine::tests
cargo test -p spool-domain tree::tests
```

完整验证：`swift test --package-path .`、`cargo test --workspace`、
`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、
`./scripts/test-e2e`、`./scripts/build` 均 PASS。

真机边界：`./scripts/test-system` 连续三次在当前双屏环境停在已存在的
`multi_display_restore` fixture，报 `second-display frame was unreadable`；
每次 probe cleanup 均通过。本次 diff 只改 domain tree focus 解析与 daemon
tree payload，不触碰 `spool-platform`、窗口写入或显示器逻辑，因此未把该项
写成 PASS，也未把它归因于 Ticket 02。
