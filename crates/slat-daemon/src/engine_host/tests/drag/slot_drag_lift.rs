//! The Slot Drag's lifted stand-in follow (`window-drag-redesign` §2.2).
//!
//! These drive the production stand-in wrapper over a frame ledger, so the
//! snapshot worker's events are really drained on `on_tick` and the frames,
//! opacity writes and flights asserted are the ones the platform received:
//!
//! - MouseDown covers the source with a Transition stand-in, parks its real
//!   window once, lowers the cover to the lift alpha and raises it under the
//!   pointer at 95% of the source Slot.
//! - Each drag tick moves only the cover; the real window is never written.
//! - A mid-drag pause keeps the cover on the followed frame and defers the
//!   worker's `ResizeRequest`, so nothing parks the real window a second time.
//! - The release flies the cover to its landing Slot and writes the real
//!   window there; a cancel or a miss flies both back to the source Slot.
//! - Either ending restores full opacity and lifts the parking suppression.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;

type LiftHost = EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>;

struct LiftRig {
    host: LiftHost,
    writer: ScriptedWindowWriter,
    snapshots: Rc<RefCell<RecordingSnapshotRuntime>>,
    frames: Rc<RefCell<Vec<(WindowId, StandInWriteKind, Rect)>>>,
    opacities: Rc<RefCell<Vec<(WindowId, f64)>>>,
    flights: Rc<RefCell<Vec<(WindowId, Rect, u64)>>>,
    parks: Rc<RefCell<Vec<(WindowId, Rect)>>>,
    handle: Point,
}

fn lift_rig() -> LiftRig {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let snapshots = Rc::new(RefCell::new(RecordingSnapshotRuntime::default()));
    let platform = FrameLedgerPresenter::default();
    let frames = platform.frames.clone();
    let opacities = platform.opacities.clone();
    let flights = platform.flights.clone();
    let parks = RecordingParkWriter::default();
    let park_writes = parks.parks.clone();
    let managed = StandInHost::new(
        StandInHostPorts {
            presenter: Box::new(platform),
            snapshots: Box::new(snapshots.clone()),
            writer: Box::new(parks),
            window_reading: Box::new(ScriptedDesktop::default()),
            display_reading: Box::new(ScriptedDesktop::default()),
            diagnostics: Box::new(RecordingDiagnostics::new(
                slat_platform_api::legacy::DiagnosticCategory::StandinSpace,
            )),
        },
        500,
    );
    let mut host =
        host_with_scripted_config(scenario, pinned_transition_mechanism_config(), managed);
    host.start();
    settle_frame_animations(&mut host);
    frames.borrow_mut().clear();
    opacities.borrow_mut().clear();
    flights.borrow_mut().clear();
    park_writes.borrow_mut().clear();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&ScriptedDesktop::default(), None);
    let _ = host.scheduler.take_for_tick();
    // A real daemon has polled the session's window set long before any drag
    // (ADR-0011, once a second). Establish that baseline here too: the first
    // poll a host ever runs always reports a change, which would cancel the
    // drag for a reason that has nothing to do with the pause under test.
    host.poll_session_window_set();
    let placement = slot_drag_handle_of(&host);
    let handle = Point::new(
        placement.handle_rect.origin.x + placement.handle_rect.size.width / 2.0,
        placement.handle_rect.origin.y + placement.handle_rect.size.height / 2.0,
    );
    LiftRig {
        host,
        writer,
        snapshots,
        frames,
        opacities,
        flights,
        parks: park_writes,
        handle,
    }
}

fn slot_drag_handle_of(host: &LiftHost) -> slat_platform_api::legacy::SlotDragHandlePlacement {
    let display = host.target_display().unwrap().visible_frame;
    let space = host.spaces.current_space().unwrap();
    let view = current_view(&host.spaces);
    SlotDragState::handle_placement(
        space,
        &view.spine_tree(),
        view.focus_owner(host.focus_event()),
        display,
        slat_platform_api::legacy::InteractionPresentationSpec::default(),
    )
    .expect("the focused tiled Slot exposes a Slot Drag Handle")
}

fn source_rect(host: &LiftHost) -> Rect {
    slot_drag_handle_of(host).slot_rect
}

fn target_point(host: &LiftHost) -> Point {
    let target = host
        .slot_drag
        .as_ref()
        .expect("the drag is armed")
        .targets()
        .next()
        .expect("the tree has a drop target")
        .slot_rect;
    Point::new(
        target.origin.x + target.size.width / 2.0,
        target.origin.y + target.size.height / 2.0,
    )
}

fn mouse_down(rig: &mut LiftRig, point: Point) {
    rig.host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point,
    });
}

fn mouse_dragged(rig: &mut LiftRig, point: Point) {
    rig.host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point,
    });
}

