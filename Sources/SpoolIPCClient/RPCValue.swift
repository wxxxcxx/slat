import Foundation

/// 本地通信载荷：可以表达嵌套结构的 JSON 值。
///
/// 六种取值与 JSON 原生形状一一对应。引入它的理由：响应里已经在传数字（受管窗口数）
/// 与布尔（是否启用），原先只能靠字符串硬转，命令行那边用 `== "true"` 判断；嵌套结构
/// （容器树）根本没有形状可以表达。
///
/// 简单响应仍然只写一层字符串：用 `.flat(["key": "value"])` 构造，用 `subscript` 与
/// `stringValue` 取值，与旧的 `[String: String]` 用法等价。
public enum RPCValue: Codable, Equatable, Sendable {
    case null
    case bool(Bool)
    case number(Double)
    case string(String)
    case array([RPCValue])
    case object([String: RPCValue])

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() {
            self = .null
        } else if let bool = try? container.decode(Bool.self) {
            // 顺序要紧：JSONDecoder 会把 `true` 也能解码成数字，先试布尔才不会把
            // 布尔读成 1/0。
            self = .bool(bool)
        } else if let number = try? container.decode(Double.self) {
            self = .number(number)
        } else if let string = try? container.decode(String.self) {
            self = .string(string)
        } else if let array = try? container.decode([RPCValue].self) {
            self = .array(array)
        } else if let object = try? container.decode([String: RPCValue].self) {
            self = .object(object)
        } else {
            throw DecodingError.dataCorruptedError(
                in: container,
                debugDescription: "无法解码为 JSON 值的任何一种形状"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .null:
            try container.encodeNil()
        case .bool(let value):
            try container.encode(value)
        case .number(let value):
            try container.encode(value)
        case .string(let value):
            try container.encode(value)
        case .array(let value):
            try container.encode(value)
        case .object(let value):
            try container.encode(value)
        }
    }
}

/// 字符串字面量写成 `.string`。
///
/// 存在的理由只有一个：`data?["reply"] == "pong"` 这类既有断言在载荷类型从
/// `[String: String]` 换成 JSON 值之后仍要原样读得通，否则每个取值点都得加
/// `.stringValue`，把"这个字段是字符串"这件事重复写一遍。
extension RPCValue: ExpressibleByStringLiteral {
    public init(stringLiteral value: String) {
        self = .string(value)
    }
}


public extension RPCValue {
    /// 扁平字典。保留它的理由：大多数响应本来就只有一层字符串。
    static func flat(_ pairs: [String: String]) -> RPCValue {
        .object(pairs.mapValues { .string($0) })
    }

    /// 从 `.object` 里取一个成员；其它形状返回 `nil`。
    subscript(_ key: String) -> RPCValue? {
        guard case .object(let pairs) = self else { return nil }
        return pairs[key]
    }

    /// 只有 `.string` 才返回字符串，不把布尔或数字转换成字符串。
    var stringValue: String? {
        guard case .string(let value) = self else { return nil }
        return value
    }

    /// 只有 `.bool` 才返回布尔。
    var boolValue: Bool? {
        guard case .bool(let value) = self else { return nil }
        return value
    }

    /// 只有 `.number` 才返回数字。
    var doubleValue: Double? {
        guard case .number(let value) = self else { return nil }
        return value
    }
}
