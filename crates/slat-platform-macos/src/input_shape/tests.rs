use super::skylight::{api, record_capability};
use super::{ShapeModel, appkit_layer_rect, window_local_rect, window_local_rects};
use slat_platform_api::legacy::{DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, Rect};

#[test]
fn no_handles_produce_an_empty_shape_that_passes_every_click_through() {
    let model = ShapeModel::new(Rect::new(10.0, 20.0, 800.0, 600.0));
    assert_eq!(model.desired(), Vec::<Rect>::new());
    assert_eq!(
        window_local_rects(&[], Rect::new(10.0, 20.0, 800.0, 600.0)),
        []
    );
}

#[test]
fn a_drag_freezes_the_shape_and_mouse_up_uses_the_latest_placements() {
    let frame = Rect::new(100.0, 50.0, 800.0, 600.0);
    let slot = Rect::new(200.0, 150.0, 24.0, 18.0);
    let split = Rect::new(400.0, 300.0, 8.0, 64.0);
    let mut model = ShapeModel::new(frame);
    model.set_handles(vec![slot]);
    assert_eq!(model.desired(), vec![Rect::new(100.0, 100.0, 24.0, 18.0)]);

    model.begin_drag();
    assert!(model.is_frozen());
    model.set_handles(vec![slot, split]);
    assert_eq!(
        model.desired(),
        vec![Rect::new(100.0, 100.0, 24.0, 18.0)],
        "a frozen gesture keeps the mouse-down union even when placements change"
    );

    assert!(model.end_drag());
    assert_eq!(
        model.desired(),
        vec![
            Rect::new(100.0, 100.0, 24.0, 18.0),
            Rect::new(300.0, 250.0, 8.0, 64.0),
        ],
        "mouse up recomputes from the placements that arrived during the drag"
    );
    assert!(!model.end_drag(), "a second mouse up is not another freeze");
}

#[test]
fn moving_the_window_re_expresses_the_same_handles_locally() {
    let mut model = ShapeModel::new(Rect::new(100.0, 50.0, 800.0, 600.0));
    model.set_handles(vec![Rect::new(200.0, 150.0, 8.0, 64.0)]);
    assert_eq!(model.desired(), vec![Rect::new(100.0, 100.0, 8.0, 64.0)]);
    model.set_window_frame(Rect::new(150.0, 25.0, 800.0, 600.0));
    assert_eq!(
        model.desired(),
        vec![Rect::new(50.0, 125.0, 8.0, 64.0)],
        "the installed region is relative to the panel, not the display"
    );
}

#[test]
fn a_frozen_gesture_follows_the_panel_and_still_ends_on_the_latest_placements() {
    let mut model = ShapeModel::new(Rect::new(100.0, 50.0, 800.0, 600.0));
    let handle = Rect::new(200.0, 150.0, 24.0, 18.0);
    model.set_handles(vec![handle]);
    model.begin_drag();
    // The panel may move or grow while a gesture is in flight (a band
    // appears, a handle disappears). The frozen screen rectangle must not
    // move with it, so it is re-expressed against the new origin.
    model.set_window_frame(Rect::new(150.0, 25.0, 900.0, 700.0));
    assert_eq!(
        model.desired(),
        vec![Rect::new(50.0, 125.0, 24.0, 18.0)],
        "the frozen handle keeps its screen position"
    );
    assert_eq!(model.frozen_handles(), Some(&[handle][..]));
    assert!(model.end_drag());
    assert!(model.frozen_handles().is_none());
}

/// The Overlay's merged shape (ADR-0043 §4 + ADR-0045 §2) is one union: a
/// revealed Slot Drag Handle and a revealed Split Divider install together, and
/// dropping either one leaves the other installed. The model never learns which
/// member a rectangle came from, which is exactly the property the single
/// funnel relies on.
#[test]
fn a_merged_member_union_installs_and_uninstalls_as_one_shape() {
    let display = Rect::new(0.0, 0.0, 1440.0, 900.0);
    let slot = Rect::new(700.0, 400.0, 44.0, 44.0);
    let divider = Rect::new(494.0, 25.0, 12.0, 750.0);
    let mut shape = ShapeModel::new(display);

    // Nothing revealed: every click passes through.
    assert!(shape.desired().is_empty());

    // Only the divider revealed: the panel accepts clicks on the seam only.
    shape.set_handles(vec![divider]);
    assert_eq!(shape.desired(), vec![divider]);

    // Both revealed: one union, still exactly two rectangles.
    shape.set_handles(vec![slot, divider]);
    assert_eq!(shape.desired(), vec![slot, divider]);

    // The divider retracts while the slot handle stays: the shape narrows
    // instead of disappearing.
    shape.set_handles(vec![slot]);
    assert_eq!(shape.desired(), vec![slot]);

    // Everything retracts: full click-through again.
    shape.set_handles(Vec::new());
    assert!(shape.desired().is_empty());
}

/// A drag that starts on a revealed divider freezes the merged union, so the
/// seam keeps receiving events while the pointer moves across it.
#[test]
fn a_gesture_on_the_merged_union_freezes_every_member() {
    let display = Rect::new(0.0, 0.0, 1440.0, 900.0);
    let slot = Rect::new(700.0, 400.0, 44.0, 44.0);
    let divider = Rect::new(494.0, 25.0, 12.0, 750.0);
    let mut shape = ShapeModel::new(display);
    shape.set_handles(vec![slot, divider]);
    shape.begin_drag();
    // The presenter retracts the divider mid-drag (the pointer left the seam):
    // the frozen union keeps the original pixels until the mouse up.
    shape.set_handles(vec![slot]);
    assert_eq!(shape.desired(), vec![slot, divider]);
    assert!(shape.end_drag());
    assert_eq!(shape.desired(), vec![slot]);
}

