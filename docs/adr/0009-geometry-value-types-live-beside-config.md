> **Final Cutover note:** This ADR records the historical Swift module split. In the final repository, these values live in the pure Rust `spool-domain` crate; the Swift `SpoolOS`, `SpoolSettings`, and `SpoolCore` targets are deleted.

# 几何值类型留在配置模块，能力层用具名别名转发

`Point` / `Size` / `Rect` 是 `SpoolOS` 里读数、写入、抓取三个 port 的返回值与参数类型，按"能力层承载系统能力返回的值类型"这条规则它们该住 `SpoolOS`。但它们同时是配置值：`LayoutConfig` 的尺寸阈值（现为 `minContainerSize`；`iconOnlyThreshold` 已由 ADR-0025 删除）与 `LayoutConfig.minContainerSize` 都是 `Size`，而配置模块 `SpoolSettings` 的规定是"纯值类型，零依赖"。

两条规则不能同时满足：几何类型搬进 `SpoolOS`，`SpoolSettings` 就要依赖能力层，违反"零依赖"，并让能力层反过来被配置拖住；几何类型留在 `SpoolSettings`，`SpoolOS` 的返回值类型里就少一族，`SpoolOS` 的依赖表多一条 `SpoolSettings`。重构规格的"模块划分"一节没有解决这个空缺。

决定让几何类型留在 `SpoolSettings`：

1. `Point` / `Size` / `Rect` 定义在 `Sources/SpoolSettings/Geometry.swift`，与 `LayoutConfig` 同模块。
2. `SpoolOS` 不定义自己的几何类型，而是用三个具名 `typealias` 转发（`GeometryAliases.swift`），因此 `LayoutConfig` 里那一族值与 port 的签名在类型上是同一个类型，跨模块不需要转换。
3. `SpoolOS` 的依赖里有 `SpoolSettings` —— 这是单向的（配置值不依赖能力），但确实是一条额外边，写在这里是为了让它被看见而不是隐在 `Package.swift` 里。

## 命名

用具名 `typealias` 而不是 `@_exported import`：别名是一行可见的耦合声明，重导出会让所有 `import SpoolOS` 的文件静默获得 `SpoolSettings`，把依赖面再遮一层。

## 考虑过的方案

- **整族搬进 `SpoolOS`**：被否决。`SpoolSettings` 就得依赖能力层，"纯值类型，零依赖"作废；而能力层被配置模块拖住，与"配置迁出能力层"这一整轮重构的动机相反。
- **只搬 `Size`（配置唯一用到的那一个）**：被否决。同一族几何类型分居两个模块，`Rect` 的宽高来自 `Size`、`Point` 与 `Rect` 一起出现在 port 签名里，拆开只会把"哪个是哪个模块的"变成每次读代码都要查的事。
- **让 `LayoutConfig` 不用 `Size`**（塞两个 `Double` 字段，或定义一个配置专用的尺寸类型）：被否决。要同时改 `LuaConfigFile` 的读取、`TilingEvaluator` 的三态判定、`FloatingGeometryCommands`，以及一批断言这些阈值的既有测试；换来的是把"同一个概念两个名字"固化进代码。

## 后果

- `SpoolOS` 的依赖表里有 `SpoolSettings`；任何拆模块的动作都要先看一眼这条边。
- `Geometry.swift` 的注释只能承诺"类型定义在 `SpoolSettings`"，不能承诺"以后迁到 `SpoolOS`" —— 只要 `LayoutConfig` 还在用 `Size`，那个承诺就兑现不了。
- 将来真要迁走，前提是先解决 `LayoutConfig` 对 `Size` 的用法（换成上面被否决的第三个方案，或给配置模块一条允许依赖能力层的例外并接受它）。
