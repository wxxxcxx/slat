import Testing
import Foundation
import CoreGraphics
import ApplicationServices
import ColorSync
@testable import SpoolOS

/// The public value contracts produced by the system capability layer.
///
/// These tests stay above the WindowServer and Accessibility adapters: they pin the
/// identifiers, model conversion and explicit failures callers use to reason about system facts.
@Suite("SpoolOS model contracts")
struct SpoolOSModelContractTests {

    // MARK: - Display and Space models

    @Test("DisplayID remains a raw string across measured, empty and encoded forms")
    func displayIDStringContract() throws {
        let measured = "37D8832A-2D66-02CA-B9F7-8F30A301B230"
        let displayID = DisplayID(measured)

        #expect(displayID.rawValue == measured)
        #expect(displayID.description == measured)

        let data = try JSONEncoder().encode(displayID)
        #expect(String(data: data, encoding: .utf8) == "\"\(measured)\"")
        #expect(try JSONDecoder().decode(DisplayID.self, from: data) == displayID)

        let empty = DisplayID("")
        #expect(empty.rawValue == "")
        #expect(empty.description == "")
        #expect(try JSONDecoder().decode(DisplayID.self, from: JSONEncoder().encode(empty)) == empty)
        #expect(empty != displayID)
    }

    @Test("DisplayID keeps value semantics in sets and dictionaries")
    func displayIDHashableContract() {
        let main = DisplayID("main")
        let sameMain = DisplayID(rawValue: "main")
        let secondary = DisplayID("secondary")

        #expect(Set([main, sameMain, secondary]).count == 2)
        #expect([main: "main", secondary: "secondary"][sameMain] == "main")
    }

    @Test("DisplayInfo round-trips display, frame and Space facts")
    func displayInfoCodableContract() throws {
        let display = DisplayInfo(
            id: DisplayID("main"),
            frame: Rect(x: 0, y: 0, width: 1728, height: 1117),
            visibleFrame: Rect(x: 0, y: 25, width: 1728, height: 1050),
            menuBarHeight: 25,
            spaces: [SpaceID(1), SpaceID(2)],
            currentSpace: SpaceID(2),
            name: "Built-in Display",
            isActive: true
        )

        let decoded = try JSONDecoder().decode(
            DisplayInfo.self,
            from: JSONEncoder().encode(display)
        )

        #expect(decoded == display)
        #expect(decoded.spaces == [SpaceID(1), SpaceID(2)])
        #expect(decoded.currentSpace == SpaceID(2))
    }

    @Test("SpaceType maps only the measured values and preserves their raw values")
    func spaceTypeKnownValues() {
        #expect(SpaceType(rawValue: 0) == .userDesktop)
        #expect(SpaceType(rawValue: 4) == .fullscreenApp)
        #expect(SpaceType.userDesktop.rawValue == 0)
        #expect(SpaceType.fullscreenApp.rawValue == 4)
    }

    @Test("SpaceType preserves every unmeasured value through other(Int)")
    func spaceTypeUnknownFallback() {
        for value in [2, 5, 6, 999] {
            let spaceType = SpaceType(rawValue: value)
            guard case let .other(preserved) = spaceType else {
                Issue.record("SpaceType(rawValue: \(value)) must be .other, got \(spaceType)")
                continue
            }
            #expect(preserved == value)
            #expect(spaceType.rawValue == value)
        }
    }

    @Test("SpaceType Codable round-trips known and unknown values")
    func spaceTypeCodableContract() throws {
        let values: [SpaceType] = [.userDesktop, .fullscreenApp, .other(2), .other(5), .other(999)]

        for original in values {
            let decoded = try JSONDecoder().decode(
                SpaceType.self,
                from: JSONEncoder().encode(original)
            )
            #expect(decoded == original)
            #expect(decoded.rawValue == original.rawValue)
        }
    }

