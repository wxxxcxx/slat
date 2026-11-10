import SpoolSettings

// 几何值类型现在住在 `SpoolSettings`（理由见 `SpoolSettings/Geometry.swift` 文件头）。
// 这里保留同名别名，让 `import SpoolKit` 的文件照旧拿到几何类型。
// 用具名声明而不是重导出：别名是一行可见的耦合声明，而重导出会让所有
// `import SpoolKit` 的文件静默获得 `SpoolSettings`，把依赖面再遮一层。

/// 原名保留的别名，指向 `SpoolSettings` 的同名类型。
public typealias Size = SpoolSettings.Size
/// 原名保留的别名，指向 `SpoolSettings` 的同名类型。
public typealias Point = SpoolSettings.Point
/// 原名保留的别名，指向 `SpoolSettings` 的同名类型。
public typealias Rect = SpoolSettings.Rect
