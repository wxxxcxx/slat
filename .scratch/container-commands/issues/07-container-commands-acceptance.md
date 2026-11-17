# 07: 容器命令整体验收与清理

**需要构建：** 五组容器/Space/Display 命令形成完整、无遗留临时分支的交付面，并通过 deterministic、contract、E2E、system 与真机 core 回归。

Blocked by: 01 强类型热键命令与共享 action 描述；02 查看容器树并交换容器；03 切换 Focus Display 的 Space；04 切换 Focus Display；05 移动容器到 Space；06 移动容器到显示器

Requires: accessibility, screen_capture, multi_display, active_multi_space, window_space_write

Status: ready-for-agent

- [ ] 默认键位、CLI/help、Lua 示例、tree payload、ADR 与 spec 一致。
- [ ] `swift test`、workspace tests、check、fast、contract、e2e、system 与 build 全部通过。
- [ ] core 真机套件实际包含 Space/Display cases，缺 profile 时为 `BLOCKED`。
- [ ] 当前 WIP 中不再需要的临时实现与重复算法被删除。
- [ ] 每张 ticket 的 Answer 记录命令、profile 与证据边界。
