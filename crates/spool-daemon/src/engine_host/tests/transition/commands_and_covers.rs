//! Command-entry animation, closed switches and the covers they keep.

use super::super::*;
use super::flight_and_landing::seed_two_flights;
use crate::test_support_ids::{legacy_logical_to_surface, legacy_surface_to_logical};
use spool_domain::LogicalWindowId;

/// Ticket 06 / ADR-0024: a transition cover is an ordinary stand-in to the
/// existing Space reconciler. If the Spool-owned window ends up on the wrong
/// Space, the same destroy-and-rebuild path dismisses and re-presents it —
/// the transition layer adds no second mechanism.
#[test]
fn a_transition_cover_walks_the_existing_space_mismatch_path() {
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig::default(),
        Box::new(standins.clone()),
    );
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    // The flights are seeded through the real presentation decision (the
    // amended predicate routes only limit-violating targets to the park
    // path), one per managed window; no drain runs before the external
    // fact, so both flights are still in flight when it arrives.
    seed_two_flights(&mut host, &writer, &mut standins, &desktop);
    assert!(
        standins.presented_windows().contains(&LogicalWindowId(1)),
        "precondition: the transition cover is up"
    );
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1001), vec![SpaceId(2)]);
    let events_before_reconcile = diagnostics.events().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    let events = standins.events.borrow().clone();
    let dismiss_at = events
        .iter()
        .position(|event| event.as_str() == "retire:1")
        .expect("the misplaced cover is retired through the presenter");
    assert!(
        events
            .iter()
            .skip(dismiss_at + 1)
            .any(|event| event.as_str() == "present:1"),
        "the same reconciler re-presents the cover in the expected Space"
    );
    let diagnostics_sink = diagnostics.events();
    let reported = diagnostics_sink.borrow();
    for message in [
        "stand-in Space mismatch detected",
        "stand-in Space mismatch dismissed the stand-in",
        "stand-in Space stand-in rebuilt",
    ] {
        assert!(
            reported.iter().any(|event| event.message == message),
            "the destroy-rebuild uses the stand-in-space channel: {message}"
        );
    }
    assert!(
        reported[events_before_reconcile..]
            .iter()
            .all(|event| event.message != "layout transition cancelled"),
        "the transition layer adds no second mismatch mechanism"
    );
}

/// With `layoutTransitionAnimation` off, the same swap writes instantly —
/// closing the switch is a real off, not a downgrade to another animation.
#[test]
fn a_closed_transition_switch_writes_the_swap_instantly() {
    let scenario = scripted_scenario(&[1, 2]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig {
            layout_transition_animation: false,
            ..LayoutConfig::default()
        },
        Box::new(standins.clone()),
    );
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    writer.writes().borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));

    let writes = writer.writes().borrow().clone();
    assert!(
        writes.iter().all(|write| write.kind.is_place()),
        "no park legs on the instant path: {writes:?}"
    );
    assert_eq!(
        writes.iter().filter(|write| write.kind.is_place()).count(),
        2
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no covers on the instant path"
    );
}

