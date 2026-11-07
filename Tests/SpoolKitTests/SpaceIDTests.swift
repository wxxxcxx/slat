import Testing
import Foundation
@testable import SpoolKit

/// Tests for the strongly-typed `SpaceID` identifier.
///
/// Traceability: Task "新增 `SpaceID` 强类型"
/// Verifies type safety, integer literal initialization, equality, hashing,
/// single-value Codable round-tripping, description output, and type-isolation
/// from `WindowID` to prevent accidental type erasure or confusion.
@Suite("SpaceID Tests")
struct SpaceIDTests {

    /// 1. 从整数构造：`let id: SpaceID = 368`，断言 `rawValue == 368`
    @Test("Integer literal construction sets rawValue")
    func testIntegerLiteralConstruction() {
        let id: SpaceID = 368
        #expect(id.rawValue == 368)

        let explicitInit = SpaceID(368)
        #expect(explicitInit.rawValue == 368)

        let rawValueInit = SpaceID(rawValue: 368)
        #expect(rawValueInit.rawValue == 368)
    }

    /// 2. 相等性：两个 `SpaceID(rawValue: 368)` 相等，`368` 与 `369` 不等
    @Test("Equality and inequality comparisons")
    func testEquality() {
        let a = SpaceID(rawValue: 368)
        let b = SpaceID(rawValue: 368)
        let c: SpaceID = 369

        #expect(a == b)
        #expect(a != c)
    }

    /// 3. 可哈希：放进 `Set<SpaceID>` 和 `[SpaceID: String]` 字典能正常用
    @Test("Hashable conformance in Set and Dictionary")
    func testHashable() {
        var set: Set<SpaceID> = []
        set.insert(SpaceID(368))
        set.insert(SpaceID(368))
        set.insert(SpaceID(369))

        #expect(set.count == 2)
        #expect(set.contains(SpaceID(368)))
        #expect(set.contains(SpaceID(369)))
        #expect(!set.contains(SpaceID(370)))

        var dict: [SpaceID: String] = [:]
        dict[SpaceID(368)] = "Workspace 1"
        dict[SpaceID(369)] = "Workspace 2"

        #expect(dict[SpaceID(368)] == "Workspace 1")
        #expect(dict[SpaceID(369)] == "Workspace 2")
        #expect(dict[SpaceID(370)] == nil)
    }

    /// 4. Codable 往返：`JSONEncoder` → `JSONDecoder` 后相等，且 JSON 表示是单个数字（不是对象）
    @Test("Codable roundtrip and single number representation")
    func testCodableRoundtrip() throws {
        let original: SpaceID = 368
        let encoder = JSONEncoder()
        let data = try encoder.encode(original)

        let jsonString = try #require(String(data: data, encoding: .utf8))
        #expect(jsonString == "368")
        #expect(!jsonString.contains("{"), "JSON representation must be a single number, not an object")

        let decoder = JSONDecoder()
        let decoded = try decoder.decode(SpaceID.self, from: data)
        #expect(decoded == original)
    }

    /// 5. description：输出是原始数字的字符串
    @Test("CustomStringConvertible description returns raw number string")
    func testDescription() {
        let id: SpaceID = 368
        #expect(id.description == "368")
        #expect(id.description == "\(id.rawValue)")
        #expect(String(describing: id) == "368")
    }

    /// 6. 和 `WindowID` 不互相污染：`Set<AnyHashable>` 里放一个 `SpaceID(1)` 和一个 `WindowID(1)`，两者不相等（证明类型没被擦除）
    @Test("SpaceID and WindowID do not cross-contaminate in AnyHashable")
    func testTypeIsolationFromWindowID() {
        let spaceID = SpaceID(1)
        let windowID = WindowID(1)

        #expect(AnyHashable(spaceID) != AnyHashable(windowID))

        let mixedSet: Set<AnyHashable> = [AnyHashable(spaceID), AnyHashable(windowID)]
        #expect(mixedSet.count == 2)
        #expect(mixedSet.contains(AnyHashable(spaceID)))
        #expect(mixedSet.contains(AnyHashable(windowID)))
    }
}
