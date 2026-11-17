# 03: 平台目标解析与 Focus Display

**需要构建：** Space next/prev、显示器方向邻接、Focus Display 解析、指针聚焦与真实 Space 切换命令。

Status: resolved

- [x] Space 顺序保留类型并过滤 Fullscreen/未知相对目标。
- [x] Display 方向使用非零投影重叠的矩形邻接。
- [x] Space switch 走现有 SkyLight setter 并读回 current/active Space。
- [x] 无 managed window 的 display focus 可以将指针移入目标显示器。
- [x] 单 Space/单显示器返回明确 no-op/no-neighbour。

## Answer

- `SpaceInfo` 保留 SpaceType；next/prev 只遍历 UserDesktop 并循环。
- Display 方向按非零投影重叠与边缘距离解析。
- Space switch 走现有 SkyLight setter；display focus 无 managed window 时使用 `CGWarpMouseCursorPosition`。