/// The ticket-04 entry tracer (insert) under the amended predicate (item
/// #138): every changed window's target holds its own limits, so the insert
/// direct-writes each once with animation intent — the system tweens, no
/// stand-in appears, nothing parks — and the real windows sit at their
/// targets the moment the pass returns (ADR-0042: the decision reads the
/// pass origin, not the entry).
#[test]
fn an_insert_animates_changed_windows_through_standins_and_lands_once() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    // Settle the startup layout so only the insert's writes are observed.
    let _ = host.scheduler.take_for_tick();
    host.drain_transition_completions();
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Insert {
            window_id: LogicalWindowId(3),
            slot: 0,
        }),
        EngineCommandResult::Inserted { outcome: Ok(_) }
    ));

    // Begin: one direct write per changed window with animation intent; no
    // park, no cover, no flight (ADR-0044 §1, 2026-12-03 Amendment).
    let writes = writer.writes().borrow().clone();
    assert!(
        !host.frame_animator.is_empty(),
        "the insert starts frame timelines: {writes:?}"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no stand-in covers a fitting insert"
    );
    assert!(
        host.presentation.is_idle(),
        "the direct-write path needs no presentation state"
    );

    // The real windows already sit at the post-insert layout targets.
    let targets = current_layout_targets(&host);
    settle_frame_animations(&mut host);
    let landed = writer.writes().borrow().clone();
    for (window_id, target) in &targets {
        let last = landed.iter().rev().find(|write| {
            legacy_logical_to_surface(*window_id) == write.window_id && write.kind.is_place()
        });
        if let Some(last) = last {
            assert_eq!(last.frame, Some(*target));
        }
    }
    for (window_id, target) in &targets {
        let live = desktop_state
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == legacy_logical_to_surface(*window_id))
            .unwrap()
            .frame
            .unwrap();
        assert_eq!(live, *target, "the real window sits at its target");
    }
}

/// The ratio shortcut (alt+0/=/- routes to `AdjustLayoutRatio`) animates its
/// changed windows the same way, and the profile is persisted at command time
/// — the persist order is unchanged by the presentation (ticket 04).
#[test]
fn a_ratio_shortcut_animates_changed_windows_and_persists_at_command_time() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-ratio-transition-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config_and_store(
        scenario,
        pinned_transition_mechanism_config(),
        store.clone(),
        Box::new(standins.clone()),
    );
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    host.drain_transition_completions();
    let pre_ratio_frames: BTreeMap<_, _> = desktop_state
        .borrow()
        .windows
        .iter()
        .map(|live| (live.id(), live.frame.unwrap()))
        .collect();
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    // The ratio shortcut is the same Slot Profile apply path as
    // `layout profile set` (EngineCommand::SetSlotProfileRatio): use it to
    // prove the persist ordering for the whole family.
    assert!(matches!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.2
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied
        }
    ));

    // Persist happens at command time, before any write lands: the ratio is
    // already in the store (persist order unchanged — the profile write
    // trails the command's apply, not the animation).
    assert_eq!(
        store.load().profiles[&SpaceId(1)].ratio(0),
        0.2,
        "the profile persisted at command time"
    );

    let targets = current_layout_targets(&host);
    assert!(
        targets.iter().any(|(window_id, target)| *target
            != pre_ratio_frames[&legacy_logical_to_surface(*window_id)]),
        "the ratio change moved at least one window"
    );

    // The amended predicate direct-writes every changed window in the same
    // pass — one animation-intent place each, no park, no cover, no flight
    // (ADR-0044 §1, item #138).
    let writes = writer.writes().borrow().clone();
    assert!(
        !host.frame_animator.is_empty(),
        "the ratio change starts frame timelines"
    );
    assert!(
        writes.iter().all(|write| !write.kind.is_park()),
        "nothing parks on a fitting ratio change: {writes:?}"
    );
    assert!(
        standins.presented_windows().is_empty(),
        "no stand-in covers a fitting ratio change"
    );
    settle_frame_animations(&mut host);
    let landed = writer.writes().borrow().clone();
    for (window_id, target) in &targets {
        let last = landed.iter().rev().find(|write| {
            legacy_logical_to_surface(*window_id) == write.window_id && write.kind.is_place()
        });
        if let Some(last) = last {
            assert_eq!(last.frame, Some(*target));
        }
    }
    for (window_id, target) in &targets {
        let live = desktop_state
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == legacy_logical_to_surface(*window_id))
            .unwrap()
            .frame
            .unwrap();
        if *target != pre_ratio_frames[&legacy_logical_to_surface(*window_id)] {
            assert_eq!(live, *target, "the written window sits at its target");
        }
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// The whole-Space reflow (Slot Profile reset) writes every changed window
/// in the same command pass — one animation-intent place each, no park, no
/// cover (the amended predicate, item #138) — no stagger.
#[test]
fn a_slot_profile_reset_animates_the_whole_space_at_once_without_stagger() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    while !host.presentation.is_idle() {
        host.drain_transition_completions();
    }
    // Drift one window off its slot (what a user drag leaves behind): the
    // reset's reflow must write it back with the rest of the Space.
    {
        let state_ref = desktop_state.borrow_mut();
        let mut state = state_ref;
        let live = state
            .windows
            .iter_mut()
            .find(|live| live.id() == WindowId(1))
            .expect("window 1 exists");
        let slot = live.frame.unwrap();
        live.frame = Some(Rect::new(
            slot.origin.x + 40.0,
            slot.origin.y + 20.0,
            slot.size.width,
            slot.size.height,
        ));
    }
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();
    // The pre-reset live frames: what the reset's pass must move.
    let pre_reset_frames: BTreeMap<_, _> = desktop_state
        .borrow()
        .windows
        .iter()
        .map(|live| (live.id(), live.frame.unwrap()))
        .collect();

    assert!(matches!(
        host.execute(EngineCommand::ResetSlotProfile),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied
        }
    ));

    // The reset writes every changed window in the same command pass: the
    // drifted window's write is among them (spec Q4, ticket 04, item #138).
    let targets = current_layout_targets(&host);
    let changed: BTreeSet<_> = targets
        .iter()
        .filter_map(|(window_id, target)| {
            (pre_reset_frames[&legacy_logical_to_surface(*window_id)] != *target)
                .then_some(*window_id)
        })
        .collect();
    assert!(!changed.is_empty(), "the reset changed at least one window");

    let writes = writer.writes().borrow().clone();
    assert!(
        standins.presented_windows().is_empty(),
        "no cover on a fitting reset: {:?}",
        standins.presented_windows()
    );
    assert!(
        host.presentation.is_idle(),
        "the direct-write path starts no flight"
    );
    let direct: BTreeSet<_> = writes
        .iter()
        .filter(|write| write.kind.is_place())
        .map(|write| legacy_surface_to_logical(write.window_id))
        .collect();
    assert!(
        direct.is_superset(&changed),
        "every changed window wrote in the same pass: {direct:?} vs {changed:?}"
    );
    for (window_id, target) in &targets {
        let live = desktop_state
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == legacy_logical_to_surface(*window_id))
            .unwrap()
            .frame
            .unwrap();
        assert_eq!(live, *target, "the real window sits at its target");
    }
}

