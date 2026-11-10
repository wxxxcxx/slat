import Testing
import Foundation
import CoreGraphics
import ColorSync
@testable import SpoolKit

/// Tests for the `DisplayID` identifier, the `SpaceType` space-kind enum, and the
/// CoreGraphics display bridge.
///
/// Traceability: `.scratch/cross-display-migration/spec.md` §5.1–§5.2. The measured shapes covered here come
/// from a real probe of `SLSCopyManagedDisplaySpaces` on this machine: each display has 3
/// keys (`Display Identifier` as a `CFString`, `Current Space`, `Spaces`), the top-level
/// `Spaces` array held exactly two entries with `type` 0 and 4, and `Display Identifier`
/// mapped onto `CGDirectDisplayID` through the public ColorSync API.
///
/// Deliberately not covered as facts: multi-display ordering, whether a secondary display's
/// default space also has an empty `uuid`, which display `SLSGetActiveSpace` reports with
/// several displays, and any `type` value other than 0 and 4 (those must degrade to
/// `.other`, never crash).
@Suite("Display Type Tests")
struct DisplayTypeTests {

    // MARK: - DisplayID

    /// 1. Codable 形态必须是裸字符串，而不是对象。断言 JSON 文本本身，因为往返相等
    /// 无法区分「裸字符串」与「对象」两种编码形态。
    @Test("DisplayID encodes as a bare JSON string, not an object")
    func testDisplayIDCodableIsBareString() throws {
        let original = DisplayID("abc")
        let data = try JSONEncoder().encode(original)

        let jsonString = try #require(String(data: data, encoding: .utf8))
        #expect(jsonString == "\"abc\"")
        #expect(!jsonString.contains("{"), "JSON representation must be a bare string, not an object")

        let decoded = try JSONDecoder().decode(DisplayID.self, from: data)
        #expect(decoded == original)
        #expect(decoded.rawValue == "abc")
    }

    /// 2. 相等与哈希：同 rawValue 相等且哈希相同；不同 rawValue 不相等。
    @Test("DisplayID equality and hashing")
    func testDisplayIDEqualityAndHashing() {
        let mainDisplayID = DisplayID("37D8832A-2D66-02CA-B9F7-8F30A301B230")
        let sameMainDisplayID = DisplayID(rawValue: "37D8832A-2D66-02CA-B9F7-8F30A301B230")
        let secondaryDisplayID = DisplayID("1144E751-50A9-456A-A165-FD349E0CA70C")

        #expect(mainDisplayID == sameMainDisplayID)
        #expect(mainDisplayID.hashValue == sameMainDisplayID.hashValue)
        #expect(mainDisplayID != secondaryDisplayID)
        #expect(mainDisplayID.hashValue != secondaryDisplayID.hashValue)

        let set: Set<DisplayID> = [mainDisplayID, sameMainDisplayID, secondaryDisplayID]
        #expect(set.count == 2)
        #expect(set.contains(mainDisplayID))

        var dict: [DisplayID: String] = [:]
        dict[mainDisplayID] = "main"
        dict[secondaryDisplayID] = "secondary"
        #expect(dict[DisplayID("37D8832A-2D66-02CA-B9F7-8F30A301B230")] == "main")
        #expect(dict.count == 2)
    }

    /// 3. 接受本机实测的真实形态（大写 UUID 字符串），并可幂等往返。
    @Test("DisplayID accepts the measured UUID string form")
    func testDisplayIDAcceptsMeasuredValue() throws {
        let measured = "37D8832A-2D66-02CA-B9F7-8F30A301B230"
        let displayID = DisplayID(measured)
        #expect(displayID.rawValue == measured)
        #expect(displayID.description == measured)

        let data = try JSONEncoder().encode(displayID)
        let decoded = try JSONDecoder().decode(DisplayID.self, from: data)
        #expect(decoded == displayID)
        #expect(decoded.rawValue == measured)
    }

    /// 4. 空字符串不得崩溃。虽然未实测 `Display Identifier` 是否可能为空，但领域模型
    /// 必须能表示它，而不是在解码/构造时崩溃。
    @Test("DisplayID accepts the empty string")
    func testDisplayIDAcceptsEmptyString() throws {
        let empty = DisplayID("")
        #expect(empty.rawValue == "")
        #expect(empty.description == "")
        #expect(empty == DisplayID(rawValue: ""))

        let data = try JSONEncoder().encode(empty)
        let jsonString = try #require(String(data: data, encoding: .utf8))
        #expect(jsonString == "\"\"")
        let decoded = try JSONDecoder().decode(DisplayID.self, from: data)
        #expect(decoded == empty)
    }

    // MARK: - SpaceType

    /// 5. 已知值映射：0 → userDesktop，4 → fullscreenApp（两者均为本机实测）。
    @Test("SpaceType maps the two measured values")
    func testSpaceTypeKnownValues() {
        #expect(SpaceType(rawValue: 0) == .userDesktop)
        #expect(SpaceType(rawValue: 4) == .fullscreenApp)
        #expect(SpaceType.userDesktop.rawValue == 0)
        #expect(SpaceType.fullscreenApp.rawValue == 4)
    }