fn mouse_up(rig: &mut LiftRig, point: Point) {
    rig.host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point,
    });
}

/// The cover's frame the platform last wrote or presented for a window.
fn last_cover_frame(rig: &LiftRig, window: WindowId) -> Rect {
    rig.frames
        .borrow()
        .iter()
        .rev()
        .find(|(frame_window, _, _)| *frame_window == window)
        .map(|(_, _, rect)| *rect)
        .expect("the cover was presented")
}

/// The 95% lifted rect for a source Slot when the pointer holds `grab`.
fn lifted_rect(slot: Rect, grab: Point, point: Point) -> Rect {
    let lift = slat_platform_api::legacy::SlotDragLiftSpec::default();
    let scaled = slot.scaled_about_center(lift.scale);
    Rect::new(
        point.x - (grab.x - slot.origin.x) * lift.scale,
        point.y - (grab.y - slot.origin.y) * lift.scale,
        scaled.size.width,
        scaled.size.height,
    )
}

/// §2.2: MouseDown turns the source window into a lifted cover — the real
/// window parks once, the cover drops to the lift alpha, rises at 95% of the
/// source Slot under the pointer, and nothing else about the layout moves.
#[test]
fn pressing_the_handle_lifts_the_source_as_a_translucent_cover_and_parks_its_window() {
    let mut rig = lift_rig();
    let slot = source_rect(&rig.host);
    let handle = rig.handle;
    let writes_before = rig.writer.writes().borrow().len();

    mouse_down(&mut rig, handle);

    assert!(rig.host.slot_drag.is_some(), "the press arms the drag");
    let source = WindowId(1);
    let expected = lifted_rect(slot, handle, handle);

    // The cover was raised and immediately follows the pointer at 95%.
    let first = rig
        .frames
        .borrow()
        .iter()
        .find(|(window, _, _)| *window == source)
        .copied()
        .expect("the source is covered");
    assert_eq!(
        first.1,
        StandInWriteKind::Present,
        "the lift presents the cover before it follows"
    );
    assert_eq!(first.2, slot, "the cover starts on the source Slot");
    assert_eq!(last_cover_frame(&rig, source), expected);
    assert!(
        (expected.size.width - slot.size.width * 0.95).abs() < 1e-9
            && (expected.size.height - slot.size.height * 0.95).abs() < 1e-9,
        "the lifted cover is 95% of the source Slot: {expected:?}"
    );

    // The real window parked exactly once, off screen, through the engine's
    // writer. (`parks` is the snapshot worker's own park ledger: the lift must
    // not reach it, or a later `ResizeRequest` would park the window twice.)
    let writes = rig.writer.writes().borrow()[writes_before..].to_vec();
    assert_eq!(writes.len(), 1, "one write per lift, the park: {writes:?}");
    assert_eq!(writes[0].window_id, source);
    assert!(writes[0].kind.is_park(), "the lift's only write is a Park");
    let park_at = writes[0].frame.expect("a park carries its frame");
    let display = rig.host.target_display().unwrap().visible_frame;
    assert_eq!(
        park_at,
        slat_platform_api::legacy::calculate_offscreen_rect(
            slot.size,
            display,
            rig.host.spaces.config().offscreen_corner,
        ),
        "the real window waits at the configured offscreen corner"
    );
    assert!(
        park_at.origin.x >= display.origin.x + display.size.width - 1.0
            && park_at.origin.y >= display.origin.y + display.size.height - 1.0,
        "only the park rect's top-left pixel row can overlap the display: {park_at:?}"
    );
    assert!(
        rig.parks.borrow().is_empty(),
        "the worker never parks the lift"
    );

    // The cover is translucent for the length of the drag.
    let alpha = slat_platform_api::legacy::SlotDragLiftSpec::default().alpha;
    assert_eq!(
        rig.opacities.borrow().as_slice(),
        &[(source, alpha)],
        "the cover drops to the lift alpha"
    );
    assert_eq!(
        rig.host
            .standins
            .parking_suppressed(ParkingSuppressionOwner::SlotDragFollow)
            .into_iter()
            .collect::<Vec<_>>(),
        vec![legacy_surface_to_logical(source)],
        "the parked real window is suppressed for the drag"
    );
}

/// The Slot a window's content occupies right now, from the tree alone.
fn slot_of(host: &LiftHost, window: WindowId) -> Rect {
    let display = host.target_display().unwrap().visible_frame;
    let view = current_view(&host.spaces);
    let tree = view.spine_tree();
    let (node, _) = tree
        .find_leaf(legacy_surface_to_logical(window))
        .expect("the window is a tiled leaf");
    tree.compute_layout(display)[&node]
}

