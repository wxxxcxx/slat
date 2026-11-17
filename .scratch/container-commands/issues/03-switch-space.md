# 03: 切换 Focus Display 的 Space

**需要构建：** 用户可以切换 Focus Display 的当前 Space，并在切换后聚焦目标 Space 记住的 Focused Container。

Blocked by: 01 强类型热键命令与共享 action 描述

Requires: active_multi_space

Status: ready-for-agent

- [ ] `switchSpace` 支持 `next`、`prev` 与精确 SpaceID。
- [ ] 相对切换只遍历 ordinary desktop Space 并循环。
- [ ] 单 ordinary Space 返回 `noop`。
- [ ] 切换后恢复 remembered Focused Container；split 会激活 active descendant window。
- [ ] CLI、Lua hotkey 与真实 Space current/active 读回形成闭环。
