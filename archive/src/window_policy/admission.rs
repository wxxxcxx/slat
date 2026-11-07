//! Whether a native window is managed at all.
//!
//! One candidate, three answers: `Track` (manage it), `Ignore` (this is not a
//! window) or `Defer` (a required read failed; ask again later). Placement is
//! deliberately not decided here — a managed window may tile or float, and that
//! is [`crate::window_policy::layout`]'s question.
//!
//! The two decisions meet at exactly one point, and it is data rather than
//! shared control flow: `Track` carries the [`InitialPlacement`] the window
//! starts with (glossary: *Window Admission* carries an initial floating
//! preference but does not determine layout capability or override explicit
//! placement choices).

/// The placement an admitted window starts from.
///
/// It is a preference, not a decision: a rule still overrides it, and layout
/// capability still decides whether the frame can be tiled at all.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum InitialPlacement {
    Tiled,
    Floating,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Admission {
    /// Managed, starting from this placement preference.
    Track(InitialPlacement),
    Ignore,
    Defer,
}

/// What the element's parent says about it.
///
/// Attachment is a fact about the hierarchy, and a parent's role string is only
/// one of the two ways to establish it. An application that misreports its
/// frame's role also misreports what its children call their parent — Emacs 30
/// answers `AXTextField` for the frame and for its children's `AXParent` — and
/// the signal that survives that is the window number: a parent that resolves to
/// the same window as the element is part of that window.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Parent {
    /// The parent element is the application itself: a top-level element.
    Application,
    /// The parent is another window, sheet or drawer — or it resolves to the
    /// same window number as this element. Either way this element is chrome.
    Attached,
    /// A parent was read and it is neither of those (for example an `AXGroup`
    /// above a leaf).
    Other,
    /// Neither the parent nor its role could be read: unknown, not a refusal.
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FallbackEvidence {
    pub geometry: Option<bool>,
    pub surface: Option<bool>,
    pub close_button: Option<bool>,
    pub minimize_button: Option<bool>,
    /// Whether the application can move this window through AX. A borderless
    /// window may carry no chrome at all and still be a window the user works in.
    pub movable: Option<bool>,
    pub resizable: Option<bool>,
}

pub(crate) fn admission_with_fallback(
    role: Option<&str>,
    subrole: Option<&str>,
    parent: Parent,
    track: Option<bool>,
    evidence: FallbackEvidence,
) -> Admission {
    let base = admission(role, subrole, parent, track);
    // A rule that names this window is the user's own decision, in both
    // directions.
    if track.is_some() {
        return base;
    }
    if matches!(base, Admission::Track(_)) {
        // A subrole the policy knows is not enough on its own. macOS answers
        // `AXFloatingWindow` and `AXDialog` for its own panels too — Control
        // Center's panel is one — and those carry no window chrome and cannot be
        // moved or resized. Without that evidence they are surfaces, not windows
        // (see `docs/WINDOW_POLICY.md`).
        return match chrome_evidence(evidence) {
            Some(true) => base,
            Some(false) => Admission::Ignore,
            None => Admission::Defer,
        };
    }
    if base != Admission::Ignore {
        return base;
    }
    // The fallback path exists for an element whose *subrole* the policy does
    // not know. Geometry and chrome cannot revive a refusal that was never
    // about the subrole in the first place.
    if refused_by_structure(role, parent) {
        return Admission::Ignore;
    }
    match parent {
        Parent::Application => {}
        Parent::Unknown => return Admission::Defer,
        Parent::Attached | Parent::Other => return Admission::Ignore,
    }
    let required = [
        evidence.geometry,
        evidence.surface,
        chrome_evidence(evidence),
    ];
    if required.contains(&Some(false)) {
        Admission::Ignore
    } else if required.contains(&None) {
        Admission::Defer
    } else {
        // The generic nonstandard-window preference: managed, and floating until
        // a rule or capability says otherwise.
        Admission::Track(InitialPlacement::Floating)
    }
}

/// Whether the window carries system chrome: a close or a minimize button the
/// window server drew. Applications cannot fabricate one and rarely hide it, so
/// `Some(true)` is the strongest AX-side evidence that something is a window.
///
/// `None` means unknown, which defers rather than admits: an unreadable
/// `AXCloseButton` is not proof that a window has none. The layout decision also
/// consumes this as "is this a window at all, or an overlay" (see
/// [`crate::window_policy::layout`]).
pub(crate) fn system_chrome(
    close_button: Option<bool>,
    minimize_button: Option<bool>,
) -> Option<bool> {
    match (close_button, minimize_button) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}