/// §2.2: every drag tick writes only the cover's frame, and the cover keeps
/// the grab point under the pointer. No real window is written while the
/// button is down.
#[test]
fn dragging_moves_only_the_lifted_cover_and_keeps_the_grab_point_under_the_pointer() {
    let mut rig = lift_rig();
    let slot = source_rect(&rig.host);
    let handle = rig.handle;
    mouse_down(&mut rig, handle);
    let target = target_point(&rig.host);
    let writes_before = rig.writer.writes().borrow().len();
    let parks_before = rig.parks.borrow().len();

    mouse_dragged(&mut rig, target);

    let expected = lifted_rect(slot, handle, target);
    assert_eq!(
        last_cover_frame(&rig, WindowId(1)),
        expected,
        "the cover follows the pointer at the lift scale"
    );
    assert_eq!(
        rig.writer.writes().borrow().len(),
        writes_before,
        "a drag tick writes no real window"
    );
    assert_eq!(rig.parks.borrow().len(), parks_before);
    assert_eq!(rig.opacities.borrow().len(), 1, "the alpha is written once");

    // The hover target is painted as the active one (§2.3).
    assert_eq!(
        rig.host.slot_drag_hover,
        Some(legacy_surface_to_logical(WindowId(2))),
        "the pointer is over a drop target"
    );
}

/// §2.2, the mid-drag pause: with the button held and the pointer still, the
/// worker's own clock delivers a `ResizeRequest` and a `Ready`. The `Ready`
/// re-presents the cover on the followed frame, never the source Slot, and the
/// `ResizeRequest` is deferred, so the parked real window is not parked again.
#[test]
fn a_slot_drag_pause_keeps_the_cover_followed_and_defers_the_resize_request() {
    let mut rig = lift_rig();
    let slot = source_rect(&rig.host);
    let handle = rig.handle;
    mouse_down(&mut rig, handle);
    let target = target_point(&rig.host);
    mouse_dragged(&mut rig, target);
    let followed = lifted_rect(slot, handle, target);

    let source = WindowId(1);
    let generation = rig
        .snapshots
        .borrow()
        .last_generation(source)
        .expect("the lift registered a capture target");
    rig.parks.borrow_mut().clear();
    let writes_before = rig.writer.writes().borrow().len();
    rig.snapshots.borrow().queue_resize_request(
        source,
        generation,
        Rect::new(1919.0, 1079.0, 800.0, 400.0),
    );
    rig.snapshots.borrow().queue_ready(source, generation);
    rig.host.on_tick();

    assert!(
        rig.parks.borrow().is_empty(),
        "a paused drag must not let the worker park the real window: {:?}",
        rig.parks.borrow()
    );
    assert_eq!(
        rig.writer.writes().borrow().len(),
        writes_before,
        "the pause writes no real window"
    );
    assert!(
        rig.snapshots
            .borrow()
            .completions
            .borrow()
            .iter()
            .all(|(_, _, completion)| *completion == ResizeCompletion::Deferred),
        "the resize request is answered as deferred"
    );
    assert_eq!(
        last_cover_frame(&rig, source),
        followed,
        "the fresh capture lands on the followed frame, not the source Slot"
    );
    assert!(rig.host.slot_drag.is_some(), "the pause keeps the gesture");
    assert_eq!(
        rig.host
            .standins
            .parking_suppressed(ParkingSuppressionOwner::SlotDragFollow)
            .len(),
        1,
        "the source stays suppressed for the whole hold"
    );
}

/// §2.2, the release over a target: the swap lands the source's real window
/// on the target Slot, the cover flies there from where the pointer let go,
/// and the restore fade withdraws it. Opacity and suppression return.
#[test]
fn releasing_on_a_target_lands_the_source_on_the_target_slot_and_flies_the_cover_there() {
    let mut rig = lift_rig();
    let handle = rig.handle;
    let source_home = slot_of(&rig.host, WindowId(1));
    let target_home = slot_of(&rig.host, WindowId(2));
    mouse_down(&mut rig, handle);
    let target = target_point(&rig.host);
    mouse_dragged(&mut rig, target);
    let flights_before = rig.flights.borrow().len();

    mouse_up(&mut rig, target);

    assert!(rig.host.slot_drag.is_none(), "the release ends the drag");
    assert!(rig.host.slot_drag_lift.is_none(), "the lift is taken");

    // The source content now sits on the target's old Slot and the target's
    // content on the source's: an exchange, and nothing else moved.
    assert_eq!(
        slot_of(&rig.host, WindowId(1)),
        target_home,
        "the source landed on the Slot the pointer released over"
    );
    assert_eq!(
        slot_of(&rig.host, WindowId(2)),
        source_home,
        "the target took the source's old Slot"
    );
    assert_eq!(
        world_frame_of(&rig, WindowId(1)),
        Some(target_home),
        "the real window landed on the target Slot"
    );
    assert_ne!(source_home, target_home, "precondition: two distinct Slots");

    // The cover flew from the followed frame to that Slot. The target's own
    // slide into the source's old Slot rides the same ledger; the lifted
    // cover's flight is the one at the lift's landing duration.
    let flights = rig.flights.borrow()[flights_before..].to_vec();
    let lifted: Vec<_> = flights
        .iter()
        .filter(|(window, _, _)| *window == WindowId(1))
        .collect();
    assert_eq!(
        lifted.len(),
        1,
        "one flight lands the lifted cover: {flights:?}"
    );
    assert_eq!(lifted[0].1, target_home, "it lands on the target Slot");
    assert_eq!(
        lifted[0].2,
        slat_platform_api::legacy::SlotDragLiftSpec::default().landing_duration_ms
    );

    // Opacity and suppression return with the gesture.
    assert_eq!(
        rig.opacities.borrow().last(),
        Some(&(WindowId(1), 1.0)),
        "the cover is back at full opacity before the landing"
    );
    assert!(
        rig.host
            .standins
            .parking_suppressed(ParkingSuppressionOwner::SlotDragFollow)
            .is_empty(),
        "the release lifts the drag's parking suppression"
    );
}

