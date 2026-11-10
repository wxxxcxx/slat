import AppKit
import CoreGraphics
import SpoolOS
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
    ///
    /// 这是手工装配路径：手里只有一串值，指不出第二处，所以重复 chord 只能第一条胜出。`init.lua`
    /// 的 `keys` 表走另一条通道——那里同一个 chord 出现两次是**整份配置非法**，因为 Lua 侧的读取
    /// 能同时指认两个位置（见 `SpoolLuaConfig.readKeyBindings` 与 ADR-0005）。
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
            // 手工装配路径只有一串值，重复 chord 只能第一条胜出：改成"最后一条胜出"会让手工
            // 装配出来的表（测试、JSON 时代的调用方）静默按另一种规则匹配，而那种错配只在按下
            // 键时才显形。`init.lua` 的 `keys` 表不在这条通道上，那里重复 chord 是整份配置非法。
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
/// `CGEventFlags` or `NSEvent.ModifierFlags` to `SpoolOS`'s `KeyModifiers` would pull AppKit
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
