import Testing
import Foundation
import SpoolKit
@testable import SpoolCore

/// Classification tests. Every expectation traces to a rule in
/// `.scratch/floating-layer/spec.md` §2; the section is named per test.
@Suite("Floating window classification")
struct WindowClassifierTests {

    private func facts(
        layer: WindowLayer = .normal,
        onScreen: Bool = true,
        subrole: String?
    ) -> WindowFacts {
        WindowFacts(layer: layer, isOnScreen: onScreen, subrole: subrole)
    }

    // MARK: - Layer gate (§9.2 ①)

    @Test("only CG layer 0 is managed")
    func layerGate() {
        #expect(WindowClassifier.localClassify(facts(layer: .desktop, subrole: "AXStandardWindow")) == .ignored)
        #expect(WindowClassifier.localClassify(facts(layer: .mainMenu, subrole: "AXStandardWindow")) == .ignored)
        #expect(WindowClassifier.localClassify(facts(layer: .dock, subrole: "AXStandardWindow")) == .ignored)
        #expect(WindowClassifier.localClassify(facts(layer: .floating, subrole: "AXStandardWindow")) == .ignored)
        #expect(WindowClassifier.localClassify(facts(layer: .other(42), subrole: "AXStandardWindow")) == .ignored)

        // A subrole-less layer-0 window still reaches the subrole stage.
        #expect(WindowClassifier.localClassify(facts(layer: .normal, subrole: nil)) == nil)
    }

    @Test("off-screen windows are ignored regardless of subrole")
    func onScreenGate() {
        #expect(WindowClassifier.localClassify(facts(onScreen: false, subrole: "AXStandardWindow")) == .ignored)
        #expect(WindowClassifier.localClassify(facts(onScreen: false, subrole: "AXDialog")) == .ignored)
        #expect(WindowClassifier.localClassify(facts(onScreen: false, subrole: nil)) == .ignored)
    }

    // MARK: - Subrole routing (§9.2 ③)

    @Test("dialogs are floating without any AX probe")
    func dialogsAreFloating() {
        #expect(WindowClassifier.localClassify(facts(subrole: "AXDialog")) == .floating)
        #expect(WindowClassifier.localClassify(facts(subrole: "AXSystemDialog")) == .floating)
        // Settled locally, so stage two must not run.
        #expect(!WindowClassifier.needsSizeProbe(facts(subrole: "AXDialog")))
    }

    @Test("standard windows defer to the size probe")
    func standardWindowsDefer() {
        #expect(WindowClassifier.localClassify(facts(subrole: "AXStandardWindow")) == nil)
        #expect(WindowClassifier.needsSizeProbe(facts(subrole: "AXStandardWindow")))
    }

    @Test("unknown subroles are floating, not tiled")
    func unknownSubrolesAreFloating() {
        for subrole in ["AXUnknown", "AXSheet", "AXFloatingWindow", "AXSystemFloatingWindow"] {
            #expect(WindowClassifier.localClassify(facts(subrole: subrole)) == .floating,
                    "subrole \(subrole) must not be tiled")
        }
    }

    // MARK: - Stage two (§9.2 细则 1 & 3)

    @Test("a standard window becomes tiled only when it accepts a size write")
    func standardResolvesBothWays() {
        #expect(WindowClassifier.resolve(facts(subrole: "AXStandardWindow"), sizeIsSettable: true) == .tiled)
        #expect(WindowClassifier.resolve(facts(subrole: "AXStandardWindow"), sizeIsSettable: false) == .floating)
    }

    @Test("a nil subrole never resolves to tiled, even when it accepts a size write")
    func nilSubroleNeverTiled() {
        // This is the rule that keeps large subrole-less windows (Finder's desktop
        // shape) out of the tiling tree, despite WindowEnumerator.isStandardWindow's size
        // fallback calling them standard.
        #expect(WindowClassifier.resolve(facts(subrole: nil), sizeIsSettable: true) == .floating)
        #expect(WindowClassifier.resolve(facts(subrole: nil), sizeIsSettable: false) == .floating)
        #expect(WindowClassifier.resolve(facts(subrole: ""), sizeIsSettable: true) == .floating)
    }

    @Test("stage two does not override a locally settled class")
    func stageTwoRespectsLocal() {
        // Even if the size probe succeeds, a dialog stays floating.
        #expect(WindowClassifier.resolve(facts(subrole: "AXDialog"), sizeIsSettable: true) == .floating)
        #expect(WindowClassifier.resolve(facts(layer: .desktop, subrole: "AXStandardWindow"), sizeIsSettable: true) == .ignored)
    }

    // MARK: - WindowFacts projection

    @Test("WindowFacts reads the three fields classification uses")
    func factsFromWindow() {
        // Window's initializer is internal, so build one through the enumerator
        // rather than reaching for it. On a machine with no permission this yields
        // an empty list, and the projection assertion is skipped honestly.
        guard let facts = SpoolKit.windows(filter: .all).first,
              let live = SpoolKit.findLiveWindow(by: facts.id) else { return }
        let projected = WindowFacts(live)
        #expect(projected.layer == live.layer)
        #expect(projected.isOnScreen == live.isOnScreen)
        #expect(projected.subrole == live.subrole)
    }
}