/// Whether the window carries evidence of being a window: window chrome, or a
/// frame the application can move and resize.
fn chrome_evidence(evidence: FallbackEvidence) -> Option<bool> {
    if matches!(
        (evidence.movable, evidence.resizable),
        (Some(true), Some(true))
    ) {
        return Some(true);
    }
    system_chrome(evidence.close_button, evidence.minimize_button)
}

/// Roles the Accessibility spec reserves for elements that are not windows.
///
/// A menu, a sheet, a drawer, a control or a scroll area: an application that
/// answers one of these for a top-level element is describing chrome, not a
/// window, and no rule can promote it. Every *other* role is evidence rather
/// than a gate — Emacs 30 answers `AXTextField` for its frames (GNU bug#77062),
/// and refusing those costs the user a window that is otherwise fully
/// evidenced. The evidence requirement below is what keeps a surface out, not
/// the role string.
const NON_WINDOW_ROLES: [&str; 8] = [
    "AXMenuBar",
    "AXMenu",
    "AXMenuItem",
    "AXMenuBarItem",
    "AXSheet",
    "AXDrawer",
    "AXButton",
    "AXScrollArea",
];

/// Whether the role alone rules the element out, without reading anything else.
///
/// The inventory path asks this before spending a window-number read on an
/// element the policy would refuse anyway.
pub(crate) fn non_window_role(role: &str) -> bool {
    NON_WINDOW_ROLES.contains(&role)
}

/// The refusals that hold whatever the subrole says: a role the spec reserves
/// for chrome, and an element that belongs to another window.
fn refused_by_structure(role: Option<&str>, parent: Parent) -> bool {
    matches!(role, Some(role) if non_window_role(role)) || parent == Parent::Attached
}

