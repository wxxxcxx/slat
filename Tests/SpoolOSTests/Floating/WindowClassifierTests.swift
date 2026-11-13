import Testing
import Foundation
import SpoolOS
@testable import SpoolCore

@Suite("WindowClassifier local and size-probe rules")
struct WindowClassifierTests {

    private func facts(
        layer: WindowLayer = .normal,
        onScreen: Bool = true,
        subrole: String?
    ) -> WindowFacts {
        WindowFacts(layer: layer, isOnScreen: onScreen, subrole: subrole)
    }

    @Test("only normal-layer windows reach subrole classification")
    func normalLayerGate() {
        let ignoredLayers: [WindowLayer] = [
            .desktop,
            .mainMenu,
            .dock,
            .floating,
            .other(42),
        ]

        for layer in ignoredLayers {
            #expect(WindowClassifier.localClassify(
                facts(layer: layer, subrole: "AXStandardWindow")
            ) == .ignored)
        }
        #expect(WindowClassifier.localClassify(facts(subrole: nil)) == nil)
    }

    @Test("off-screen windows are ignored regardless of subrole")
    func onScreenGate() {
        for subrole in ["AXStandardWindow", "AXDialog", nil] {
            #expect(WindowClassifier.localClassify(
                facts(onScreen: false, subrole: subrole)
            ) == .ignored)
        }
    }

    @Test("locally settled subroles are floating and need no size probe")
    func localFloatingRules() {
        let floatingSubroles = [
            "AXDialog",
            "AXSystemDialog",
            "AXUnknown",
            "AXSheet",
            "AXFloatingWindow",
            "AXSystemFloatingWindow",
        ]

        for subrole in floatingSubroles {
            let facts = facts(subrole: subrole)
            #expect(WindowClassifier.localClassify(facts) == .floating)
            #expect(!WindowClassifier.needsSizeProbe(facts))
        }
    }

    @Test("standard and unidentified subroles remain unresolved until the size probe")
    func unresolvedSubrolesNeedSizeProbe() {
        for subrole in ["AXStandardWindow", nil, ""] {
            let facts = facts(subrole: subrole)
            #expect(WindowClassifier.localClassify(facts) == nil)
            #expect(WindowClassifier.needsSizeProbe(facts))
        }
    }

    @Test("a standard window becomes tiled only when it accepts a size write")
    func standardWindowSizeProbe() {
        #expect(WindowClassifier.resolve(
            facts(subrole: "AXStandardWindow"),
            sizeIsSettable: true
        ) == .tiled)
        #expect(WindowClassifier.resolve(
            facts(subrole: "AXStandardWindow"),
            sizeIsSettable: false
        ) == .floating)
    }

    @Test("the size probe never tiles unidentified windows or overrides local rules")
    func sizeProbePreservesUnresolvedAndLocalRules() {
        for subrole in [nil, ""] {
            for sizeIsSettable in [true, false] {
                #expect(WindowClassifier.resolve(
                    facts(subrole: subrole),
                    sizeIsSettable: sizeIsSettable
                ) == .floating)
            }
        }

        #expect(WindowClassifier.resolve(
            facts(subrole: "AXDialog"),
            sizeIsSettable: true
        ) == .floating)
        #expect(WindowClassifier.resolve(
            facts(layer: .desktop, subrole: "AXStandardWindow"),
            sizeIsSettable: true
        ) == .ignored)
    }
}
