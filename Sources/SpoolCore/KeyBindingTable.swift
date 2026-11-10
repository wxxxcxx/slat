import AppKit
import CoreGraphics
import SpoolKit
import SpoolSettings

/// The chord → action lookup the global hotkey event layer uses.
///
/// This type exists so that "does this keystroke match a configured binding?" can be tested
/// without creating a `CGEventTap` or opening any window: the answer depends only on
/// `(modifiers, keyCode)`, both of which are plain values. `GlobalHotkeyManager` owns one
/// instance and rebuilds it from the configuration with `setBindings(_:)`.
///
/// ## Exact matching
///
/// A chord matches only when the modifier set is *equal*, not a superset. `⌥⌘H` therefore does
/// not fire on `⇧⌥⌘H`, and `⌥⌘H` does not fire on a bare `H`. Caps Lock, Fn and the other
/// device-dependent flags are not modifiers a binding can name, so they are stripped before
/// comparison (`KeyModifiers.init(cgEventFlags:)` / `init(nsEventFlags:)` keep only
/// cmd/alt/ctrl/shift).
///
/// The table is immutable, `Sendable`, and stored in a `let`, so the C event-tap callback can
/// read it from its own thread without a lock and without touching main-actor state.
struct KeyBindingTable: Sendable {

    /// One matchable chord: the modifiers plus the physical key code.
    ///
    /// Both fields matter: `cmd+alt+h` and `cmd+alt+l` differ only in `keyCode`, and
    /// `cmd+alt+h` and `ctrl+alt+h` differ only in `modifiers`.
    struct Chord: Hashable, Sendable {
        let modifiers: KeyModifiers
        let keyCode: UInt16
    }

    /// The bindings exactly as configured, in configuration order.
    let bindings: [KeyBinding]

    /// Chord → action, built from `bindings` keeping the **first** binding for a repeated chord.
    private let actions: [Chord: GlobalHotkeyManager.Action]

    /// An empty table, which matches nothing.
    static let empty = KeyBindingTable(bindings: [])

    init(bindings: [KeyBinding]) {
        self.bindings = bindings

        var actions: [Chord: GlobalHotkeyManager.Action] = [:]
        actions.reserveCapacity(bindings.count)
        for binding in bindings {
            let chord = Chord(
                modifiers: binding.chord.modifiers,
                keyCode: binding.chord.keyCode
            )
            // First entry wins, matching `LayoutConfig.parseKeyBindings(_:chunkName:)`. Doing
            // the same thing here means a caller that assembles a `[KeyBinding]` by hand (a
            // JSON config, a test) cannot silently get "last one wins" instead.
            if actions[chord] == nil {
                actions[chord] = GlobalHotkeyManager.Action(binding.action)
            }
        }
        self.actions = actions
    }

    /// Number of distinct chords that can fire.
    var matchCount: Int { actions.count }

    /// The action bound to exactly this chord, or `nil` when nothing matches.
    func action(modifiers: KeyModifiers, keyCode: UInt16) -> GlobalHotkeyManager.Action? {
        actions[Chord(modifiers: modifiers, keyCode: keyCode)]
    }

    /// One line listing every configured chord, for the startup log.
    ///
    /// Empty bindings print as `(none)` rather than an empty tail, so a log line that says
    /// "activated:" with nothing after it cannot be mistaken for a truncated print.
    var summary: String {
        bindings.isEmpty
            ? "(none)"
            : bindings.map(\.description).joined(separator: ", ")
    }
}

// MARK: - Platform flags → KeyModifiers

/// Conversion from the two platform flag types into the pure `KeyModifiers` value.
///
/// The conversion lives here, in `SpoolCore`, and not as a property on `KeyModifiers`: adding
/// `CGEventFlags` or `NSEvent.ModifierFlags` to `SpoolKit`'s `KeyModifiers` would pull AppKit
/// and CoreGraphics into the pure-data configuration model (`AGENTS.md` §3.1).
///
/// Only the four modifiers a binding can name are kept. Everything else the platform reports
/// (`capsLock`, `function`, `numericPad`, `help`, `maskNonCoalesced`) is dropped, so a stray
/// Caps Lock state cannot break an otherwise exact match.
extension KeyModifiers {


    /// Interprets the modifier bits of a `CGEvent` (`CGEventTap` path).
    init(cgEventFlags flags: CGEventFlags) {
        var modifiers: KeyModifiers = []
        if flags.contains(.maskCommand) { modifiers.insert(.command) }
        if flags.contains(.maskAlternate) { modifiers.insert(.option) }
        if flags.contains(.maskControl) { modifiers.insert(.control) }
        if flags.contains(.maskShift) { modifiers.insert(.shift) }
        self = modifiers
    }

    /// Interprets the modifier bits of an `NSEvent` (local monitor path).
    init(nsEventFlags flags: NSEvent.ModifierFlags) {
        var modifiers: KeyModifiers = []
        if flags.contains(.command) { modifiers.insert(.command) }
        if flags.contains(.option) { modifiers.insert(.option) }
        if flags.contains(.control) { modifiers.insert(.control) }
        if flags.contains(.shift) { modifiers.insert(.shift) }
        self = modifiers
    }

}
