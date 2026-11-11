import Foundation
import CoreGraphics

// 几何值类型住在 `SpoolSettings`，不是临时安排：`LayoutConfig` 的
// `iconOnlyThreshold` / `minContainerSize` 是 `Size`，而配置模块不许依赖能力层，
// 所以它们必须同行。`SpoolOS` 用三个具名 `typealias` 转发（`GeometryAliases.swift`），
// 因此 port 签名里看到的 `Size` 就是配置里写的那个 `Size`。
// 为什么不整族搬进能力层、为什么不拆开：见 `docs/adr/0009-geometry-value-types-live-beside-config.md`。
//
// `import CoreGraphics` 只用于 `CGPoint` / `CGSize` / `CGRect` 的桥接：零 **模块**
// 依赖不等于零框架依赖，与 `KeyChord.swift` 保留 Carbon 是同一条理由。

/// A 2D point representation decoupled from platform-native graphics types.
public struct Point: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    public var x: Double
    public var y: Double

    public init(x: Double, y: Double) {
        self.x = x
        self.y = y
    }

    public init(_ x: Double, _ y: Double) {
        self.x = x
        self.y = y
    }

    public static let zero = Point(x: 0, y: 0)

    public var description: String {
        "Point(x: \(x), y: \(y))"
    }

    // MARK: - Native Bridge
    public init(_ cgPoint: CGPoint) {
        self.x = Double(cgPoint.x)
        self.y = Double(cgPoint.y)
    }

    public var cgPoint: CGPoint {
        CGPoint(x: x, y: y)
    }
}

/// A 2D size representation decoupled from platform-native graphics types.
public struct Size: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    public var width: Double
    public var height: Double

    public init(width: Double, height: Double) {
        self.width = max(0, width)
        self.height = max(0, height)
    }

    public init(_ width: Double, _ height: Double) {
        self.width = max(0, width)
        self.height = max(0, height)
    }

    public static let zero = Size(width: 0, height: 0)

    public var description: String {
        "Size(\(width)x\(height))"
    }

    // MARK: - Native Bridge
    public init(_ cgSize: CGSize) {
        self.width = Double(max(0, cgSize.width))
        self.height = Double(max(0, cgSize.height))
    }

    public var cgSize: CGSize {
        CGSize(width: width, height: height)
    }
}

/// A 2D bounding rectangle decoupled from platform-native graphics types.
public struct Rect: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    public var origin: Point
    public var size: Size

    public init(origin: Point, size: Size) {
        self.origin = origin
        self.size = size
    }

    public init(x: Double, y: Double, width: Double, height: Double) {
        self.origin = Point(x: x, y: y)
        self.size = Size(width: width, height: height)
    }

    public static let zero = Rect(origin: .zero, size: .zero)

    public var x: Double {
        get { origin.x }
        set { origin.x = newValue }
    }

    public var y: Double {
        get { origin.y }
        set { origin.y = newValue }
    }

    public var width: Double {
        get { size.width }
        set { size.width = newValue }
    }

    public var height: Double {
        get { size.height }
        set { size.height = newValue }
    }

    public var minX: Double { origin.x }
    public var minY: Double { origin.y }
    public var midX: Double { origin.x + size.width / 2.0 }
    public var midY: Double { origin.y + size.height / 2.0 }
    public var maxX: Double { origin.x + size.width }
    public var maxY: Double { origin.y + size.height }

    public func contains(_ point: Point) -> Bool {
        point.x >= minX && point.x <= maxX && point.y >= minY && point.y <= maxY
    }

    public func intersects(_ other: Rect) -> Bool {
        minX < other.maxX && maxX > other.minX && minY < other.maxY && maxY > other.minY
    }

    public var description: String {
        "Rect(x: \(origin.x), y: \(origin.y), w: \(size.width), h: \(size.height))"
    }

    // MARK: - Native Bridge
    public init(_ cgRect: CGRect) {
        self.origin = Point(cgRect.origin)
        self.size = Size(cgRect.size)
    }

    public var cgRect: CGRect {
        CGRect(origin: origin.cgPoint, size: size.cgSize)
    }
}