    @Test("SpaceType descriptions distinguish measured and unmeasured values")
    func spaceTypeDescriptionContract() {
        #expect(SpaceType.userDesktop.description == "userDesktop")
        #expect(SpaceType.fullscreenApp.description == "fullscreenApp")
        #expect(SpaceType.other(0).description == "other(0)")
        #expect(SpaceType.other(0).description != SpaceType.userDesktop.description)
    }

    @Test("DisplayBridge maps a CGDirectDisplayID to DisplayID and back")
    func displayBridgeRoundtrip() throws {
        let mainDisplay = CGMainDisplayID()
        try #require(mainDisplay != 0, "No graphics display available in this environment")

        let displayID = try #require(DisplayBridge.displayID(forDisplay: mainDisplay))
        #expect(!displayID.rawValue.isEmpty)
        #expect(displayID.rawValue.count == 36)

        let uuid = try #require(CFUUIDCreateFromString(kCFAllocatorDefault, displayID.rawValue as CFString))
        #expect(CGDisplayGetDisplayIDFromUUID(uuid) == mainDisplay)
    }

    // MARK: - Space and window identifiers

    @Test("SpaceID constructs from an integer and describes its raw value")
    func spaceIDConstructionContract() {
        let literal: SpaceID = 368

        #expect(literal.rawValue == 368)
        #expect(SpaceID(368) == literal)
        #expect(SpaceID(rawValue: 368) == literal)
        #expect(literal.description == "368")
    }

    @Test("SpaceID keeps value semantics in sets and dictionaries")
    func spaceIDHashableContract() {
        let spaces: Set<SpaceID> = [SpaceID(368), SpaceID(368), SpaceID(369)]
        var names: [SpaceID: String] = [:]
        names[SpaceID(368)] = "Workspace 1"
        names[SpaceID(369)] = "Workspace 2"

        #expect(spaces.count == 2)
        #expect(!spaces.contains(SpaceID(370)))
        #expect(names[SpaceID(368)] == "Workspace 1")
        #expect(names[SpaceID(370)] == nil)
    }

    @Test("SpaceID encodes as one JSON number and round-trips")
    func spaceIDCodableContract() throws {
        let data = try JSONEncoder().encode(SpaceID(368))

        #expect(String(data: data, encoding: .utf8) == "368")
        #expect(try JSONDecoder().decode(SpaceID.self, from: data) == SpaceID(368))
    }

    // MARK: - Window facts and explicit adapter failures

    @Test("each WindowLimits bound distinguishes unknown, unbounded, and finite")
    func windowLimitBoundStates() {
        let unknown = WindowLimits()
        #expect(unknown.minWidth == .unknown)
        #expect(unknown.minHeight == .unknown)
        #expect(unknown.maxWidth == .unknown)
        #expect(unknown.maxHeight == .unknown)

        let explicit = WindowLimits.unconstrained
        #expect(explicit.minWidth == .unbounded)
        #expect(explicit.minHeight == .unbounded)
        #expect(explicit.maxWidth == .unbounded)
        #expect(explicit.maxHeight == .unbounded)

        let partial = WindowLimits(
            minWidth: .finite(100),
            minHeight: .finite(82),
            maxWidth: .unknown,
            maxHeight: .unbounded
        )
        #expect(partial.minWidth == .finite(100))
        #expect(partial.minHeight == .finite(82))
        #expect(partial.maxWidth == .unknown)
        #expect(partial.maxHeight == .unbounded)
        #expect(partial.hasUnknownBounds)
    }

    @Test("unknown minimum bounds use the current frame only for layout")
    func unknownMinimumUsesCurrentFrame() {
        let limits = WindowLimits(
            minWidth: .unknown,
            minHeight: .unknown,
            maxWidth: .unbounded,
            maxHeight: .unbounded
        )
        let effective = limits.effectiveForLayout(
            currentFrame: Rect(x: 20, y: 30, width: 100, height: 82)
        )

        #expect(effective.minWidth == .finite(100))
        #expect(effective.minHeight == .finite(82))
        #expect(effective.maxWidth == .unbounded)
        #expect(effective.maxHeight == .unbounded)
        #expect(limits.minWidth == .unknown, "the source snapshot must remain unknown")
    }