fn world_frame_of(rig: &LiftRig, window: WindowId) -> Option<Rect> {
    rig.writer
        .writes()
        .borrow()
        .iter()
        .rev()
        .find_map(|write| (write.window_id == window).then_some(write.frame).flatten())
}

/// §2.2, a release on no target: nothing swaps, the cover flies back to the
/// source Slot, the real window is written back there, and the gesture leaves
/// no opacity or suppression behind.
#[test]
fn releasing_on_no_target_flies_the_cover_home_and_restores_the_window() {
    let mut rig = lift_rig();
    let slot = source_rect(&rig.host);
    let handle = rig.handle;
    mouse_down(&mut rig, handle);
    // Straight up out of every Slot: the release lands on empty Space.
    let outside = Point::new(
        handle.x,
        rig.host.target_display().unwrap().visible_frame.origin.y,
    );
    mouse_dragged(&mut rig, outside);
    assert!(
        rig.host.slot_drag.is_some() && rig.host.slot_drag_hover.is_none(),
        "the pointer is over no target"
    );
    let flights_before = rig.flights.borrow().len();

    mouse_up(&mut rig, outside);

    assert!(rig.host.slot_drag.is_none());
    let chain_before = current_view(&rig.host.spaces).window_chain().window_ids();
    assert_eq!(chain_before.len(), 3, "a miss swaps nothing");
    assert_eq!(
        world_frame_of(&rig, WindowId(1)),
        Some(slot),
        "the real window is restored on its own Slot"
    );
    let flights = rig.flights.borrow()[flights_before..].to_vec();
    assert_eq!(
        flights,
        vec![(WindowId(1), slot, 180)],
        "the cover flies home"
    );
    assert_eq!(
        rig.opacities.borrow().last(),
        Some(&(WindowId(1), 1.0)),
        "the miss restores full opacity too"
    );
    assert!(
        rig.host
            .standins
            .parking_suppressed(ParkingSuppressionOwner::SlotDragFollow)
            .is_empty(),
        "the miss lifts the suppression"
    );
}

/// §2.2, the cancel: a gesture dropped by the engine (a Space change, a
/// window lost) owes the same restore as a miss — the real window returns to
/// its Slot and no opacity or suppression outlives the gesture.
#[test]
fn cancelling_the_drag_restores_the_window_and_leaves_no_suppression_behind() {
    let mut rig = lift_rig();
    let slot = source_rect(&rig.host);
    let handle = rig.handle;
    mouse_down(&mut rig, handle);
    let target = target_point(&rig.host);
    mouse_dragged(&mut rig, target);
    {
        let suppressed = rig
            .host
            .standins
            .parking_suppressed(ParkingSuppressionOwner::SlotDragFollow);
        assert_eq!(suppressed.len(), 1, "precondition: the drag suppresses");
    }

    rig.host.cancel_slot_drag();

    assert!(rig.host.slot_drag.is_none());
    assert!(
        rig.host.slot_drag_lift.is_none(),
        "the cancel drops the lift"
    );
    assert_eq!(
        world_frame_of(&rig, WindowId(1)),
        Some(slot),
        "the cancel writes the real window back to its Slot"
    );
    assert_eq!(
        rig.opacities.borrow().last(),
        Some(&(WindowId(1), 1.0)),
        "the cancel restores full opacity"
    );
    assert!(
        rig.host
            .standins
            .parking_suppressed(ParkingSuppressionOwner::SlotDragFollow)
            .is_empty(),
        "the cancel lifts the suppression"
    );
}
