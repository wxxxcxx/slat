//! Building the Window Chain at startup from membership and snapshot order.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn corrupt_profile_store_uses_defaults_reports_diagnostics_and_still_starts() {
    let path = std::env::temp_dir().join(format!(
        "slat-engine-profile-corrupt-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, br#"{"spaces":{"1":[2.0]}}"#).unwrap();
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::at(&path));
    host.start();
    assert_eq!(host.tiled_window_count(), 2);
    assert_eq!(
        host.spaces.current_view().unwrap().slot_profile().ratio(0),
        slat_platform_api::legacy::DEFAULT_SLOT_RATIO
    );
    assert!(diagnostics.events().borrow().iter().any(|event| {
        event.level == slat_platform_api::legacy::DiagnosticLevel::Error
            && event.message == "slot profile store invalid; using defaults"
    }));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn scripted_desktop_uses_first_seen_order_not_snapshot_order_when_windows_return_together() {
    let scenario = scripted_scenario(&[1, 2]);
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(2));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(payload_window_ids(&host, "1"), vec![WindowId(1)]);

    desktop.state().borrow_mut().windows =
        vec![scripted_window(3), scripted_window(1), scripted_window(2)];
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3)],
        "window 2's earlier firstSeenSeq outranks window 3 despite snapshot order [3, 2]"
    );
    scripted_focus(&desktop, Some(WindowId(3)));
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
}

/// Adoption is decided by live Space membership: a window that belongs to the
/// inactive display's Visible Space joins that chain, and the engine's own
/// Space chain is untouched (§2.1, §2.3).
#[test]
fn a_new_window_joins_the_visible_space_its_live_membership_names() {
    let current = WindowId(41);
    let new_window = WindowId(42);
    let (mut host, world, _) = host_with_state();
    let displays = two_display_visible_spaces();
    world.borrow_mut().windows = vec![
        window_on_display(&displays[0], current),
        window_on_display(&displays[1], new_window),
    ];
    let first = world.borrow().windows[0].clone();
    let second = world.borrow().windows[1].clone();
    record_frames(&world, &first);
    record_frames(&world, &second);
    world.borrow_mut().spaces =
        HashMap::from([(current, vec![SpaceId(1)]), (new_window, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    // Model the real platform: a display enumerates by CG bounds, not by Space
    // ownership, so both displays report both windows.
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(
        host.spaces
            .window_space(legacy_surface_to_logical(new_window)),
        Some(SpaceId(2)),
        "the new window joins the Visible Space its live membership names"
    );
    assert_eq!(
        host.spaces.window_space(legacy_surface_to_logical(current)),
        Some(SpaceId(1)),
        "the pre-existing window keeps its own chain"
    );
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(1))
            .map(|tree| tree.all_window_ids()),
        Some(vec![legacy_surface_to_logical(current)]),
        "the engine's Space chain is unchanged by the new window"
    );
    let restored = world.borrow().frames[&new_window];
    let right = world.borrow().displays[1].visible_frame;
    assert!(
        frame_contains_point(
            right,
            Point::new(restored.origin.x + 1.0, restored.origin.y + 1.0)
        ),
        "the new window is laid out on the display that owns its Space: {restored:?}"
    );
}

/// A window whose bounds straddle both displays is reported by both platform
/// enumerations. Live membership names one Space, so it must appear in exactly
/// one chain.
#[test]
fn a_cross_display_window_joins_only_one_visible_space_chain() {
    let straddling = WindowId(43);
    let (mut host, world, _) = host_with_state();
    let displays = two_display_visible_spaces();
    let mut live = live_window(straddling);
    // 800..1400: overlaps the left frame and the right frame.
    live.window.cg_bounds = Some(Rect::new(800.0, 100.0, 600.0, 400.0));
    live.frame = live.window.cg_bounds;
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(straddling, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(
        host.spaces
            .window_space(legacy_surface_to_logical(straddling)),
        Some(SpaceId(2))
    );
    assert!(
        !host
            .spaces
            .contains_window_in_space(SpaceId(1), legacy_surface_to_logical(straddling)),
        "both displays report the window, but only its live Space may hold it"
    );
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(1))
            .map(|tree| tree.all_window_ids())
            .unwrap_or_default(),
        Vec::<LogicalWindowId>::new()
    );
}