    @Test("partial constraints merge field by field without losing known values")
    func windowLimitsMergeKeepsKnownFields() {
        let windowServer = WindowLimits(
            minWidth: .unknown,
            minHeight: .finite(82),
            maxWidth: .unknown,
            maxHeight: .unbounded
        )
        let accessibility = WindowLimits(
            minWidth: .finite(100),
            minHeight: .unknown,
            maxWidth: .finite(1200),
            maxHeight: .unknown
        )

        #expect(windowServer.merged(with: accessibility) == WindowLimits(
            minWidth: .finite(100),
            minHeight: .finite(82),
            maxWidth: .finite(1200),
            maxHeight: .unbounded
        ))
    }

    @Test("WindowLimits clamps each axis independently")
    func windowLimitsClampContract() {
        #expect(WindowLimits().clamp(Size(width: 500, height: 400)) == Size(width: 500, height: 400))

        let limits = WindowLimits(minWidth: 200, minHeight: 100, maxWidth: 800, maxHeight: 600)
        #expect(limits.clamp(Size(width: 100, height: 900)) == Size(width: 200, height: 600))
        #expect(limits.clamp(Size(width: 500, height: 400)) == Size(width: 500, height: 400))
        #expect(limits.clamp(Size(width: 1200, height: 50)) == Size(width: 800, height: 100))
    }

    @Test("Window keeps the WindowServer facts and CG bounds returned by the adapter")
    func windowFactContract() {
        let snapshot = Window.Snapshot(alpha: 0.95, sharingState: 1, rawLayer: 0)
        let window = Window(
            id: WindowID(123),
            pid: ProcessID(456),
            appName: "SampleApp",
            layer: .normal,
            isOnScreen: true,
            snapshot: snapshot,
            cgBounds: Rect(x: 10, y: 20, width: 800, height: 600)
        )

        #expect(window.id == WindowID(123))
        #expect(window.pid == ProcessID(456))
        #expect(window.appName == "SampleApp")
        #expect(window.layer == .normal)
        #expect(window.isOnScreen)
        #expect(window.snapshot == snapshot)
        #expect(window.cgBounds == Rect(x: 10, y: 20, width: 800, height: 600))
    }

    @Test("SpoolError preserves the AX failure mode and attribute")
    func accessibilityFailureContract() {
        let readFailure = SpoolError.from(axError: .invalidUIElement)
        guard case let .axError(code, message) = readFailure else {
            Issue.record("expected .axError, got \(readFailure)")
            return
        }
        #expect(code == AXError.invalidUIElement.rawValue)
        #expect(message == "Invalid UI element")

        let writeFailure = SpoolError.from(axError: .cannotComplete, attribute: "AXSize")
        guard case let .cannotSetAttribute(attribute, code) = writeFailure else {
            Issue.record("expected .cannotSetAttribute, got \(writeFailure)")
            return
        }
        #expect(attribute == "AXSize")
        #expect(code == AXError.cannotComplete.rawValue)
    }

    @Test("the capture adapter rejects a missing window with a typed reason")
    func captureFailureContract() {
        do {
            _ = try SystemCapture().capture(windowID: WindowID(99_999_999))
            Issue.record("capturing a missing window must throw")
        } catch let failure as CaptureFailure {
            switch failure {
            case .permissionDenied:
                break
            case let .unavailable(reason):
                #expect(!reason.isEmpty)
            }
        } catch {
            Issue.record("expected CaptureFailure, got \(error)")
        }

        #expect(CaptureFailure.permissionDenied != CaptureFailure.unavailable("window disappeared"))
    }
}
