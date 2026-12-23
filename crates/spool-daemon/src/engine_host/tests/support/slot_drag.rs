//! Slot Drag Handle fixtures: the drag tree, the focused Slot's handle placement,
//! settled-layout echo absorption, and the handle hover host.

use super::*;
use crate::test_support_ids::{legacy_logical_to_surface, legacy_surface_to_logical};

pub(crate) fn install_slot_drag_tree(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    windows: &[WindowId],
) -> spool_domain::SlotProfile {
    let config = current_view(&host.spaces).spine_tree().config;
    let chain = spool_domain::WindowChain::from_entries(
        windows
            .iter()
            .enumerate()
            .map(|(index, window_id)| spool_domain::WindowChainEntry {
                window_id: legacy_surface_to_logical(*window_id),
                first_seen_seq: index as u64,
            })
            .collect(),
    );
    let profile = spool_domain::SlotProfile::from_ratios(vec![0.31, 0.47, 0.59]).unwrap();
    let tree = spool_domain::spine_tree(&chain, &profile, config);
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
) -> spool_domain::SlotDragHandlePlacement {
    let display = host.target_display().unwrap();
    let space = host.spaces.current_space().unwrap();
    let view = current_view(&host.spaces);
    SlotDragState::handle_placement(
        space,
        &view.spine_tree(),
        view.focus_owner(host.focus_event()),
        display.visible_frame,
        spool_domain::InteractionPresentationSpec::default(),
    )
    .expect("the focused tiled Slot exposes a Slot Drag Handle")
}

/// A settled layout pass — including the one `start` runs before any test installs
/// its drag tree — makes every window it wrote report its own `WindowMoved` and
/// `WindowResized`. `on_window_fact` absorbs one of each per accepted write, so
/// spend those echoes here: the next geometry fact models genuine external input.
pub(crate) fn absorb_settled_layout_echoes(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
) {
    let window_ids = current_view(&host.spaces).spine_tree().all_window_ids();
    for _ in 0..2 {
        for window_id in &window_ids {
            host.on_window_fact(WindowFactChange::Moved(legacy_logical_to_surface(
                *window_id,
            )));
            host.on_window_fact(WindowFactChange::Resized(legacy_logical_to_surface(
                *window_id,
            )));
        }
    }
    host.echo_ledger.clear();
}

/// Run one instant-presentation settled pass over the current (or named)
/// Known Space of `host`'s engine, the way the daemon's own
/// `apply_layout_for_directed` does but with the plain instant presentation
/// instead of the host's strategy. A Space with no state is the empty report.
pub(crate) fn run_settled_pass_on_engine(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    space: Option<SpaceId>,
    screen_bounds: Rect,
) -> spool_domain::LayoutPassReport {
    let facts = spool_domain::PassFacts {
        origin: spool_domain::PassOrigin::Background,
        space_visibility: spool_domain::SpaceVisibility::Visible,
        screen_bounds,
        offscreen_corner: host.spaces.config().offscreen_corner,
        standin_fade_out_duration_ms: 500,
    };
    let focus = host.focus_owner();
    let Some((tree, memory)) = host.spaces.layout_pass_state(space, focus) else {
        return spool_domain::LayoutPassReport::default();
    };
    let mut presentation = spool_domain::InstantPresentation;
    spool_domain::apply_settled_layout_with_transitions(
        &tree,
        facts,
        &host.desktop,
        &host.writer,
        &host.desktop_diagnostics,
        host.standins.as_mut(),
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
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    host.present_current_interaction();
    (host, world, interaction, diagnostics)
}
