//! Live `write_desired=true` path: desired derivation covers the managed
//! scenarios and the engine converge phase issues the geometry writes on fake
//! time.

use super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_domain::LogicalWindowId;

fn assert_rect_close(actual: Rect, expected: Rect, label: &str) {
    assert!(
        (actual.origin.x - expected.origin.x).abs() <= 1.0
            && (actual.origin.y - expected.origin.y).abs() <= 1.0
            && (actual.size.width - expected.size.width).abs() <= 2.0
            && (actual.size.height - expected.size.height).abs() <= 2.0,
        "{label}: {actual:?} != {expected:?}"
    );
}

fn expected_tree_layout(
    host: &EngineHost<
        TestDesktop,
        crate::engine_host::EngineWindowWriter<TestWriter>,
        TestDiagnostics,
    >,
    surface: WindowId,
) -> Rect {
    let display = host.target_display().expect("display").visible_frame;
    let tree = current_view(&host.spaces).spine_tree();
    let layouts = tree.compute_layout(display);
    let logical = legacy_surface_to_logical(surface);
    let node = tree.find_leaf(logical).expect("leaf").0;
    layouts[&node]
}

#[test]
fn engine_converge_writes_tiled_layout_once_and_settles_on_fake_time() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    host.start();
    assert_eq!(
        world.borrow().writes,
        2,
        "the startup layout was issued once through engine converge"
    );
    for surface in [WindowId(1), WindowId(2)] {
        let expected = expected_tree_layout(&host, surface);
        assert_rect_close(world.borrow().frames[&surface], expected, "tiled frame");
    }
    let writes_after_start = world.borrow().writes;

    let t0 = Instant::now();
    host.on_tick_at(t0);
    assert_eq!(
        world.borrow().writes,
        writes_after_start,
        "an already-aligned layout is adopted without a second place"
    );
    host.on_tick_at(t0 + Duration::from_millis(16));
    assert_eq!(
        world.borrow().writes,
        writes_after_start,
        "a settled layout writes nothing on the next fake-time tick"
    );
    assert!(
        host.desired_entry(WindowId(1)).is_some(),
        "the observed landing enters the engine desired ledger"
    );
    assert!(host.pending_writes_empty(), "the tiled writes settled");
}

#[test]
fn engine_converge_covers_slot_profile_ratio_changes() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);
    let before = world.borrow().frames[&WindowId(1)];
    system_focused(&world, Some(WindowId(1)));
    host.note_focus_event(Some(WindowId(1)));

    let result = host.execute(EngineCommand::AdjustLayoutRatio(
        slat_domain::LayoutRatioAction::Grow,
    ));
    assert!(matches!(
        result,
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_domain::SlotProfileEditOutcome::Applied
        }
    ));
    let expected = expected_tree_layout(&host, WindowId(1));
    assert!(
        (expected.size.width - before.size.width).abs() > 1.0,
        "the ratio changed the slot geometry"
    );
    assert_rect_close(
        world.borrow().frames[&WindowId(1)],
        expected,
        "engine wrote the ratio-adjusted frame",
    );
}

#[test]
fn engine_converge_covers_floating_moves_and_accepts_external_moves() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    let id = WindowId(3);
    world.borrow_mut().windows.push(dialog_window(id));
    world.borrow_mut().spaces.insert(id, vec![SpaceId(7)]);
    world
        .borrow_mut()
        .frames
        .insert(id, Rect::new(300.0, 200.0, 400.0, 300.0));
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);
    system_focused(&world, Some(id));
    host.note_focus_event(Some(id));

    let before = world.borrow().frames[&id];
    assert_eq!(
        host.move_floating_by_at(t0 + Duration::from_millis(16), 24.0, 0.0),
        FloatingMoveOutcome::Applied
    );
    let moved = world.borrow().frames[&id];
    assert_rect_close(
        moved,
        Rect::new(
            before.origin.x + 24.0,
            before.origin.y,
            before.size.width,
            before.size.height,
        ),
        "engine wrote the floating move",
    );

    let writes_after_move = world.borrow().writes;
    let user_moved = Rect::new(
        moved.origin.x + 60.0,
        moved.origin.y + 20.0,
        moved.size.width,
        moved.size.height,
    );
    world.borrow_mut().frames.insert(id, user_moved);
    host.on_tick_at(t0 + Duration::from_millis(32));
    assert_rect_close(
        world.borrow().frames[&id],
        user_moved,
        "floating external move is accepted",
    );
    assert_eq!(
        world.borrow().writes,
        writes_after_move,
        "no pullback write follows an accepted floating move"
    );
}