/// With the transition switch closed, the insert command writes instantly —
/// every command entry shares the one off switch (ticket 04's equivalence
/// with ticket 02's closed-switch swap test).
#[test]
fn a_closed_transition_switch_writes_the_command_entries_instantly() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig {
            layout_transition_animation: false,
            ..LayoutConfig::default()
        },
        Box::new(standins.clone()),
    );
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();

    // Insert: instant places, no covers.
    assert!(matches!(
        host.execute(EngineCommand::Insert {
            window_id: LogicalWindowId(3),
            slot: 0,
        }),
        EngineCommandResult::Inserted { outcome: Ok(_) }
    ));
    let writes = writer.writes().borrow().clone();
    assert!(
        writes.iter().all(|write| write.kind.is_place()),
        "no park legs on the instant path: {writes:?}"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no covers on the instant path"
    );
    let insert_frames: BTreeMap<_, _> = desktop_state
        .borrow()
        .windows
        .iter()
        .map(|live| (live.id(), live.frame.unwrap()))
        .collect();
    writer.writes().borrow_mut().clear();

    // Ratio: same instant shape.
    assert!(matches!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.2
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied
        }
    ));
    let writes = writer.writes().borrow().clone();
    assert!(
        writes.iter().all(|write| write.kind.is_place()),
        "no park legs on the instant ratio path: {writes:?}"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no covers on the instant ratio path"
    );
    writer.writes().borrow_mut().clear();

    // Profile reset: same instant shape.
    assert!(matches!(
        host.execute(EngineCommand::ResetSlotProfile),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied
        }
    ));
    let writes = writer.writes().borrow().clone();
    assert!(
        writes.iter().all(|write| write.kind.is_place()),
        "no park legs on the instant reset path: {writes:?}"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no covers on the instant reset path"
    );
    let _ = insert_frames;
}

