//! Slot Drag Handle fixtures: the drag tree, the focused Slot's handle placement
//! and the handle hover host.

use super::*;
use crate::test_support_ids::legacy_surface_to_logical;

pub(crate) fn install_slot_drag_tree(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    windows: &[WindowId],
) -> slat_platform_api::legacy::SlotProfile {
    let config = current_view(&host.spaces).spine_tree().config;
    let chain = slat_platform_api::legacy::WindowChain::from_entries(
        windows
            .iter()
            .enumerate()
            .map(
                |(index, window_id)| slat_platform_api::legacy::WindowChainEntry {
                    window_id: legacy_surface_to_logical(*window_id),
                    first_seen_seq: index as u64,
                },
            )
            .collect(),
    );
    let profile =
        slat_platform_api::legacy::SlotProfile::from_ratios(vec![0.31, 0.47, 0.59]).unwrap();
    let tree = slat_platform_api::legacy::spine_tree(&chain, &profile, config);
    import_world(
        &mut host.spaces,
        KnownSpaceWorld::current()
            .tiled(tree.root().unwrap().clone())
            .focused_on_window(windows[0])
            .without_layout_facts(),
    );
    profile
}

pub(crate) fn slot_drag_handle(
    host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
) -> slat_platform_api::legacy::SlotDragHandlePlacement {
    let display = host.target_display().unwrap();
    let space = host.spaces.current_space().unwrap();
    let view = current_view(&host.spaces);
    SlotDragState::handle_placement(
        space,
        &view.spine_tree(),
        view.focus_owner(host.focus_event()),
        display.visible_frame,
        slat_platform_api::legacy::InteractionPresentationSpec::default(),
    )
    .expect("the focused tiled Slot exposes a Slot Drag Handle")
}

/// Run one instant-presentation settled pass over the current (or named)
/// Known Space of `host`'s engine, the way the daemon's own
/// `apply_layout_for_directed` does but with the plain instant presentation
/// instead of the host's strategy. A Space with no state is the empty report.
pub(crate) fn run_settled_pass_on_engine(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    space: Option<SpaceId>,
    screen_bounds: Rect,
) -> slat_platform_api::legacy::LayoutPassReport {
    let facts = slat_platform_api::legacy::PassFacts {
        origin: slat_platform_api::legacy::PassOrigin::Background,
        space_visibility: slat_platform_api::legacy::SpaceVisibility::Visible,
        screen_bounds,
        offscreen_corner: host.spaces.config().offscreen_corner,
        standin_fade_out_duration_ms: 500,
    };
    let focus = host.focus_owner();
    let Some((tree, memory)) = host.spaces.layout_pass_state(space, focus) else {
        return slat_platform_api::legacy::LayoutPassReport::default();
    };
    let mut presentation = slat_platform_api::legacy::InstantPresentation;
    slat_platform_api::legacy::apply_settled_layout_with_transitions(
        &tree,
        facts,
        &host.desktop,
        &host.writer,
        &host.desktop_diagnostics,
        &mut host.standins,
        memory,
        &mut presentation,
        Instant::now(),
    )
    .0
}

pub(crate) fn handle_destroyed(events: &RefCell<Vec<String>>) -> bool {
    events.borrow().iter().any(|event| {
        event.starts_with("slot-handle-destroy:")
            || event.starts_with("split-handle-destroy:")
            || event == "retain:0"
    })
}

// ---- Slot Drag Handle hover reveal (ADR-0043 §2/§5, item #132 ticket 01). ----

/// The Slot Drag Handle placement the interaction presenter last received for
/// the current Space, including the daemon-computed visible difference
/// (ADR-0043 §2). This is the delivered fact, not a re-derivation.
pub(crate) fn last_slot_handle_placement(
    interaction: &RecordingInteraction,
) -> slat_platform_api::legacy::SlotDragHandlePlacement {
    interaction
        .slot_placements
        .borrow()
        .last()
        .cloned()
        .expect("the presenter received a Slot Drag Handle placement")
}

/// The handle rect of the focused Slot, per the engine the same way the
/// presenter derives it.
pub(crate) fn handle_hit_point(
    placement: &slat_platform_api::legacy::SlotDragHandlePlacement,
) -> Option<Point> {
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
        TestStandIns::default().into(),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    // Pin the focus so a reconcile's focus adoption never moves the handle's
    // source Slot between the test's trigger and its assertion.
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    host.present_current_interaction();
    (host, world, interaction, diagnostics)
}
