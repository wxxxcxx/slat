# 02: 查看容器树并交换容器

**需要构建：** 用户可以查看当前容器结构和 ContainerID，并用方向或两个精确 ContainerID 交换同一树内两个互不包含的 Tiling Container 子树。

Blocked by: 01 强类型热键命令与共享 action 描述

Requires: none

Status: ready-for-agent

- [ ] `tree` 输出 Space、Display、Tiling/Floating ContainerID、焦点与结构。
- [ ] 方向交换从 Focused Tiling Container 本身开始，目标不再下沉到叶。
- [ ] 显式交换保留双方 split 结构、内部 ratio、ContainerID 和父槽位 ratio。
- [ ] 不存在、同容器、祖孙、跨树和 Floating Container 交换返回准确结果，不报假成功。
- [ ] CLI、RPC、Lua hotkey、tree 输出和回归测试形成可演示闭环。
