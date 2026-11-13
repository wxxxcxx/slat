# 05: 收拢纯布局与浮动核心

**需要构建：** 构造窗口事实和容器值后，直接得到四态结果、浮动命令结果、浮动层焦点归属、overlay 位置和窗口分类。这些测试不启动桌面假实现，也不经过协调器。

**阻塞于：** 01（替换测试计数硬门）

Status: resolved

- [x] 四态评估的普通、居中、blur proxy、icon-only 与固定尺寸边界保持覆盖。
- [x] 浮动移动、缩放、clamp、settle 结果由公共几何契约覆盖。
- [x] 浮动层顺序、缓存和焦点归属按行为场景收拢。
- [x] overlay 首次放置、隐藏、未变化与真实移动保持覆盖。
- [x] 窗口分类规则和缓存边界不再依赖缺陷编号命名。
- [x] `swift test` 全绿，迁移账本中对应条目完成。

## Answer

将五组纯计算测试收拢到公开契约场景：`TilingEvaluator` 的四态与固定尺寸/最小尺寸容差，`FloatingGeometry` 的移动、缩放、三态结果与 settle 常量，`FloatingLayer`/`FocusOwner` 的层序、缓存、导航和焦点归属，`WindowClassifier` 的本地规则、尺寸探测与未知 subrole 边界，以及 `OverlayPlacement` 的首次、隐藏、未变和真实移动。

测试只构造领域值，不启动 `FakeDesktop`、协调器或真实桌面枚举；原先依赖系统枚举的 `WindowFacts` 投影自测已删除。五个 suite 的 `@Test` 声明数从 52 降到 33，迁移账本已同步记录替换与覆盖去向。

Merge commit: `3f6449e1be35e78c251f1fddf55004e14126a2f9`
