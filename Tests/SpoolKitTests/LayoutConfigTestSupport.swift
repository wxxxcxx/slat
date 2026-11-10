import SpoolKit
import SpoolSettings

/// Test-only helper for comparing configurations whose `keys` sections legitimately differ.
///
/// `LayoutConfig.default` carries **no** bindings on purpose: a window manager that hardcodes
/// chords cannot be told to stop intercepting them. The shipped `Resources/default.lua`
/// therefore lists the twelve original chords while the built-in default is empty, so
/// `LayoutConfig.parseLua(bundledDefaultSource())` is *not* equal to `LayoutConfig.default`
/// any more — only its nine layout fields are. Tests that mean "every layout field kept its
/// default" say that with this property instead of comparing the whole struct.
extension LayoutConfig {
    /// A copy of this configuration with every key binding removed.
    ///
    /// Comparing `a.clearingKeyBindings == b.clearingKeyBindings` asserts equality of the nine
    /// layout fields and ignores `keys`. Tests that care about the bindings assert
    /// `keyBindings` separately.
    var clearingKeyBindings: LayoutConfig {
        var copy = self
        copy.keyBindings = []
        return copy
    }
}
