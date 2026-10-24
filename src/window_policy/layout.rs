//! Whether a managed window tiles or floats.
//!
//! This answers a different question than `admission_with_fallback`, with
//! different inputs: a placement preference (the user's rule, else the default
//! the admission decision handed over), whether the window has the standard
//! subrole, whether it carries system chrome, and the application's ability to
//! move and resize the frame. Admission decides *whether* a window is managed;
//! this decides *how*, and a floating window is still managed.
//!
//! Capability is never inferred from a preference: a rule can ask for tiling,
//! but it cannot make an immovable frame movable.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FloatReason {
    Rule,
    /// Non-standard windows are tracked, but only standard windows enter the
    /// strip automatically. A stated `floating = false` rule can still request
    /// tiling through the capability gate, and an explicit retile remains the
    /// capability question.
    NotStandard,
    /// No system chrome: nothing on this window tells the user it is a window.
    /// A borderless overlay (desktop lyrics, a floating panel) has no business
    /// occupying a column, so it starts outside the strip.
    NoChrome,
    NotMovable,
    NotResizable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LayoutDecision {
    Tile,
    Float(FloatReason),
    Defer,
}

/// Whether the window can occupy a column at all.
///
/// The strip currently needs both arbitrary movement and two-axis resizing.
/// This is the question an explicit retile asks, so no placement preference —
/// not even the chrome-less one — may veto it.
pub(crate) fn capability(movable: Option<bool>, resizable: Option<bool>) -> LayoutDecision {
    if movable == Some(false) {
        LayoutDecision::Float(FloatReason::NotMovable)
    } else if resizable == Some(false) {
        LayoutDecision::Float(FloatReason::NotResizable)
    } else if movable == Some(true) && resizable == Some(true) {
        LayoutDecision::Tile
    } else {
        LayoutDecision::Defer
    }
}

/// Where a window should start: the stated preference, then standard-window and
/// chrome-less preferences, then capability.
///
/// `floating` is the preference carried by admission or a rule. `Some(false)` is
/// a request for tiling and bypasses the automatic standard/chrome gates;
/// capability still decides whether that request is physically possible.
pub(crate) fn placement(
    movable: Option<bool>,
    resizable: Option<bool>,
    chrome: Option<bool>,
    floating: Option<bool>,
    standard: Option<bool>,
) -> LayoutDecision {
    if floating == Some(true) {
        return LayoutDecision::Float(FloatReason::Rule);
    }
    if floating.is_none() {
        match standard {
            Some(false) => return LayoutDecision::Float(FloatReason::NotStandard),
            None => return LayoutDecision::Defer,
            Some(true) => {}
        }
        if chrome == Some(false) {
            return LayoutDecision::Float(FloatReason::NoChrome);
        }
    }
    capability(movable, resizable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_matrix_never_tiles_an_unknown_or_unsupported_operation() {
        for movable in [None, Some(false), Some(true)] {
            for resizable in [None, Some(false), Some(true)] {
                assert_eq!(
                    capability(movable, resizable) == LayoutDecision::Tile,
                    movable == Some(true) && resizable == Some(true)
                );
                assert_eq!(
                    placement(movable, resizable, Some(true), Some(true), Some(true)),
                    LayoutDecision::Float(FloatReason::Rule)
                );
            }
        }
        assert_eq!(capability(None, Some(true)), LayoutDecision::Defer);
        assert_eq!(
            capability(Some(true), Some(false)),
            LayoutDecision::Float(FloatReason::NotResizable)
        );
    }

    /// A window with no system chrome starts outside the strip — this is the
    /// desktop-lyrics case: a 63-pixel borderless overlay was being tiled into a
    /// column because it answered AXPosition/AXSize as writable.
    #[test]
    fn a_chromeless_window_floats_without_a_stated_preference() {
        assert_eq!(
            placement(Some(true), Some(true), Some(false), None, Some(true)),
            LayoutDecision::Float(FloatReason::NoChrome)
        );
        // Chrome is only unknown, not absent: capability still decides.
        assert_eq!(
            placement(Some(true), Some(true), None, None, Some(true)),
            LayoutDecision::Tile
        );
        // An explicit retile asks the capability question, and gets tiled.
        assert_eq!(capability(Some(true), Some(true)), LayoutDecision::Tile);
    }

    /// A user asking for tiling is a statement, and it outweighs the
    /// chrome-less preference. Capability still refuses when it cannot tile.
    #[test]
    fn a_stated_tile_request_outweighs_the_chromeless_preference() {
        assert_eq!(
            placement(Some(true), Some(true), Some(false), Some(false), Some(true)),
            LayoutDecision::Tile
        );
        assert_eq!(
            placement(
                Some(false),
                Some(true),
                Some(false),
                Some(false),
                Some(true)
            ),
            LayoutDecision::Float(FloatReason::NotMovable)
        );
        // A stated float still wins outright.
        assert_eq!(
            placement(Some(true), Some(true), Some(false), Some(true), Some(true)),
            LayoutDecision::Float(FloatReason::Rule)
        );
    }

    #[test]
    fn nonstandard_windows_float_by_default_but_explicit_tiling_still_checks_capability() {
        assert_eq!(
            placement(Some(true), Some(true), Some(true), None, Some(false)),
            LayoutDecision::Float(FloatReason::NotStandard)
        );
        assert_eq!(
            placement(Some(true), Some(true), Some(true), None, None),
            LayoutDecision::Defer
        );
        assert_eq!(
            placement(Some(true), Some(true), Some(true), Some(false), Some(false)),
            LayoutDecision::Tile
        );
        assert_eq!(
            placement(
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some(false)
            ),
            LayoutDecision::Float(FloatReason::NotResizable)
        );
    }
}
