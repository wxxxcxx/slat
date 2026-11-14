import Testing
import Foundation
@testable import SpoolOS

@Suite("Window write readback")
struct WindowWriteReadbackTests {

    private let windowID: WindowID = 7_100_001
    private let target = Rect(x: 120, y: 80, width: 800, height: 600)

    @Test("a converged WindowServer frame skips the AX readback")
    func privateConvergenceSkipsAX() {
        let access = makeAccess([
            WindowServerFrame(windowID: windowID, frame: target)
        ])
        var axReads = 0

        let agrees = WindowWriteReadback.agrees(
            windowID: windowID,
            target: target,
            access: access
        ) {
            axReads += 1
            return false
        }

        #expect(agrees)
        #expect(axReads == 0)
    }

    @Test("a missing private frame falls back to AX readback")
    func missingPrivateFrameFallsBackToAX() {
        let access = makeAccess([nil])
        var axReads = 0

        let agrees = WindowWriteReadback.agrees(
            windowID: windowID,
            target: target,
            access: access
        ) {
            axReads += 1
            return true
        }

        #expect(agrees)
        #expect(axReads == 1)
    }

    @Test("unavailable, malformed and stale private frames all fall back to AX")
    func invalidPrivateFramesFallBackToAX() {
        let cases: [[WindowServerFrame?]] = [
            [],
            [WindowServerFrame(windowID: 7_100_099, frame: target)],
            [WindowServerFrame(windowID: windowID, frame: Rect(x: .nan, y: 80, width: 800, height: 600))],
            [WindowServerFrame(windowID: windowID, frame: Rect(x: 10, y: 20, width: 300, height: 200))]
        ]

        for result in cases {
            let access = makeAccess(result)
            var axReads = 0
            let agrees = WindowWriteReadback.agrees(
                windowID: windowID,
                target: target,
                access: access
            ) {
                axReads += 1
                return true
            }
            #expect(agrees)
            #expect(axReads == 1)
        }
    }

    @Test("a private frame must use the existing origin and size tolerance")
    func privateFrameUsesExistingTolerance() {
        let within = WindowServerFrame(
            windowID: windowID,
            frame: Rect(x: target.x + 1, y: target.y - 1, width: target.width + 2, height: target.height - 2)
        )
        let outside = WindowServerFrame(
            windowID: windowID,
            frame: Rect(x: target.x + 1.01, y: target.y, width: target.width, height: target.height)
        )

        var withinAXReads = 0
        #expect(WindowWriteReadback.agrees(
            windowID: windowID,
            target: target,
            access: makeAccess([within])
        ) {
            withinAXReads += 1
            return false
        })
        #expect(withinAXReads == 0)

        var outsideAXReads = 0
        #expect(WindowWriteReadback.agrees(
            windowID: windowID,
            target: target,
            access: makeAccess([outside])
        ) {
            outsideAXReads += 1
            return true
        })
        #expect(outsideAXReads == 1)
    }

    private func makeAccess(_ results: [WindowServerFrame?]) -> WindowServerAccess {
        WindowServerAccess(
            backend: ReadbackBackend(results: results),
            diagnostics: NoopDiagnostics()
        )
    }
}

private final class ReadbackBackend: WindowServerBackend, @unchecked Sendable {
    private let lock = NSLock()
    private var results: [WindowServerFrame?]

    init(results: [WindowServerFrame?]) {
        self.results = results
    }

    var isAvailable: Bool { !results.isEmpty || results.contains(nil) }
    var supportsBatchFrames: Bool { false }

    func readFrame(for windowID: WindowID) -> WindowServerFrame? {
        lock.lock()
        defer { lock.unlock() }
        guard !results.isEmpty else { return nil }
        return results.removeFirst()
    }

    func readFrames(for windowIDs: [WindowID]) -> [WindowServerFrame] { [] }
}
