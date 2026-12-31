use super::support::{apply_interactive_layout, fixture, run};
use crate::legacy::layout::{
    LayoutEffect, LayoutMemory, LayoutWindowReason, LayoutWindowStatus, land_transition_window,
    land_transition_window_off_space, preview_interactive_layout,
};
use crate::legacy::{LogicalWindowId, Rect, StandInContent, WindowLimits};

/// The finished timeline's landing: one instant `Unpark` placement, then the
/// cover leaves (ADR-0021: write first, cover second).
#[test]
fn landing_writes_one_unpark_then_withdraws_the_cover() {
    let id = LogicalWindowId(5_200_094);
    let target = Rect::new(200.0, 100.0, 300.0, 200.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();

    let landed = land_transition_window(
        id,
        LayoutEffect::PlaceRealWindow(target),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        500,
        None,
    );

    assert!(landed);
    assert_eq!(
        fixture.state.borrow().writes,
        vec![(id, target)],
        "the landing is one instant Unpark placement"
    );
    assert_eq!(
        fixture.standins.faded.borrow().as_slice(),
        &[(id, 500)],
        "a visible restore fades the stand-in out"
    );
    assert!(
        fixture
            .state
            .borrow()
            .intents
            .iter()
            .any(|(window, intent)| *window == id
                && matches!(intent.kind, crate::legacy::WriteKind::Unpark { .. })),
        "the landing write is an explicit Unpark"
    );
    assert!(fixture.standins.dismissals.borrow().contains(&id));
    assert_eq!(
        memory.last_applied[&id],
        LayoutEffect::PlaceRealWindow(target)
    );
}

/// A landing for a window whose Space is no longer visible (ticket 06)
/// issues the same single `Unpark` landing through the off-Space locator:
/// `AXWindows` does not list a background Space's windows, so the ordinary
/// entry could not reach it. The cover still leaves after the write (ADR-0021 order)
/// and the remembered effect records the target.
#[test]
fn an_off_space_landing_writes_one_unpark_through_the_off_space_locator() {
    let id = LogicalWindowId(5_200_096);
    let target = Rect::new(200.0, 100.0, 300.0, 200.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();

    let landed = land_transition_window_off_space(
        id,
        LayoutEffect::PlaceRealWindow(target),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        None,
    );

    assert!(landed);
    assert_eq!(
        fixture.state.borrow().writes,
        vec![(id, target)],
        "the landing is one instant Unpark placement"
    );
    let intents = fixture.state.borrow().intents.clone();
    assert!(
        intents.iter().any(|(window, intent)| *window == id
            && matches!(intent.kind, crate::legacy::WriteKind::Unpark { .. })),
        "the landing is an explicit Unpark: {intents:?}"
    );
    assert!(
        intents.iter().all(|(window, intent)| *window != id
            || !matches!(intent.kind, crate::legacy::WriteKind::Park { .. })),
        "the landing no longer issues a pre-park leg: {intents:?}"
    );
    assert!(fixture.standins.dismissals.borrow().contains(&id));
    assert_eq!(
        memory.last_applied[&id],
        LayoutEffect::PlaceRealWindow(target)
    );
}

/// A refused landing keeps the cover up and diagnoses both the refusal
/// and the retained state; the remembered effect stays untouched so the
/// next reconcile converges (ticket 04 semantics).
#[test]
fn a_refused_landing_retains_the_cover_with_diagnostics() {
    let id = LogicalWindowId(5_200_095);
    let target = Rect::new(200.0, 100.0, 300.0, 200.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    fixture.state.borrow_mut().reject_writes = true;

    let landed = land_transition_window(
        id,
        LayoutEffect::PlaceRealWindow(target),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        500,
        None,
    );

    assert!(!landed);
    let messages: Vec<_> = fixture
        .diagnostics
        .events
        .borrow()
        .iter()
        .map(|event| event.message.clone())
        .collect();
    assert!(
        messages.contains(&"window write refused".to_string()),
        "{messages:?}"
    );
    assert!(
        messages.contains(&"transition landing retained until reconcile converges".to_string()),
        "{messages:?}"
    );
    assert!(fixture.standins.dismissals.borrow().is_empty());
    assert!(!memory.last_applied.contains_key(&id));
}

/// The background-Space landing shares the refusal semantics: a rejected
/// off-Space write keeps the cover up, records nothing, and never reports
/// the target as written (ticket 04). This replaces the earlier
/// field-echo test for the interrupt struct, which asserted only the
/// values it had just assigned instead of driving production code.
#[test]
fn a_refused_off_space_landing_retains_the_cover_with_diagnostics() {
    let id = LogicalWindowId(5_200_094);
    let target = Rect::new(200.0, 100.0, 300.0, 200.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    fixture.state.borrow_mut().reject_writes = true;

    let landed = land_transition_window_off_space(
        id,
        LayoutEffect::PlaceRealWindow(target),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        None,
    );

    assert!(!landed, "a refused write is not a landing");
    let messages: Vec<_> = fixture
        .diagnostics
        .events
        .borrow()
        .iter()
        .map(|event| event.message.clone())
        .collect();
    assert!(
        messages.contains(&"window write refused".to_string()),
        "{messages:?}"
    );
    assert!(
        messages.contains(&"transition landing retained until reconcile converges".to_string()),
        "{messages:?}"
    );
    assert!(
        fixture.standins.dismissals.borrow().is_empty(),
        "the cover stays until reconcile converges"
    );
    assert!(
        !memory.last_applied.contains_key(&id),
        "a refused landing records no target"
    );
}

/// A container crossing its minimum constraint must preview the same
/// Snapshot Proxy the landing presents — the three-state decision is part
/// of the shared pass, not landing-only logic.
#[test]
fn preview_traversal_matches_the_landing_when_a_window_crosses_into_a_proxy() {
    let id = LogicalWindowId(5_200_050);
    let mut fixture = fixture(
        id,
        WindowLimits {
            min_width: Some(600.0),
            min_height: Some(100.0),
            ..WindowLimits::unconstrained()
        },
    );
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);
    fixture.screen = Rect::new(0.0, 0.0, 500.0, 800.0);

    fixture.state.borrow_mut().events.clear();
    let preview = preview_interactive_layout(&fixture.tree, fixture.screen, &memory);

    assert!(fixture.state.borrow().events.is_empty());
    let entry = &preview.entries[0];
    assert_eq!(entry.window_id, id);
    assert!(entry.changed);
    let LayoutEffect::SnapshotProxy { proxy_rect, .. } = entry.effect else {
        panic!(
            "shrunken container must preview as a snapshot proxy, got {:?}",
            entry.effect
        );
    };

    let report = apply_interactive_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );

    assert_eq!(report.written_windows, vec![id]);
    assert!(
        fixture
            .standins
            .presentations
            .borrow()
            .iter()
            .any(|(window_id, rect, content)| {
                *window_id == id
                    && *rect == proxy_rect
                    && matches!(content, StandInContent::Snapshot(None))
            }),
        "landing must present the preview proxy rect {proxy_rect:?}"
    );
    // The landing's real-window action for a proxy crossing is the
    // offscreen park under the cover (ADR-0021); the preview predicted the
    // same park target as the effect's frame.
    assert_eq!(entry.effect.frame(), entry.transition.to);
    let status = &report.window_results[0].status;
    assert_eq!(
        status,
        &LayoutWindowStatus::Written(if entry.had_previous {
            LayoutWindowReason::TargetChanged
        } else {
            LayoutWindowReason::InitialTarget
        })
    );
}

/// A window resting in the proxy state must cross back out through the
/// same shared pass (follow-resize ticket 03): the preview predicts the
/// restoring place from the cached facts, and the landing writes exactly
/// that real frame before dismissing the stand-in (ADR-0021).
#[test]
fn preview_traversal_matches_the_landing_when_a_window_crosses_out_of_a_proxy() {
    let id = LogicalWindowId(5_200_051);
    let mut fixture = fixture(
        id,
        WindowLimits {
            min_width: Some(600.0),
            min_height: Some(100.0),
            ..WindowLimits::unconstrained()
        },
    );
    let mut memory = LayoutMemory::default();
    // Park first: a shrunken screen pushes the container under the window's
    // minimum, so the settled pass leaves the window in the proxy state.
    fixture.screen = Rect::new(0.0, 0.0, 500.0, 800.0);
    run(&mut fixture, &mut memory);
    assert!(
        fixture
            .standins
            .presentations
            .borrow()
            .iter()
            .any(|(window_id, _, _)| *window_id == id),
        "the settled pass covered the shrunken window with a stand-in"
    );
    assert!(
        memory
            .last_applied
            .get(&id)
            .is_some_and(|effect| matches!(effect, LayoutEffect::SnapshotProxy { .. })),
        "the window rests in the proxy state before the drag"
    );

    // Drag back out: the full-width container is over the minimum again,
    // so the shared pass must preview a restoring place ...
    fixture.screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    fixture.state.borrow_mut().events.clear();
    let presentations_before = fixture.standins.presentations.borrow().len();
    let preview = preview_interactive_layout(&fixture.tree, fixture.screen, &memory);
    assert!(fixture.state.borrow().events.is_empty());
    assert_eq!(
        fixture.standins.presentations.borrow().len(),
        presentations_before,
        "the preview never presents"
    );
    let entry = &preview.entries[0];
    assert_eq!(entry.window_id, id);
    assert!(entry.changed);
    let LayoutEffect::PlaceRealWindow(frame) = entry.effect else {
        panic!(
            "a proxy crossing back over its minimum must preview a place, got {:?}",
            entry.effect
        );
    };

    // ... and the landing must write exactly that real frame and only
    // then dismiss the stand-in (ADR-0021): write event precedes dismissal.
    fixture.state.borrow_mut().writes.clear();
    let report = apply_interactive_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );
    assert_eq!(report.written_windows, vec![id]);
    assert_eq!(
        fixture.standins.faded.borrow().as_slice(),
        &[(id, 500)],
        "the direct-write restore fades the stand-in out"
    );
    // Item #164: the unpark arm moves the parked window off screen at the
    // landing size, then the placement writes the real frame; only then does
    // the stand-in retreat.
    let parked_at = crate::legacy::layout::calculate_offscreen_rect(
        frame.size,
        fixture.screen,
        fixture.tree.config.offscreen_corner,
    );
    assert_eq!(
        fixture.state.borrow().writes,
        vec![(id, parked_at), (id, frame)],
        "the park resize never happens where the user can see it"
    );
    assert_eq!(
        fixture.state.borrow().events.as_slice(),
        [
            format!("write:{}", id.0),
            format!("write:{}", id.0),
            format!("standin:dismiss:{}", id.0)
        ],
        "the real frame lands before the stand-in retreats"
    );
    assert_eq!(
        memory.last_applied.get(&id),
        Some(&LayoutEffect::PlaceRealWindow(frame)),
        "the restore is remembered, so the next pass converges"
    );
}

/// A restore write the application refuses leaves the pre-existing proxy
/// stand-in covering the container (ADR-0021: the stand-in is the only
/// covering surface until a later pass converges) and the remembered
/// proxy effect intact, so the next pass retries the same restore.
#[test]
fn a_refused_restore_write_leaves_the_proxy_standin_covering() {
    let id = LogicalWindowId(5_200_052);
    let mut fixture = fixture(
        id,
        WindowLimits {
            min_width: Some(600.0),
            min_height: Some(100.0),
            ..WindowLimits::unconstrained()
        },
    );
    let mut memory = LayoutMemory::default();
    fixture.screen = Rect::new(0.0, 0.0, 500.0, 800.0);
    run(&mut fixture, &mut memory);
    fixture.screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    fixture.state.borrow_mut().rejected_window = Some(id);
    fixture.state.borrow_mut().events.clear();

    let report = apply_interactive_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );

    assert!(matches!(
        report.window_results[0].status,
        LayoutWindowStatus::Rejected {
            reason: LayoutWindowReason::WriteRefused,
            ..
        }
    ));
    assert_eq!(
        fixture.state.borrow().events.len(),
        1,
        "only the refused write"
    );
    assert!(
        fixture
            .standins
            .dismissals
            .borrow()
            .last()
            .is_none_or(|dismissed| *dismissed != id),
        "a refused restore must not dismiss the stand-in"
    );
    assert!(
        memory
            .last_applied
            .get(&id)
            .is_some_and(|effect| matches!(effect, LayoutEffect::SnapshotProxy { .. })),
        "the refused restore leaves the remembered proxy effect for the next pass"
    );
}

