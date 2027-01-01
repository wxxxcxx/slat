use crate::{
    FocusCommand, FocusOwner, KnownSpaces, LayoutConfig, LogicalWindowId, ReconcileWindow,
    ReconcileWindowFacts, SlotProfile, SpaceId, WindowClassificationFacts, WindowLayer,
};

pub(super) type TestKnownSpaces = KnownSpaces;

/// The window id the daemon's `FocusChanged` trace would name for this Focus
/// Owner. Continuous consumers take the event and re-resolve it per Space.
pub(super) fn event(focus: FocusOwner) -> Option<LogicalWindowId> {
    focus
        .tiling_window_id()
        .or_else(|| focus.floating_window_id())
}

/// Runs one focus command against `focus` and updates it, substituting for
/// the daemon that activates the window the command resolved.
pub(super) fn focus_command(
    spaces: &mut TestKnownSpaces,
    command: FocusCommand,
    focus: &mut FocusOwner,
) -> Option<bool> {
    let outcome = spaces.focus_command(command, None, *focus)?;
    *focus = outcome.owner;
    Some(outcome.changed)
}

pub(super) fn slot(value: usize) -> std::num::NonZeroUsize {
    std::num::NonZeroUsize::new(value).expect("test slots are 1-based")
}

pub(super) fn state(space: SpaceId) -> TestKnownSpaces {
    let mut spaces = KnownSpaces::new(LayoutConfig::default());
    spaces.ensure_space(space);
    spaces.switch_space(space);
    spaces
}

/// Pure reconcile candidate fixture matching the platform window facts the
/// reconcile pass classifies: a standard normal window on screen.
pub(super) fn live(window_id: u32, has_titlebar: bool) -> ReconcileFixtureWindow {
    ReconcileFixtureWindow {
        facts: ReconcileWindowFacts {
            window_id: LogicalWindowId(u64::from(window_id)),
            classification: WindowClassificationFacts {
                layer: WindowLayer::Normal,
                is_on_screen: true,
                subrole: Some(["AX", "StandardWindow"].concat()),
            },
            is_resizable: true,
            is_tiling_eligible: has_titlebar,
            has_accessibility_facts: true,
        },
    }
}

/// A CoreGraphics-only read: the window identity was read, its
/// Accessibility element was not. Every AX-derived field is at its
/// default, which is the shape a Space switch produces for a moment.
pub(super) fn ax_pending(window_id: u32) -> ReconcileFixtureWindow {
    ReconcileFixtureWindow {
        facts: ReconcileWindowFacts {
            window_id: LogicalWindowId(u64::from(window_id)),
            classification: WindowClassificationFacts {
                layer: WindowLayer::Normal,
                is_on_screen: true,
                subrole: None,
            },
            is_resizable: false,
            is_tiling_eligible: false,
            has_accessibility_facts: false,
        },
    }
}

pub(super) struct ReconcileFixtureWindow {
    facts: ReconcileWindowFacts,
}

impl ReconcileWindow for ReconcileFixtureWindow {
    fn reconcile_facts(&self) -> ReconcileWindowFacts {
        self.facts.clone()
    }
}

pub(super) fn assert_ratio(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-12, "{actual} != {expected}");
}

pub(super) fn replace_profile(spaces: &mut TestKnownSpaces, ratios: Vec<f64>) {
    spaces.set_slot_profile(
        SpaceId(1),
        SlotProfile::from_ratios(ratios).expect("valid fixture ratios"),
    );
}