/// A missing AX attribute is not the same thing as an explicit `AXUnknown` value.
pub(crate) fn admission(
    role: Option<&str>,
    subrole: Option<&str>,
    parent: Parent,
    track: Option<bool>,
) -> Admission {
    if track == Some(false) {
        return Admission::Ignore;
    }
    let Some(role) = role else {
        return Admission::Defer;
    };
    if refused_by_structure(Some(role), parent) {
        return Admission::Ignore;
    }
    if track == Some(true) {
        return Admission::Track(InitialPlacement::Tiled);
    }
    match subrole {
        Some("AXStandardWindow" | "AXFloatingWindow" | "AXDialog" | "AXSystemDialog") => {
            Admission::Track(InitialPlacement::Tiled)
        }
        Some(_) => Admission::Ignore,
        None => Admission::Defer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a known subrole or an explicit rule produces: managed, tiled unless
    /// capability or a rule says otherwise.
    const TRACK_TILED: Admission = Admission::Track(InitialPlacement::Tiled);

    fn interactive_evidence() -> FallbackEvidence {
        FallbackEvidence {
            geometry: Some(true),
            surface: Some(true),
            close_button: Some(true),
            minimize_button: Some(false),
            movable: Some(true),
            resizable: Some(true),
        }
    }

    #[test]
    fn quick_look_and_other_independent_nonstandard_windows_use_floating_fallback() {
        for subrole in ["Quick Look", "AXUnknown", "CustomToolWindow"] {
            assert_eq!(
                admission_with_fallback(
                    Some("AXWindow"),
                    Some(subrole),
                    Parent::Application,
                    None,
                    interactive_evidence()
                ),
                Admission::Track(InitialPlacement::Floating)
            );
        }
    }

    #[test]
    fn fallback_does_not_admit_controls_attached_windows_or_explicit_exclusions() {
        for (role, parent, track) in [
            ("AXMenu", Parent::Application, None),
            ("AXSheet", Parent::Application, Some(true)),
            ("AXWindow", Parent::Attached, None),
            ("AXWindow", Parent::Attached, None),
            ("AXWindow", Parent::Attached, Some(true)),
            ("AXWindow", Parent::Application, Some(false)),
        ] {
            assert_eq!(
                admission_with_fallback(
                    Some(role),
                    Some("Quick Look"),
                    parent,
                    track,
                    interactive_evidence()
                ),
                Admission::Ignore
            );
        }
    }

    /// The case that started this: macOS answers `AXFloatingWindow` (and
    /// `AXDialog`) for its own panels — Control Center's panel is one — and those
    /// carry no window chrome and cannot be moved or resized. The subrole alone
    /// must not admit them.
    #[test]
    fn a_known_subrole_without_window_evidence_is_not_a_window() {
        let chrome_less = FallbackEvidence {
            close_button: Some(false),
            minimize_button: Some(false),
            movable: Some(false),
            resizable: Some(false),
            ..FallbackEvidence::default()
        };
        for subrole in [
            "AXStandardWindow",
            "AXFloatingWindow",
            "AXDialog",
            "AXSystemDialog",
        ] {
            assert_eq!(
                admission_with_fallback(
                    Some("AXWindow"),
                    Some(subrole),
                    Parent::Application,
                    None,
                    chrome_less
                ),
                Admission::Ignore,
                "{subrole} without chrome or a movable, resizable frame is a surface"
            );
        }
        // A real window of the same subroles still passes, and a borderless window
        // the application can move and resize is window enough on its own.
        let with_button = FallbackEvidence {
            close_button: Some(true),
            minimize_button: Some(false),
            movable: Some(false),
            resizable: Some(false),
            ..FallbackEvidence::default()
        };
        assert_eq!(
            admission_with_fallback(
                Some("AXWindow"),
                Some("AXStandardWindow"),
                Parent::Application,
                None,
                with_button
            ),
            TRACK_TILED
        );
        let borderless = FallbackEvidence {
            close_button: Some(false),
            minimize_button: Some(false),
            movable: Some(true),
            resizable: Some(true),
            ..FallbackEvidence::default()
        };
        assert_eq!(
            admission_with_fallback(
                Some("AXWindow"),
                Some("AXFloatingWindow"),
                Parent::Application,
                None,
                borderless
            ),
            TRACK_TILED
        );
        // Unknown evidence defers rather than admitting: a failed read is not
        // proof that a window has no chrome.
        assert_eq!(
            admission_with_fallback(
                Some("AXWindow"),
                Some("AXStandardWindow"),
                Parent::Application,
                None,
                FallbackEvidence::default()
            ),
            Admission::Defer
        );
        // A rule still decides alone, in both directions.
        assert_eq!(
            admission_with_fallback(
                Some("AXWindow"),
                Some("AXFloatingWindow"),
                Parent::Application,
                Some(true),
                chrome_less
            ),
            TRACK_TILED
        );
        assert_eq!(
            admission_with_fallback(
                Some("AXWindow"),
                Some("AXStandardWindow"),
                Parent::Application,
                Some(false),
                with_button
            ),
            Admission::Ignore
        );
    }

    #[test]
    fn fallback_requires_positive_geometry_surface_and_button_evidence() {
        for evidence in [
            FallbackEvidence {
                geometry: Some(false),
                ..interactive_evidence()
            },
            FallbackEvidence {
                surface: Some(false),
                ..interactive_evidence()
            },
            FallbackEvidence {
                close_button: Some(false),
                minimize_button: Some(false),
                movable: Some(false),
                resizable: Some(false),
                ..interactive_evidence()
            },
        ] {
            assert_eq!(
                admission_with_fallback(
                    Some("AXWindow"),
                    Some("Quick Look"),
                    Parent::Application,
                    None,
                    evidence
                ),
                Admission::Ignore
            );
        }
        for evidence in [
            FallbackEvidence {
                geometry: None,
                ..interactive_evidence()
            },
            FallbackEvidence {
                surface: None,
                ..interactive_evidence()
            },
            // Unknown chrome means both senses of chrome: the buttons and the
            // ability to move and resize the frame.
            FallbackEvidence {
                close_button: None,
                minimize_button: None,
                movable: None,
                resizable: None,
                ..interactive_evidence()
            },
        ] {
            assert_eq!(
                admission_with_fallback(
                    Some("AXWindow"),
                    Some("Quick Look"),
                    Parent::Application,
                    None,
                    evidence
                ),
                Admission::Defer
            );
        }
        assert_eq!(
            admission_with_fallback(
                Some("AXWindow"),
                Some("Quick Look"),
                Parent::Unknown,
                None,
                interactive_evidence()
            ),
            Admission::Defer
        );
        assert_eq!(
            admission_with_fallback(
                Some("AXWindow"),
                Some("Quick Look"),
                Parent::Application,
                None,
                FallbackEvidence {
                    close_button: None,
                    minimize_button: Some(true),
                    ..interactive_evidence()
                }
            ),
            Admission::Track(InitialPlacement::Floating)
        );
    }

    /// Admission never expresses a placement decision: `Track` carries the
    /// preference the window starts from, and whether it tiles is
    /// [`crate::window_policy::layout`]'s answer.
    #[test]
    fn independent_dialogs_are_tracked_without_implying_float() {
        for subrole in [
            "AXStandardWindow",
            "AXFloatingWindow",
            "AXDialog",
            "AXSystemDialog",
        ] {
            assert_eq!(
                admission(Some("AXWindow"), Some(subrole), Parent::Application, None),
                TRACK_TILED
            );
        }
    }

    /// Emacs 30 answers `AXTextField` for its frames (GNU bug#77062), so the
    /// role string alone must not decide: the window subrole plus window
    /// evidence do. The control that started the evidence rule — a panel with
    /// the same subrole and no chrome — is still refused.
    #[test]
    fn a_misreported_role_is_evidence_not_a_gate() {
        let with_chrome = FallbackEvidence {
            close_button: Some(true),
            minimize_button: Some(false),
            movable: Some(true),
            resizable: Some(true),
            ..FallbackEvidence::default()
        };
        assert_eq!(
            admission_with_fallback(
                Some("AXTextField"),
                Some("AXStandardWindow"),
                Parent::Application,
                None,
                with_chrome
            ),
            TRACK_TILED,
            "a window whose application misreports its role is still a window"
        );
        assert_eq!(
            admission_with_fallback(
                Some("AXTextField"),
                Some("AXStandardWindow"),
                Parent::Application,
                None,
                FallbackEvidence {
                    close_button: Some(false),
                    minimize_button: Some(false),
                    movable: Some(false),
                    resizable: Some(false),
                    ..FallbackEvidence::default()
                }
            ),
            Admission::Ignore,
            "a surface with the same wrong role and no evidence is still a surface"
        );
        assert_eq!(
            admission_with_fallback(
                Some("AXTextField"),
                Some("AXStandardWindow"),
                Parent::Application,
                None,
                FallbackEvidence::default()
            ),
            Admission::Defer,
            "unknown evidence defers whatever the role says"
        );
    }

    /// The fallback path is about an unknown subrole, so it must not revive an
    /// element the structural rules already refused.
    #[test]
    fn fallback_does_not_revive_a_structural_refusal() {
        for role in [
            "AXMenu",
            "AXMenuItem",
            "AXSheet",
            "AXDrawer",
            "AXScrollArea",
        ] {
            assert_eq!(
                admission_with_fallback(
                    Some(role),
                    Some("Quick Look"),
                    Parent::Application,
                    None,
                    interactive_evidence()
                ),
                Admission::Ignore,
                "{role} is chrome, however complete the rest of the evidence is"
            );
        }
    }

    #[test]
    fn force_track_cannot_promote_controls_or_attached_windows() {
        for role in ["AXMenu", "AXSheet", "AXButton"] {
            assert_eq!(
                admission(
                    Some(role),
                    Some("AXStandardWindow"),
                    Parent::Unknown,
                    Some(true)
                ),
                Admission::Ignore
            );
        }
        assert_eq!(
            admission(
                Some("AXWindow"),
                Some("AXStandardWindow"),
                Parent::Attached,
                Some(true)
            ),
            Admission::Ignore
        );
        assert_eq!(
            admission(
                Some("AXWindow"),
                Some("AXUnknown"),
                Parent::Unknown,
                Some(true)
            ),
            TRACK_TILED
        );
    }

    #[test]
    fn exclusion_and_unknown_metadata_are_distinct() {
        assert_eq!(
            admission(None, None, Parent::Unknown, None),
            Admission::Defer
        );
        assert_eq!(
            admission(Some("AXWindow"), None, Parent::Unknown, None),
            Admission::Defer
        );
        assert_eq!(
            admission(Some("AXWindow"), Some("AXUnknown"), Parent::Unknown, None),
            Admission::Ignore
        );
        assert_eq!(
            admission(None, None, Parent::Unknown, Some(false)),
            Admission::Ignore
        );
    }
}
