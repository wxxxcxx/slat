import SpoolKit
import Foundation

/// The classification of a managed window: does it belong to the tiling tree,
/// to the floating layer, or neither?
///
/// This type and `WindowClassifier` are the only place that decides. Everything
/// else asks them; nothing re-derives the answer from `Window.isStandardWindow`,
/// because that property falls back to a size heuristic when `subrole` is absent
/// and would classify large subrole-less windows as standard.
///
/// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.2.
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

/// Classifies a window into `.tiled` / `.floating` / `.ignored`.
///
/// Two stages, in this order and for this reason:
///
/// 1. `localClassify` answers from properties that cost nothing to read
///    (`layer`, `subrole`, `isOnScreen`). It runs on every sync tick, so it must
///    never touch Accessibility.
/// 2. `resolve` only runs when the local stage cannot decide, and it is the only
///    place allowed to ask the window whether it accepts a size write. That ask
///    is a cross-process round trip (see `Window.isResizable`), so callers must
///    cache the result — see `FloatingLayer.classification(for:)`.
///
/// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.2.
public enum WindowClassifier {

    /// Stage one. Returns `nil` when the local properties cannot decide.
    ///
    /// `subrole == nil` deliberately returns `nil` rather than falling back to a
    /// size heuristic, and stage two deliberately resolves that case to
    /// `.floating`: a window that will not tell us what it is must not be given
    /// a tiling slot it may refuse to fill.
    public static func localClassify(_ window: Window) -> WindowClass? {
        // ① Layer: only CG layer 0 (`.normal`) is a managed window.
        //    Finder's desktop is `.desktop`, menus `.mainMenu`, the dock `.dock`.
        guard window.layer == .normal else { return .ignored }

        // ② State that disqualifies a window entirely.
        guard window.isOnScreen else { return .ignored }

        // ③ Subrole decides the rest, without touching Accessibility.
        switch window.subrole {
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
    /// `sizeIsSettable` is passed in rather than queried here so the caller owns
    /// the caching decision, and so this function stays pure and testable.
    ///
    /// - Parameters:
    ///   - window: The window being classified.
    ///   - sizeIsSettable: Whether the window accepts `AXSize` writes. Computed
    ///     once per window and cached; must not be re-queried per sync tick.
    public static func resolve(_ window: Window, sizeIsSettable: Bool) -> WindowClass {
        if let settled = localClassify(window) { return settled }

        // Only `AXStandardWindow` can become tiled, and only if it accepts a
        // size write. A subrole-less window stays floating even when it accepts
        // one: we do not know what it is, so we do not hand it a tiling slot.
        if window.subrole == "AXStandardWindow", sizeIsSettable {
            return .tiled
        }
        return .floating
    }

    /// Whether resolving this window needs the stage-two Accessibility probe.
    public static func needsSizeProbe(_ window: Window) -> Bool {
        localClassify(window) == nil
    }
}
