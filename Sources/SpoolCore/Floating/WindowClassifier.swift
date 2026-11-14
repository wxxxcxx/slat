import SpoolOS
import Foundation

/// The classification of a managed window: does it belong to the Container Tree,
/// to the floating layer, or neither?
///
/// Spec: `.scratch/floating-layer/spec.md` §2.
public enum WindowClass: Equatable, Hashable, Sendable, CustomStringConvertible {
    /// Not managed at all: neither tiled nor floating.
    case ignored

    /// Belongs to the tiling container tree.
    case tiled

    /// Belongs to the flat floating layer.
    case floating

    public var description: String {
        switch self {
        case .ignored: return "ignored"
        case .tiled: return "tiled"
        case .floating: return "floating"
        }
    }
}

/// The facts classification needs, separated from `Window` so the decision is pure.
///
/// Reading these four values from a live `Window` is cheap once its Accessibility
/// element is cached, but keeping them as a plain value is what lets the classifier
/// be tested without any real window, and what keeps an implementer from reaching
/// for the legacy WindowServer standard-window filter (whose size fallback misclassifies large
/// subrole-less windows).
public struct WindowFacts: Equatable, Hashable, Sendable {
    public var layer: WindowLayer
    public var isOnScreen: Bool
    public var subrole: String?

    public init(layer: WindowLayer, isOnScreen: Bool, subrole: String?) {
        self.layer = layer
        self.isOnScreen = isOnScreen
        self.subrole = subrole
    }

    /// Reads the facts a live window reports.
    ///
    /// The projection is deliberately from `LiveWindow`, not `Window`: the subrole only exists on
    /// the live reading, and `WindowFacts` must stay a three-field value so classification never
    /// needs a real window.
    public init(_ live: LiveWindow) {
        self.layer = live.layer
        self.isOnScreen = live.isOnScreen
        self.subrole = live.subrole
    }
}

/// Classifies a window into `.tiled` / `.floating` / `.ignored`.
///
/// Two stages, in this order and for this reason:
///
/// 1. `localClassify` answers from `WindowFacts` alone. It runs on every sync
///    tick, so it must never touch Accessibility.
/// 2. `resolve` only runs when the local stage cannot decide, and it is the only
///    place allowed to weigh whether the window accepts a size write. That
///    question is a cross-process round trip, so callers cache the answer — see
///    `FloatingLayer.cache(_:as:sizeIsSettable:)`.
///
/// Spec: `.scratch/floating-layer/spec.md` §2.
public enum WindowClassifier {

    /// Stage one. Returns `nil` when the facts cannot decide.
    ///
    /// A nil or empty subrole deliberately returns `nil` rather than falling back
    /// to a size heuristic, and stage two deliberately resolves that case to
    /// `.floating`: a window that will not say what it is must not be handed a
    /// tiling slot it may refuse to fill.
    public static func localClassify(_ facts: WindowFacts) -> WindowClass? {
        // ① Layer: only CG layer 0 (`.normal`) is a managed window.
        //    Finder's desktop is `.desktop`, menus `.mainMenu`, the dock `.dock`.
        guard facts.layer == .normal else { return .ignored }

        // ② Off-screen windows are not managed either.
        guard facts.isOnScreen else { return .ignored }

        // ③ Subrole decides the rest, without touching Accessibility.
        switch facts.subrole {
        case "AXStandardWindow":
            // Candidate tiling window; stage two confirms it accepts a size write.
            return nil
        case "AXDialog", "AXSystemDialog":
            return .floating
        case nil, "":
            // Unidentified. Stage two decides, and its default is floating.
            return nil
        default:
            // AXUnknown, AXSheet, AXFloatingWindow, AXSystemFloatingWindow, …
            return .floating
        }
    }

    /// Stage two. Resolves a window the local stage could not decide.
    ///
    /// - Parameters:
    ///   - facts: The window's facts.
    ///   - sizeIsSettable: Whether the window accepts `AXSize` writes. Computed
    ///     once per window and cached; must not be re-queried per sync tick.
    public static func resolve(_ facts: WindowFacts, sizeIsSettable: Bool) -> WindowClass {
        if let settled = localClassify(facts) { return settled }

        // Only `AXStandardWindow` can become tiled, and only when it accepts a
        // size write. A subrole-less window stays floating even if it does accept
        // one: we do not know what it is, so we do not give it a tiling slot.
        if facts.subrole == "AXStandardWindow", sizeIsSettable {
            return .tiled
        }
        return .floating
    }

    /// Whether resolving these facts needs the stage-two Accessibility probe.
    public static func needsSizeProbe(_ facts: WindowFacts) -> Bool {
        localClassify(facts) == nil
    }
}
