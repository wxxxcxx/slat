use super::*;

/// Ticket 05's event-storm defense: a reconcile with no geometry change calls
/// no stand-in present at all. The effect-skip keeps every window out of the
/// changed set, so the animation layer is zero-cost on a converged desktop.
#[test]
fn a_converged_manual_reconcile_presents_nothing() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig::default(),
        Box::new(standins.clone()),
    );
    host.start();
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        standins.presentations.borrow().is_empty(),
        "no geometry change, no cover: the changed set is empty"
    );
    assert!(standins.presented_windows().is_empty());
    let writes = writer.writes().borrow().clone();
    assert!(
        writes.iter().all(|write| {
            write.kind != spool_testkit::ScriptedWriteKind::Park
                && write.kind != spool_testkit::ScriptedWriteKind::Place
        }),
        "no window movement either: {writes:?}"
    );
}

/// Reconcile only lays out the visible Spaces: a window on an invisible Space
/// is never covered, parked or written, even when its live frame is drifted.
///
/// The scripted desktop's own display-Space filter would hide that window
/// before the engine ever decides, so this test disables it: the window really
/// enters the pass and the engine's Visible Space boundary is what keeps it
/// untouched. The visible-Space arm is the control: the same drift there does
/// animate, so the invisible arm's silence is the engine's decision rather
/// than a harness that never looks at the window.
#[test]
fn a_manual_reconcile_leaves_an_invisible_spaces_window_untouched() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    {
        let mut state = desktop_state.borrow_mut();
        state.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
        state.ignore_display_space_filter = true;
    }
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig::default(),
        Box::new(standins.clone()),
    );
    host.start();

    // Drift the background Space's window: if it were laid out it would animate.
    drift_scripted_window(&desktop_state, WindowId(2), 80.0);
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        standins
            .presentations
            .borrow()
            .iter()
            .all(|(window_id, _, _)| *window_id != WindowId(2)),
        "an invisible Space's window gets no stand-in action: {:?}",
        standins.presentations.borrow()
    );
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .all(|write| write.window_id != WindowId(2)),
        "and no write: {:?}",
        writer.writes().borrow()
    );

    // Control arm: the same drift on a visible Space's window is laid out.
    // Ticket 04: the fitting correction rides the direct-write route — one
    // system-tween Place, no cover, no park (ADR-0044 §1).
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    desktop_state.borrow_mut().ignore_display_space_filter = true;
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig::default(),
        Box::new(standins.clone()),
    );
    host.start();

    drift_scripted_window(&desktop_state, WindowId(2), -80.0);
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| {
            write.window_id == WindowId(2) && write.kind == spool_testkit::ScriptedWriteKind::Place
        })
        .collect();
    assert_eq!(
        places.len(),
        1,
        "a visible Space's drifted window writes once (control arm): {:?} writes {:?}",
        standins.presentations.borrow(),
        writes
    );
    assert!(
        writes
            .iter()
            .all(|write| write.kind != spool_testkit::ScriptedWriteKind::Park),
        "the fitting correction never parks: {writes:?}"
    );
    assert!(
        standins
            .presentations
            .borrow()
            .iter()
            .all(|(window_id, _, _)| *window_id != WindowId(2)),
        "the fitting correction never covers: {:?}",
        standins.presentations.borrow()
    );
    assert!(
        host.echo_ledger
            .round_state(WindowId(2))
            .expect("the write armed an echo round")
            .exempt_tween,
        "the animation-intent write arms the tween exemption"
    );
}

#[test]
fn engine_loop_status_includes_dirty_reason_counts_and_completed_reconciles() {
    let mut host = host();
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowVanished);
    host.on_tick();

    let status = host.engine_loop_status(spool_ipc::EngineLoopStatus {
        target_hz: 60,
        actual_hz: 59.0,
        completed_loops: 10,
        overrun_loops: 0,
        last_frame_milliseconds: 1.0,
        max_frame_milliseconds: 2.0,
        max_frame_milliseconds_scope: "daemonLifetime".into(),
        dirty_reason_counts: Default::default(),
        completed_reconciles: 0,
    });

    assert_eq!(status.dirty_reason_counts.get("windowAppeared"), Some(&2));
    assert_eq!(status.dirty_reason_counts.get("windowVanished"), Some(&1));
    assert_eq!(status.completed_reconciles, 1);
}

#[test]
fn manual_reconcile_corrects_geometry_before_returning_ran() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let leaf_id = current_view(&host.engine)
        .spine_tree()
        .find_leaf(WindowId(1))
        .unwrap()
        .0;
    let expected = current_view(&host.engine)
        .spine_tree()
        .compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&leaf_id];
    let displaced = Rect::new(
        expected.origin.x + 120.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), displaced);
    let writes_before = world.borrow().writes;

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(world.borrow().frames[&WindowId(1)], expected);
    assert_eq!(world.borrow().writes, writes_before + 1);
}

#[test]
fn manual_reconcile_on_a_converged_scripted_desktop_writes_nothing_and_preserves_chain_profile_and_focus()
 {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.32,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let chain_before = current_view(&host.engine).window_chain().clone();
    let profile_before = current_view(&host.engine).slot_profile().clone();
    let focus_before = host.engine.focus_owner();
    writer.writes().borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(writer.writes().borrow().is_empty());
    assert_eq!(current_view(&host.engine).window_chain(), &chain_before);
    assert_eq!(current_view(&host.engine).slot_profile(), &profile_before);
    assert_eq!(host.engine.focus_owner(), focus_before);
}

