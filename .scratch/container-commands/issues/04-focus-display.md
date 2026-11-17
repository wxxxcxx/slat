# 04: 切换 Focus Display

**需要构建：** 用户可以用方向或 DisplayID 把键盘焦点交给另一块显示器；空显示器只移动指针，后续相对 Space 命令继续使用该 Focus Display。

Blocked by: 01 强类型热键命令与共享 action 描述

Requires: multi_display

Status: ready-for-agent

- [ ] `focusDisplay` 支持方向与精确 DisplayID。
- [ ] 优先激活目标显示器当前 Space 最新的 managed window；split 激活 active leaf。
- [ ] 没有可激活窗口时移动指针，不伪造系统焦点。
- [ ] Focus Display 状态可被后续相对 `switchSpace` 使用。
- [ ] 单显示器方向目标返回 `noNeighbour`。