/// A restore write the application refuses leaves the reused proxy cover
/// standing on the preview rect (ADR-0021 / follow-resize ticket 03: the
/// stand-in is the only covering surface until a later pass converges) while
/// the successfully landed sibling's cover is withdrawn, and the refusal is
/// visible in the diagnostics.
#[test]
fn a_refused_restore_keeps_the_preexisting_proxy_cover() {
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let state = scenario.desktop.state();
    state.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(1200.0),
            min_height: Some(100.0),
            ..WindowLimits::unconstrained()
        },
    );
    state.borrow_mut().limits.insert(
        WindowId(2),
        WindowLimits {
            min_width: Some(300.0),
            min_height: Some(100.0),
            ..WindowLimits::unconstrained()
        },
    );
    drop(state);
    let writer = scenario.writer.clone();
    let standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_store_and_standins(
        scenario,
        crate::profile_store::SlotProfileStore::default(),
        Box::new(standins.clone()),
    );
    host.start();
    let start = scripted_first_handle_point(&host);

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 580.0, start.y),
    });
    writer.reject_window(WindowId(1));
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 580.0, start.y),
    });

    assert_eq!(
        standins.presented_windows(),
        vec![LogicalWindowId(1), LogicalWindowId(2)],
        "the refused restore keeps its cover; the sibling landed into the proxy state"
    );
    assert!(
        !standins
            .events
            .borrow()
            .iter()
            .any(|event| event.as_str() == "dismiss:1"),
        "a refused restore never dismisses the pre-existing cover"
    );
    assert!(
        diagnostics
            .events()
            .borrow()
            .iter()
            .any(|event| event.message == "window write refused"),
        "the refusal is visible, never silent"
    );
}

/// The `windowFrameAnimation` key is redefined, not deprecated (ticket 08):
/// Floating Move has no stand-in, so it is the one path that still asks the
/// application to animate.
#[test]
fn a_floating_move_keeps_the_application_animation_switch() {
    let (mut host, world, _, id) = host_with_dialog();
    world.borrow_mut().events.borrow_mut().clear();

    host.window_frame_animation = true;
    assert_eq!(
        host.move_floating(FocusDirection::Right),
        Some(GeometryOutcome::Applied)
    );
    assert!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == &format!("animated-write:{id}", id = id.0)),
        "Floating Move uses the application's animation when the switch is on"
    );

    host.window_frame_animation = false;
    world.borrow_mut().events.borrow_mut().clear();
    assert_eq!(
        host.move_floating(FocusDirection::Left),
        Some(GeometryOutcome::Applied)
    );
    let events = world.borrow().events.borrow().clone();
    assert!(
        events
            .iter()
            .any(|event| event == &format!("write:{}", id.0)),
        "the switch off makes the Floating Move an instant write"
    );
    assert!(
        !events
            .iter()
            .any(|event| event.starts_with("animated-write:")),
        "no animated write with the switch off"
    );
}

#[test]
fn a_space_transition_does_not_make_an_untouched_rule_look_user_overridden() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    let mut fullscreen = scripted_window(2);
    fullscreen.is_full_screen = true;
    desktop.state().borrow_mut().windows.push(fullscreen);
    // A transition reports the leaving Space first, then the visible one.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2), SpaceId(1)]);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(LogicalWindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Deferred)
    );

    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_full_screen = false;
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_ne!(
        host.rule_ledgers
            .decisions
            .get(LogicalWindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::UserOverridden),
        "the leaving Space in a transition is not a user move"
    );
}