#[test]
fn the_applied_set_is_only_what_the_model_was_told_was_installed() {
    let mut model = ShapeModel::new(Rect::new(0.0, 0.0, 10.0, 10.0));
    model.set_handles(vec![Rect::new(1.0, 2.0, 3.0, 4.0)]);
    assert!(model.applied().is_empty());
    model.note_applied(vec![Rect::new(1.0, 2.0, 3.0, 4.0)]);
    assert_eq!(model.applied(), [Rect::new(1.0, 2.0, 3.0, 4.0)]);
    assert_eq!(model.handles(), [Rect::new(1.0, 2.0, 3.0, 4.0)]);
}

#[test]
fn window_local_rect_only_translates_the_display_origin() {
    let display = Rect::new(1000.0, 800.0, 1470.0, 956.0);
    assert_eq!(
        window_local_rect(Rect::new(1100.0, 820.0, 24.0, 18.0), display),
        Rect::new(100.0, 20.0, 24.0, 18.0)
    );

    // A secondary display to the left of the primary has a negative origin;
    // the menu bar offset lives in visible_frame, which this helper never
    // subtracts.
    let secondary = Rect::new(-1470.0, 0.0, 1470.0, 956.0);
    assert_eq!(
        window_local_rect(Rect::new(-1400.0, 10.0, 8.0, 64.0), secondary),
        Rect::new(70.0, 10.0, 8.0, 64.0)
    );

    // Points are scale-independent: a 2x backing store does not change the
    // local points.
    assert_eq!(
        window_local_rect(
            Rect::new(10.5, 20.25, 8.0, 64.0),
            Rect::new(0.0, 0.0, 1.0, 1.0)
        ),
        Rect::new(10.5, 20.25, 8.0, 64.0)
    );

    // The overlay covers `display.frame`, not `visible_frame`. A handle at
    // the visible-frame origin keeps the menu-bar offset instead of having
    // it subtracted away.
    let display_frame = Rect::new(0.0, 0.0, 1470.0, 956.0);
    let visible_frame = Rect::new(0.0, 25.0, 1470.0, 915.0);
    let handle = Rect::new(0.0, 25.0, 24.0, 18.0);
    assert_eq!(
        window_local_rect(handle, display_frame),
        Rect::new(0.0, 25.0, 24.0, 18.0)
    );
    assert_eq!(
        window_local_rect(handle, visible_frame),
        Rect::new(0.0, 0.0, 24.0, 18.0),
        "visible_frame would move the shape 25pt and is not the overlay frame"
    );
}

#[test]
fn window_local_rects_keep_exact_boundaries_and_drop_duplicates() {
    let display = Rect::new(100.0, 50.0, 800.0, 600.0);
    let handles = [
        Rect::new(200.0, 150.0, 8.0, 64.0),
        Rect::new(200.0, 150.0, 8.0, 64.0),
        Rect::new(205.0, 150.0, 8.0, 64.0),
        Rect::new(600.0, 650.0, 64.0, 8.0),
    ];
    assert_eq!(
        window_local_rects(&handles, display),
        vec![
            Rect::new(100.0, 100.0, 8.0, 64.0),
            Rect::new(105.0, 100.0, 8.0, 64.0),
            Rect::new(500.0, 600.0, 64.0, 8.0),
        ]
    );
    assert!(window_local_rects(&[], display).is_empty());
}

#[test]
fn appkit_layer_rect_flips_only_the_vertical_axis() {
    assert_eq!(
        appkit_layer_rect(Rect::new(10.0, 20.0, 30.0, 40.0), 800.0),
        Rect::new(10.0, 740.0, 30.0, 40.0)
    );
    assert_eq!(
        appkit_layer_rect(Rect::new(0.0, 0.0, 800.0, 600.0), 600.0),
        Rect::new(0.0, 0.0, 800.0, 600.0)
    );
}

#[derive(Default)]
struct RecordingDiagnostics(std::cell::RefCell<Vec<DiagnosticEvent>>);

impl DiagnosticsReporting for RecordingDiagnostics {
    fn is_enabled(&self, level: DiagnosticLevel) -> bool {
        level != DiagnosticLevel::Debug
    }

    fn report(&self, event: DiagnosticEvent) {
        self.0.borrow_mut().push(event);
    }
}

#[test]
fn capability_conclusions_carry_the_status_and_reason() {
    let supported = RecordingDiagnostics::default();
    record_capability(&Ok(()), &supported);
    let events = supported.0.borrow();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].level, DiagnosticLevel::Notice);
    assert_eq!(
        events[0].fields.get("status").map(String::as_str),
        Some("supported")
    );
    assert_eq!(
        events[0].fields.get("selfCheck").map(String::as_str),
        Some("pass")
    );

    let unsupported = RecordingDiagnostics::default();
    record_capability(&Err("missing SLSSetWindowEventShape".into()), &unsupported);
    let events = unsupported.0.borrow();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].level, DiagnosticLevel::Error);
    assert_eq!(
        events[0].fields.get("status").map(String::as_str),
        Some("unsupported")
    );
    assert_eq!(
        events[0].fields.get("reason").map(String::as_str),
        Some("missing SLSSetWindowEventShape")
    );
}

#[test]
fn private_symbols_are_available_on_the_supported_os() {
    // macOS 27 is the minimum supported version and research verified this
    // symbol set. A missing symbol is still a runtime `Unsupported`, never
    // a panic; this assertion makes the loss of the capability visible.
    api().expect("private input shape symbols");
}