#[test]
fn repeated_scripted_reconcile_has_zero_window_writes() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    writer.writes().borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        writer.writes().borrow().is_empty(),
        "repeated reconcile must not rewrite windows already at their target frames"
    );
}

/// A pass that could not read the display inventory read no membership fact,
/// so it is not a completed reconcile. Counting it would tell the user the
/// engine had converged while it is still retrying (ADR-0032 constraint 3).
/// The stable display failure still must not leave a membership retry mark:
/// the display/Space event sources own it.
#[test]
fn a_tick_without_a_readable_display_inventory_does_not_count_a_completed_reconcile() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;

    world.borrow_mut().fail_displays = true;
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles, completed_before,
        "a pass that read no membership fact is not a completed reconcile"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "visible display Spaces unreadable"),
        "the unreadable inventory is still diagnosed: {:?}",
        diagnostics.0.borrow()
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a stable display inventory failure must not schedule a membership retry"
    );
}

/// The complementary half: an unreadable membership read is a pass the engine
/// must retry, and it also must not count as completed.
#[test]
fn a_tick_with_unreadable_membership_facts_does_not_count_a_completed_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;

    world.borrow_mut().fail_windows = true;
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles, completed_before,
        "an unfinished pass is not a completed reconcile"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::ReconcileFactsUnreadable)),
        "an unreadable membership read still schedules the retry"
    );

    world.borrow_mut().fail_windows = false;
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles,
        completed_before + 1,
        "a readable pass counts"
    );
}

/// One Space's unreadable membership leaves the pass unfinished even though a
/// sibling Space was readable and still reconciled: the user must not be told
/// the whole pass converged, and the failed Space still owns the retry.
#[test]
fn a_tick_that_reads_only_some_visible_spaces_does_not_count_a_completed_reconcile() {
    let readable = WindowId(41);
    let unreadable = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(readable), live_window(unreadable)];
    world.borrow_mut().spaces =
        HashMap::from([(readable, vec![SpaceId(1)]), (unreadable, vec![SpaceId(2)])]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;
    let target = world.borrow().frames[&readable];

    world
        .borrow_mut()
        .frames
        .insert(readable, Rect::new(20.0, 40.0, 300.0, 220.0));
    world.borrow_mut().fail_windows_for_display = Some(DisplayId("right".into()));
    host.on_window_fact(WindowFactChange::Vanished(unreadable));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles, completed_before,
        "a pass that read only some Spaces is not a completed reconcile"
    );
    assert_eq!(
        world.borrow().frames.get(&readable).copied(),
        Some(target),
        "the readable Space still reconciles its membership and layout"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::ReconcileFactsUnreadable)),
        "the unreadable Space still owns the retry"
    );
}

/// Manual Reconcile must not answer `ran` when the membership read failed.
/// The failed pass is deferred, not dropped: the scheduler keeps a retry mark
/// so the next engine loop re-reads through the snapshot gate, and the caller
/// is told the reconcile is retrying.
#[test]
fn manual_reconcile_retries_when_membership_facts_are_unreadable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();

    // Displace a window so a completed reconcile would have to write it.
    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(20.0, 40.0, 300.0, 220.0));
    world.borrow().events.borrow_mut().clear();
    world.borrow_mut().fail_windows = true;
    let reconciles_before = host.completed_reconciles;

    assert_eq!(
        host.request_reconcile(),
        ManualReconcileOutcome::Retrying,
        "an unreadable membership must not be reported as a completed reconcile"
    );
    assert_eq!(
        host.completed_reconciles, reconciles_before,
        "an unfinished pass must not count as a completed reconcile"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "write:1"),
        "no layout may run for a Space whose membership facts could not be read"
    );

    let mark = host
        .scheduler
        .take_for_tick()
        .expect("an incomplete manual reconcile must schedule the retry");
    assert!(mark.contains(spool_domain::DirtyReason::ReconcileFactsUnreadable));
    host.scheduler.requeue_for_tick(mark);

    world.borrow_mut().fail_windows = false;
    let retry_baseline = host.completed_reconciles;
    host.on_tick();
    assert_eq!(host.completed_reconciles, retry_baseline + 1);
    assert!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "write:1" || event == "animated-write:1"),
        "the retry reconciles membership and writes the displaced window"
    );
}

/// A Manual Reconcile that cannot read the display inventory never read a
/// membership fact either: it reports `Retrying` and leaves the completion
/// count alone, without scheduling a membership retry the stable display
/// failure does not own.
#[test]
fn manual_reconcile_without_a_readable_display_inventory_stays_retrying_and_uncounted() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;

    world.borrow_mut().fail_displays = true;

    assert_eq!(
        host.request_reconcile(),
        ManualReconcileOutcome::Retrying,
        "a pass that read no membership fact did not finish"
    );
    assert_eq!(
        host.completed_reconciles, completed_before,
        "an unfinished pass must not count as a completed reconcile"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the stable display failure must not leave a membership retry mark"
    );
}