    /// 6. 未知兜底（重点）：2/5/6/999 全部落进 `.other`，且原始值原样保留，
    /// 不崩溃、不被误判为已知值。
    @Test("SpaceType sends unmeasured values to other(Int)")
    func testSpaceTypeUnknownFallback() {
        for value in [2, 5, 6, 999] {
            let spaceType = SpaceType(rawValue: value)
            guard case let .other(preserved) = spaceType else {
                Issue.record("SpaceType(rawValue: \(value)) must be .other, got \(spaceType)")
                continue
            }
            #expect(preserved == value)
            #expect(spaceType.rawValue == value)
            #expect(spaceType != SpaceType.userDesktop)
            #expect(spaceType != SpaceType.fullscreenApp)
        }
    }

    /// 7. `rawValue` 往返对已知值和未知值都成立。
    @Test("SpaceType rawValue round-trips for known and unknown values")
    func testSpaceTypeRawValueRoundtrip() {
        for value in [0, 4, 2, 5, 6, 999] {
            #expect(SpaceType(rawValue: value).rawValue == value)
        }
        #expect(SpaceType.other(2).rawValue == 2)
        #expect(SpaceType.other(0).rawValue == 0)
    }

    /// 8. Codable 往返：已知值与未知值都能编码再解码回等价对象。
    @Test("SpaceType Codable roundtrip for known and unknown values")
    func testSpaceTypeCodableRoundtrip() throws {
        let values: [SpaceType] = [.userDesktop, .fullscreenApp, .other(2), .other(5), .other(6), .other(999)]

        for original in values {
            let data = try JSONEncoder().encode(original)
            let decoded = try JSONDecoder().decode(SpaceType.self, from: data)
            #expect(decoded == original)
            #expect(decoded.rawValue == original.rawValue)
            #expect(decoded.description == original.description)
        }
    }

    /// 9. description 区分已知与未知：已知值不返回纯数字，`other(0)` 与 `userDesktop`
    /// 的文本必须不同，否则日志无法分辨「已知的 0」与「未知的 0」。
    @Test("SpaceType description distinguishes known from unknown values")
    func testSpaceTypeDescription() {
        let desktopText = SpaceType.userDesktop.description
        let unknownZeroText = SpaceType.other(0).description

        #expect(desktopText != "0")
        #expect(SpaceType.fullscreenApp.description != "4")
        #expect(desktopText == "userDesktop")
        #expect(SpaceType.fullscreenApp.description == "fullscreenApp")
        #expect(unknownZeroText == "other(0)")
        #expect(unknownZeroText != desktopText)
        #expect(SpaceType.other(999).description == "other(999)")
        #expect(String(describing: SpaceType.userDesktop) == "userDesktop")
    }

    // MARK: - Bridge

    /// 10. 桥接方法返回 `DisplayID`：本机主显示器必须能转出一个非空 `DisplayID`。
    ///
    /// 条件：这条测试需要 CoreGraphics 能枚举显示器的图形环境。在无图形会话的环境里
    /// `CGMainDisplayID()` 可能返回 0，此时 `CGDisplayCreateUUIDFromDisplayID` 返回 nil，
    /// 测试显式跳过而不是失败 —— 跳过原因就是「没有可枚举的显示器」。
    @Test("DisplayBridge maps the main display to a non-empty DisplayID")
    func testBridgeMapsMainDisplay() throws {
        let mainDisplay = CGMainDisplayID()
        try #require(mainDisplay != 0, "No graphics display available in this environment; CGMainDisplayID() returned 0")

        let displayID = try #require(
            DisplayBridge.displayID(forDisplay: mainDisplay),
            "CGDisplayCreateUUIDFromDisplayID returned no UUID for the main display"
        )

        #expect(!displayID.rawValue.isEmpty)
        #expect(displayID.rawValue.count == 36, "Measured display identifier is a 36-character UUID string")
        #expect(displayID == DisplayID(displayID.rawValue))
    }

    /// 10b. 桥接方法的输出必须与本机实测的 `Display Identifier` 同源：把桥接结果再交给
    /// 公开的 `CGDisplayGetDisplayIDFromUUID` 应能转回同一个 `CGDirectDisplayID`。
    /// 这验证的是桥接方向正确，不依赖 SkyLight。
    @Test("DisplayBridge output converts back to the same CGDirectDisplayID")
    func testBridgeRoundtripsThroughPublicAPI() throws {
        let mainDisplay = CGMainDisplayID()
        try #require(
            mainDisplay != 0,
            "No graphics display available in this environment; CGMainDisplayID() returned 0"
        )

        let displayID = try #require(DisplayBridge.displayID(forDisplay: mainDisplay))
        let uuid = try #require(CFUUIDCreateFromString(kCFAllocatorDefault, displayID.rawValue as CFString))
        let roundtripped = CGDisplayGetDisplayIDFromUUID(uuid)
        #expect(roundtripped == mainDisplay)
    }
}