/// Off-Space landing hides the cover immediately even with the fade configured.
#[test]
fn off_space_landing_hides_immediately_without_fading() {
    let id = LogicalWindowId(5_200_097);
    let target = Rect::new(200.0, 100.0, 300.0, 200.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();

    let landed = land_transition_window_off_space(
        id,
        LayoutEffect::PlaceRealWindow(target),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        None,
    );

    assert!(landed);
    assert!(fixture.standins.faded.borrow().is_empty());
    assert!(fixture.standins.dismissals.borrow().contains(&id));
}

/// A parked real window (offscreen) is not a visible restore and never fades.
#[test]
fn parked_real_window_effect_dismisses_immediately() {
    let id = LogicalWindowId(5_200_098);
    let offscreen = Rect::new(-1000.0, -1000.0, 300.0, 200.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();

    let landed = land_transition_window(
        id,
        LayoutEffect::ParkedRealWindow {
            offscreen_rect: offscreen,
        },
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        500,
        None,
    );

    assert!(landed);
    assert!(fixture.standins.faded.borrow().is_empty());
    assert!(fixture.standins.dismissals.borrow().contains(&id));
}

/// A zero fade duration keeps the historical immediate hide on a visible restore.
#[test]
fn zero_fade_duration_dismisses_immediately() {
    let id = LogicalWindowId(5_200_099);
    let target = Rect::new(200.0, 100.0, 300.0, 200.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();

    let landed = land_transition_window(
        id,
        LayoutEffect::PlaceRealWindow(target),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        0,
        None,
    );

    assert!(landed);
    assert!(fixture.standins.faded.borrow().is_empty());
    assert!(fixture.standins.dismissals.borrow().contains(&id));
}