/// An unreadable membership read is not evidence that the window has no Space
/// (ADR-0032). Geometry decides, and the diagnostic says it was a fallback.
#[test]
fn an_unreadable_membership_falls_back_to_geometry_and_says_so() {
    let fallback = WindowId(45);
    let (mut host, world, diagnostics) = host_with_state();
    let displays = two_display_visible_spaces();
    let live = window_on_display(&displays[1], fallback);
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(fallback, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world.borrow_mut().fail_spaces_for = Some(fallback);
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(
        host.spaces
            .window_space(legacy_surface_to_logical(fallback)),
        Some(SpaceId(2)),
        "the window joins the Visible Space of the display whose bounds hold it"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "window Space membership unreadable"
                && event.fields.get("window") == Some(&fallback.0.to_string())
                && event.fields.get("fallback") == Some(&"display geometry".into())
        }),
        "the fallback is labelled, not passed off as a membership fact: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn startup_builds_the_window_chain_in_snapshot_order_and_focuses_the_last_discovery() {
    let (mut host, world, _) = host_with_state();
    host.start();
    assert_eq!(host.tiled_window_count(), 2);
    assert_eq!(
        current_view(&host.spaces).spine_tree().all_window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2)]
    );
    // Discovery no longer moves engine focus; the system does. Model it.
    system_focused(&world, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
}

/// RM-RECON-001: a Fixed Floating Window (no `AXSize`) must never enter the
/// Window Chain.
///
/// The probe daemon seeds its chain from a named id set before any window
/// facts are read. When that set names a non-resizable window, the old seed
/// put it in a Slot: the chain was one slot long at boot, the first layout pass
/// wrote `AXSize` to it (refused with `AXError(-25200)`), and the reconcile that
/// followed demoted it. The chain length therefore changed mid-case, which is
/// the deterministic RM-RECON-001 failure. A non-resizable window is a Floating
/// Layer member from the first read, never a chain member.
#[test]
fn a_non_resizable_window_never_enters_the_window_chain() {
    let resizable = WindowId(41);
    let fixed = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(1, 2)];
    // The active-Space reader must name the Space the display shows, or the
    // seed would build its chain somewhere the assertions never look.
    world.borrow_mut().space = SpaceId(1);
    let fixed_live = LiveWindow {
        is_resizable: false,
        ..live_window(fixed)
    };
    world.borrow_mut().windows = vec![live_window(resizable), fixed_live];
    world.borrow_mut().spaces =
        HashMap::from([(resizable, vec![SpaceId(1)]), (fixed, vec![SpaceId(1)])]);

    host.seed_restore_probe_windows(&[resizable, fixed]);

    assert_eq!(
        host.spaces.window_ids_for_space(SpaceId(1)),
        vec![
            legacy_surface_to_logical(resizable),
            legacy_surface_to_logical(fixed)
        ],
        "the seed accounts for every named window"
    );
    assert_eq!(
        host.spaces
            .current_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![legacy_surface_to_logical(resizable)],
        "only the resizable window earns a Window Chain slot"
    );
    assert_eq!(
        host.spaces
            .floating_layer_for_space(SpaceId(1))
            .unwrap()
            .order(),
        &[legacy_surface_to_logical(fixed)],
        "a non-resizable window is a Floating Layer member"
    );
    assert_eq!(
        host.spaces
            .slot_profile_for_space(SpaceId(1))
            .unwrap()
            .ratios()
            .len(),
        0,
        "a one-slot chain has no slot ratios to grow"
    );

    // A real seeded Space is laid out next; the fixed window must receive no
    // write, and the chain must not shrink when classification reads it.
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        host.spaces
            .current_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![legacy_surface_to_logical(resizable)],
        "classification keeps the fixed window out of the chain"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == &format!("write:{}", fixed.0)),
        "a non-resizable window is never written by a layout pass"
    );
}

/// The seed's demotion needs a readable fact. A window whose AX element could
/// not be read is a missing fact, not a window saying it cannot tile
/// (ADR-0032), so the seed keeps the chain membership the fixture was built
/// around and the next readable reconcile decides.
#[test]
fn an_unreadable_seed_window_keeps_its_chain_slot() {
    let resizable = WindowId(41);
    let unreadable = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(1, 2)];
    world.borrow_mut().space = SpaceId(1);
    world.borrow_mut().windows = vec![live_window(resizable), live_window(unreadable)];
    world.borrow_mut().spaces = HashMap::from([
        (resizable, vec![SpaceId(1)]),
        (unreadable, vec![SpaceId(1)]),
    ]);
    // Every AX-derived field is a default, the shape a failed element read
    // produces.
    world.borrow_mut().ax_facts_missing.insert(unreadable);

    host.seed_restore_probe_windows(&[resizable, unreadable]);

    assert_eq!(
        host.spaces
            .current_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![
            legacy_surface_to_logical(resizable),
            legacy_surface_to_logical(unreadable)
        ],
        "a seed cannot demote a window on a missing read"
    );
}
