import Testing
import Foundation
import CoreGraphics
@testable import SpoolOS

@Suite("WindowServer Space and display reads")
struct WindowServerSpaceDisplayTests {

    @Test("batch Space reads preserve empty membership and omit unreadable windows")
    func batchSpacesDistinguishEmptyFromMissing() {
        let first: WindowID = 7_200_001
        let second: WindowID = 7_200_002
        let unreadable: WindowID = 7_200_003
        let backend = MetadataBackend(
            spaces: [
                first: [SpaceID(11)],
                second: []
            ],
            displays: [
                first: DisplayID("A"),
                second: DisplayID("B")
            ]
        )
        let access = WindowServerAccess(backend: backend, diagnostics: NoopDiagnostics())

        let result = access.readSpaces(for: [first, second, unreadable])

        #expect(result == [
            first: [SpaceID(11)],
            second: []
        ])
        #expect(result?[second] != nil)
        #expect(result?[unreadable] == nil)
    }

    @Test("batch display ownership is indexed by WindowID")
    func batchDisplaysAreIndexed() {
        let first: WindowID = 7_200_011
        let second: WindowID = 7_200_012
        let backend = MetadataBackend(
            spaces: [:],
            displays: [
                first: DisplayID("A"),
                second: DisplayID("B")
            ]
        )
        let access = WindowServerAccess(backend: backend, diagnostics: NoopDiagnostics())

        #expect(access.readDisplays(for: [first, second]) == [
            first: DisplayID("A"),
            second: DisplayID("B")
        ])
    }

    @Test("missing private Space/display symbols return nil so callers can fall back")
    func missingMetadataSymbolsAreDistinctFromEmptyMembership() {
        let backend = MetadataBackend(spaces: [:], displays: [:], supportsMetadata: false)
        let access = WindowServerAccess(backend: backend, diagnostics: NoopDiagnostics())

        #expect(access.readSpaces(for: [7_200_021]) == nil)
        #expect(access.readDisplays(for: [7_200_021]) == nil)
    }

    @Test("DesktopReading's batch Space default still supports old doubles")
    func desktopBatchSpacesHaveDefaultFallback() {
        let first: WindowID = 7_200_031
        let second: WindowID = 7_200_032
        let desktop = SpaceOnlyDesktop(spaces: [
            first: [SpaceID(1)],
            second: []
        ])

        #expect(desktop.spaces(ofWindows: [first, second, 7_200_033]) == [
            first: [SpaceID(1)],
            second: [],
            7_200_033: []
        ])
        #expect(desktop.singleReads == [first, second, 7_200_033])
    }

    @Test("point hit testing retains every overlapping window in CG front-to-back order")
    func hitTestingKeepsCompleteOrder() throws {
        let point = Point(x: 15, y: 15)
        let first: [CFString: Any] = [
            kCGWindowNumber: NSNumber(value: 7_200_041),
            kCGWindowBounds: CGRect(x: 0, y: 0, width: 30, height: 30).dictionaryRepresentation
        ]
        let outside: [CFString: Any] = [
            kCGWindowNumber: NSNumber(value: 7_200_042),
            kCGWindowBounds: CGRect(x: 100, y: 100, width: 30, height: 30).dictionaryRepresentation
        ]
        let second: [CFString: Any] = [
            kCGWindowNumber: NSNumber(value: 7_200_043),
            kCGWindowBounds: CGRect(x: 10, y: 10, width: 30, height: 30).dictionaryRepresentation
        ]

        #expect(WindowEnumerator.windowIDs(at: point, from: [first, outside, second]) == [
            WindowID(7_200_041),
            WindowID(7_200_043)
        ])
    }

    @Test("the production hit path does not substitute topmost-only SLSFindWindowAndOwner")
    func productionHitPathKeepsCGOrder() throws {
        let repoRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let source = try String(
            contentsOf: repoRoot.appendingPathComponent("Sources/SpoolOS/OS/SystemDesktop.swift"),
            encoding: .utf8
        )

        #expect(source.contains("WindowEnumerator.windowIDs(at: point)"))
        #expect(!source.contains("SLSFindWindowAndOwner"))
    }
}

private final class MetadataBackend: WindowServerBackend, @unchecked Sendable {
    private let spacesByWindow: [WindowID: [SpaceID]]
    private let displaysByWindow: [WindowID: DisplayID]
    private let supportsMetadata: Bool

    init(
        spaces: [WindowID: [SpaceID]],
        displays: [WindowID: DisplayID],
        supportsMetadata: Bool = true
    ) {
        self.spacesByWindow = spaces
        self.displaysByWindow = displays
        self.supportsMetadata = supportsMetadata
    }

    var isAvailable: Bool { false }
    var supportsBatchFrames: Bool { false }
    var supportsSpaceReads: Bool { supportsMetadata }
    var supportsDisplayReads: Bool { supportsMetadata }

    func readFrame(for windowID: WindowID) -> WindowServerFrame? { nil }
    func readFrames(for windowIDs: [WindowID]) -> [WindowServerFrame] { [] }
    func readSpaces(for windowID: WindowID) -> [SpaceID]? { spacesByWindow[windowID] }
    func readDisplay(for windowID: WindowID) -> DisplayID? { displaysByWindow[windowID] }
}

private final class SpaceOnlyDesktop: DesktopReading, @unchecked Sendable {
    private let spacesByWindow: [WindowID: [SpaceID]]
    private(set) var singleReads: [WindowID] = []

    init(spaces: [WindowID: [SpaceID]]) {
        self.spacesByWindow = spaces
    }

    func windows(filter: WindowFilterOptions, on display: DisplayID?) -> [Window] { [] }
    func window(_ windowID: WindowID) -> LiveWindow? { nil }
    func windowIDs(at point: Point) -> [WindowID] { [] }
    func limits(of windowID: WindowID) -> WindowLimits { WindowLimits() }
    func focusedWindow() -> LiveWindow? { nil }
    func displays() -> [DisplayInfo] { [] }
    func spaces(on display: DisplayID) -> [SpaceID] { [] }
    func currentSpace(on display: DisplayID) -> SpaceID? { nil }
    func menuBarHeight(on display: DisplayID) -> Double? { nil }
    func activeSpace() -> SpaceID { SpaceID(1) }
    func spaces(ofWindow windowID: WindowID) -> [SpaceID] {
        singleReads.append(windowID)
        return spacesByWindow[windowID] ?? []
    }
    func pointerLocation() -> Point { .zero }
    func switchSpace(to space: SpaceID, on display: DisplayID) -> SpaceSwitchOutcome { .unsupported }
}