#[test]
fn engine_converge_covers_maximize_and_parks_the_siblings_behind_covers() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);
    let tiled = world.borrow().frames[&WindowId(1)];
    system_focused(&world, Some(WindowId(1)));
    host.note_focus_event(Some(WindowId(1)));

    assert!(matches!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_domain::MaximizeOutcome::Entered
        }
    ));
    assert_eq!(
        host.spaces.maximize_target(),
        Some(LogicalWindowId(1)),
        "the maximize state is active"
    );
    let display = host.target_display().expect("display").visible_frame;
    let maximized = world.borrow().frames[&WindowId(1)];
    assert!(
        (maximized.size.width - tiled.size.width).abs() > 50.0,
        "the engine wrote the maximized frame: {maximized:?} vs {tiled:?}"
    );
    assert!(
        slat_domain::frame_is_visible(maximized, &[display]),
        "the maximized target is on screen: {maximized:?}"
    );
    let sibling = world.borrow().frames[&WindowId(2)];
    assert!(
        !slat_domain::frame_is_visible(sibling, &[display]),
        "the sibling parks offscreen behind its cover: {sibling:?}"
    );
}

#[test]
fn engine_converge_covers_park_proxy_sequences() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    let huge =
        slat_domain::WindowLimits::from_sizes(Some(slat_domain::Size::new(4000.0, 4000.0)), None);
    world.borrow_mut().limits.insert(WindowId(1), huge);
    world.borrow_mut().limits.insert(WindowId(2), huge);
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);

    let parked: BTreeMap<LogicalWindowId, Rect> = host
        .spaces
        .layout_memory_for_space(SpaceId(7))
        .expect("layout memory")
        .parked_frames()
        .into_iter()
        .collect();
    assert_eq!(parked.len(), 2, "both leaves run resident proxy covers");
    for surface in [WindowId(1), WindowId(2)] {
        let logical = legacy_surface_to_logical(surface);
        let offscreen = parked[&logical];
        assert_rect_close(
            world.borrow().frames[&surface],
            offscreen,
            "engine wrote the offscreen park behind the cover",
        );
    }
    let writes_after_first = world.borrow().writes;
    host.on_tick_at(t0 + Duration::from_millis(16));
    assert_eq!(
        world.borrow().writes,
        writes_after_first,
        "the parked proxy sequence does not rewrite every tick"
    );
}

#[test]
fn engine_converge_respects_rule_floating_windows() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    host.set_rule_set(rule_set(vec![window_rule(
        RuleMatch {
            app_name: Some("Synthetic".into()),
            ..Default::default()
        },
        RuleAction::Floating,
    )]));
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);

    let id = WindowId(3);
    let initial = Rect::new(40.0, 40.0, 200.0, 200.0);
    world.borrow_mut().windows.push(live_window(id));
    world
        .borrow_mut()
        .spaces
        .insert(id, vec![slat_domain::SpaceId(7)]);
    world.borrow_mut().frames.insert(id, initial);
    host.on_window_fact_at(
        WindowFactChange::Appeared(id),
        t0 + Duration::from_millis(16),
    );
    host.on_tick_at(t0 + Duration::from_millis(32));

    let logical = legacy_surface_to_logical(id);
    assert!(
        current_view(&host.spaces)
            .floating_layer()
            .contains(logical),
        "the rule classifies the new window as floating"
    );
    assert_rect_close(
        world.borrow().frames[&id],
        initial,
        "a rule-floating window keeps its live frame instead of a slot target",
    );
}

#[test]
fn engine_converge_covers_visible_space_rebuilds() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    let id = WindowId(3);
    world.borrow_mut().windows.push(live_window(id));
    world
        .borrow_mut()
        .spaces
        .insert(id, vec![slat_domain::SpaceId(8)]);
    world
        .borrow_mut()
        .frames
        .insert(id, Rect::new(40.0, 40.0, 200.0, 200.0));
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);
    let writes_before_switch = world.borrow().writes;

    world.borrow_mut().space = slat_domain::SpaceId(8);
    let _ = host.request_reconcile();
    assert!(
        world.borrow().writes > writes_before_switch,
        "the rebuilt visible Space writes through the engine"
    );
    let expected = expected_tree_layout(&host, id);
    assert_rect_close(
        world.borrow().frames[&id],
        expected,
        "the rebuilt Space lays the new member out",
    );
}
