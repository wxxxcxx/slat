use super::*;

/// The world a native-drag press test needs: two managed windows on one
/// display, the WindowServer hit-test order naming window 1 under the
/// pointer, and a settled baseline so a later write is attributable to the
/// convergence pass, not the start-up layout.
pub(crate) fn native_press_world() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(7)),
        name: "Main".into(),
        is_active: true,
    }];
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    // The start-up pass registered geometry echoes for the windows it wrote;
    // clear them so a test's moved fact is a genuine external move, not an
    // absorbed echo of the fixture's own write.
    absorb_settled_layout_echoes(&mut host);
    world.borrow_mut().hit_test_order = vec![
        hit_test_window(
            WindowId(1),
            WindowLayer::Normal,
            Rect::new(0.0, 25.0, 500.0, 750.0),
            false,
        ),
        hit_test_window(
            WindowId(2),
            WindowLayer::Normal,
            Rect::new(500.0, 25.0, 500.0, 750.0),
            false,
        ),
    ];
    (host, world, diagnostics)
}

// ---- Slot Drag Handle hover reveal (ADR-0043 §2/§5, item #132 ticket 01). ----

/// The Slot Drag Handle placement the interaction presenter last received for
/// the current Space, including the daemon-computed visible difference
/// (ADR-0043 §2). This is the delivered fact, not a re-derivation.
pub(crate) fn last_slot_handle_placement(
    interaction: &RecordingInteraction,
) -> spool_domain::SlotDragHandlePlacement {
    interaction
        .slot_placements
        .borrow()
        .last()
        .cloned()
        .expect("the presenter received a Slot Drag Handle placement")
}

/// The handle rect of the focused Slot, per the engine the same way the
/// presenter derives it.
pub(crate) fn handle_hit_point(placement: &spool_domain::SlotDragHandlePlacement) -> Option<Point> {
    placement.visible_rects.first().map(|rect| {
        Point::new(
            rect.origin.x + rect.size.width / 2.0,
            rect.origin.y + rect.size.height / 2.0,
        )
    })
}

/// A resident handle host whose handle hangs in the Space padding above the
/// focused Slot's trailing edge, with the hit-test inventory pre-populated so
/// the visible-difference recompute can answer.
pub(crate) fn hover_handle_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingInteraction,
    TestDiagnostics,
) {
    let interaction = RecordingInteraction::default();
    let (mut host, world, diagnostics) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    // Pin the focus so a reconcile's focus adoption never moves the handle's
    // source Slot between the test's trigger and its assertion.
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    host.present_current_interaction();
    (host, world, interaction, diagnostics)
}
