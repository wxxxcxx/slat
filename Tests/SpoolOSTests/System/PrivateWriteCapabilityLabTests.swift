import Testing
import Foundation
@testable import SpoolOS

@Suite("Private write capability lab")
struct PrivateWriteCapabilityLabTests {

    private let context = CapabilityContext(
        windowID: 9_000_001,
        pid: 9_000_002,
        alternateSpaceID: 42
    )

    @Test("an eligible card must change, stay stable for 20 runs, and restore")
    func eligibleCardRequiresAllEvidence() {
        let candidate = ScriptedCapabilityCandidate(
            capability: .alpha,
            baseline: .number(1.0),
            appliedValue: { _, _ in .number(0.7) }
        )

        let result = CapabilityCardRunner.run(candidate: candidate, context: context)

        #expect(result.iterations == 20)
        #expect(result.stable)
        #expect(result.restored)
        #expect(result.verdict == .eligible)
        #expect(candidate.applyCount == 20)
        #expect(candidate.restoreCount == 1)
        #expect(result.observedReadbacks.count == 20)
    }

    @Test("success return codes without a state change are rejected")
    func noOpIsRejected() {
        let candidate = ScriptedCapabilityCandidate(
            capability: .frame,
            baseline: .frame(Rect(x: 10, y: 20, width: 400, height: 300)),
            appliedValue: { baseline, _ in baseline }
        )

        let result = CapabilityCardRunner.run(candidate: candidate, context: context)

        #expect(result.verdict == .rejected)
        #expect(result.reason == "write succeeded but readback did not change")
        #expect(result.restored)
    }

    @Test("drift across repeated writes is rejected even when each write changes state")
    func driftingCandidateIsRejected() {
        let candidate = ScriptedCapabilityCandidate(
            capability: .subLevel,
            baseline: .integer(0),
            appliedValue: { baseline, iteration in
                guard case .integer(let value) = baseline else { return baseline }
                return .integer(value + iteration)
            }
        )

        let result = CapabilityCardRunner.run(candidate: candidate, context: context)

        #expect(!result.stable)
        #expect(result.verdict == .rejected)
        #expect(result.reason == "readback was not stable across repeated runs")
    }

    @Test("a failed restoration rejects the candidate")
    func restoreFailureIsRejected() {
        let candidate = ScriptedCapabilityCandidate(
            capability: .transform,
            baseline: .transform([1, 0, 0, 1, 10, 20]),
            appliedValue: { _, _ in .transform([1, 0, 0, 1, 11, 20]) },
            restoreFails: true
        )

        let result = CapabilityCardRunner.run(candidate: candidate, context: context)

        #expect(!result.restored)
        #expect(result.verdict == .rejected)
        #expect(result.reason == "restore readback did not return to baseline")
    }

    @Test("a non-zero write code rejects the candidate")
    func writeFailureIsRejected() {
        let candidate = ScriptedCapabilityCandidate(
            capability: .tags,
            baseline: .tags(0),
            appliedValue: { _, _ in .tags(1 << 11) },
            applyCode: 1000
        )

        let result = CapabilityCardRunner.run(candidate: candidate, context: context)

        #expect(result.verdict == .rejected)
        #expect(result.reason == "write returned 1000")
    }

    @Test("brightness without visual evidence stays unverified")
    func brightnessRequiresVisualEvidence() {
        let candidate = PreflightCapabilityCandidate(
            capability: .brightness,
            preflight: .unverified("pixel evidence provider unavailable")
        )

        let result = CapabilityCardRunner.run(candidate: candidate, context: context)

        #expect(result.verdict == .unverified)
        #expect(result.reason == "pixel evidence provider unavailable")
        #expect(candidate.applyCount == 0)
    }

    @Test("Space writes require a distinct alternate Space")
    func spaceRequiresAlternateEnvironment() {
        let candidate = PreflightCapabilityCandidate(
            capability: .space,
            preflight: .unverified("requires a distinct alternate Space")
        )
        let noAlternate = CapabilityContext(
            windowID: context.windowID,
            pid: context.pid,
            alternateSpaceID: nil
        )

        let result = CapabilityCardRunner.run(candidate: candidate, context: noAlternate)

        #expect(result.verdict == .unverified)
        #expect(result.reason == "requires a distinct alternate Space")
    }

    @Test("the production catalog independently covers every candidate category")
    func productionCatalogCoversAllCategories() {
        #expect(Set(WindowServerCapabilityLab.supportedCapabilities) == Set(PrivateWriteCapability.allCases))
        #expect(PrivateWriteCapability.allCases.count == 8)
    }
}

private final class ScriptedCapabilityCandidate: CapabilityCandidate, @unchecked Sendable {
    let capability: PrivateWriteCapability
    let api: String
    private let lock = NSLock()
    private var value: CapabilityValue
    private let appliedValue: (CapabilityValue, Int) -> CapabilityValue
    private let restoreFails: Bool
    private let applyCode: Int32
    private(set) var applyCount = 0
    private(set) var restoreCount = 0

    init(
        capability: PrivateWriteCapability,
        baseline: CapabilityValue,
        appliedValue: @escaping (CapabilityValue, Int) -> CapabilityValue,
        applyCode: Int32 = 0,
        restoreFails: Bool = false
    ) {
        self.capability = capability
        self.api = "fake.\(capability.rawValue)"
        self.value = baseline
        self.appliedValue = appliedValue
        self.applyCode = applyCode
        self.restoreFails = restoreFails
    }

    func preflight(context: CapabilityContext) -> CapabilityPreflight { .ready }

    func baseline(windowID: WindowID) -> CapabilityValue? {
        lock.lock()
        defer { lock.unlock() }
        return value
    }

    func apply(
        windowID: WindowID,
        baseline: CapabilityValue,
        iteration: Int
    ) -> CapabilityAttempt {
        lock.lock()
        defer { lock.unlock() }
        applyCount += 1
        if applyCode == 0 {
            value = appliedValue(baseline, iteration)
        }
        return CapabilityAttempt(code: applyCode)
    }

    func readback(windowID: WindowID) -> CapabilityValue? {
        lock.lock()
        defer { lock.unlock() }
        return value
    }

    func restore(windowID: WindowID, baseline: CapabilityValue) -> CapabilityAttempt {
        lock.lock()
        defer { lock.unlock() }
        restoreCount += 1
        if !restoreFails {
            value = baseline
        }
        return CapabilityAttempt(code: 0)
    }

    func hasObservedChange(baseline: CapabilityValue, after: CapabilityValue) -> Bool {
        baseline != after
    }
}

private final class PreflightCapabilityCandidate: CapabilityCandidate, @unchecked Sendable {
    let capability: PrivateWriteCapability
    let api = "fake.preflight"
    let preflight: CapabilityPreflight
    private(set) var applyCount = 0

    init(capability: PrivateWriteCapability, preflight: CapabilityPreflight) {
        self.capability = capability
        self.preflight = preflight
    }

    func preflight(context: CapabilityContext) -> CapabilityPreflight { preflight }
    func baseline(windowID: WindowID) -> CapabilityValue? { .integer(1) }
    func apply(windowID: WindowID, baseline: CapabilityValue, iteration: Int) -> CapabilityAttempt {
        applyCount += 1
        return CapabilityAttempt(code: 0)
    }
    func readback(windowID: WindowID) -> CapabilityValue? { .integer(2) }
    func restore(windowID: WindowID, baseline: CapabilityValue) -> CapabilityAttempt {
        CapabilityAttempt(code: 0)
    }
    func hasObservedChange(baseline: CapabilityValue, after: CapabilityValue) -> Bool { true }
}
