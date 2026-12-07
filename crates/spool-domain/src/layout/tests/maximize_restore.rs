//! Restoring a Maximize target that entered its mode behind a stand-in or
//! parked offscreen.

use super::support::fixture;
use crate::layout::{
    LayoutEffect, LayoutMemory, LayoutWindowReason, LayoutWindowStatus, apply_maximize_layout,
    maximize_target_rect,
};
use crate::{Rect, WindowId, WindowLimits};
use std::collections::BTreeMap;

#[test]
fn maximize_entry_restores_a_proxy_target_and_hands_its_cover_to_the_landing_check() {
    let id = WindowId(5_400_703);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    let proxy_rect = Rect::new(500.0, 400.0, 640.0, 480.0);
    let offscreen_rect = crate::layout::calculate_offscreen_rect(
        crate::Size::new(640.0, 480.0),
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    let mut memory = LayoutMemory::default();
    memory.record_applied(
        id,
        LayoutEffect::SnapshotProxy {
            proxy_rect,
            offscreen_rect,
            target_aspect_ratio: 4.0 / 3.0,
            best_capture_size: crate::Size::new(640.0, 480.0),
        },
    );
    fixture.state.borrow_mut().events.clear();
    let mut parked_return_frames = BTreeMap::new();

    // The record's flags are the entry truth; Layout Memory alone must restore
    // the target too, because a retry writes the record once.
    let report = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            target_was_proxy: false,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );

    let expected = maximize_target_rect(screen, fixture.tree.config.space_padding.largest_inset());
    assert_eq!(fixture.state.borrow().windows[&id].frame, Some(expected));
    // Restore, then enlarge: the real frame is raised over the cover before the
    // target write lands. The cover itself stays for one frame — the same
    // landing check every dismissed Maximize cover goes through — so the
    // pass reports the dismissal instead of dropping the cover from here.
    assert_eq!(fixture.standins.reveals.borrow().as_slice(), [id]);
    assert!(
        fixture.standins.dismissals.borrow().is_empty(),
        "the cover lands from the engine loop's live-fact check"
    );
    assert_eq!(report.standin_dismissals.as_slice(), [id]);
    assert_eq!(
        fixture.state.borrow().events,
        vec![
            "read:limits:5400703".to_string(),
            format!("standin:reveal:{}", id.0),
            format!("write:{}", id.0),
        ],
        "reveal precedes the target write"
    );
    assert_eq!(
        report
            .window_results
            .first()
            .map(|result| result.status.clone()),
        Some(LayoutWindowStatus::Written(
            LayoutWindowReason::TargetChanged
        ))
    );
    assert!(!memory.parks_real_window(id));
    assert_eq!(
        memory.last_applied.get(&id),
        Some(&LayoutEffect::PlaceRealWindow(expected))
    );
}

#[test]
fn maximize_entry_unparks_a_target_an_earlier_layout_parked() {
    let id = WindowId(5_400_704);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    let offscreen_rect = crate::layout::calculate_offscreen_rect(
        crate::Size::new(640.0, 480.0),
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    let mut memory = LayoutMemory::default();
    memory.record_applied(id, LayoutEffect::ParkedRealWindow { offscreen_rect });
    fixture.state.borrow_mut().events.clear();
    let mut parked_return_frames = BTreeMap::new();

    let report = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            target_was_proxy: false,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );

    let expected = maximize_target_rect(screen, fixture.tree.config.space_padding.largest_inset());
    assert_eq!(
        fixture.state.borrow().windows[&id].frame,
        Some(expected),
        "a parked target is restored onto the Maximize frame, not left offscreen"
    );
    assert!(
        fixture.standins.reveals.borrow().is_empty(),
        "a parked target has no cover to raise over"
    );
    assert_eq!(report.writes, 1);
    assert_eq!(
        report
            .window_results
            .first()
            .map(|result| result.status.clone()),
        Some(LayoutWindowStatus::Written(
            LayoutWindowReason::TargetChanged
        ))
    );
    assert!(!memory.parks_real_window(id));
}

#[test]
fn maximize_entry_restores_a_recorded_proxy_target_and_stops_rewriting_it() {
    let id = WindowId(5_400_705);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    let offscreen_rect = crate::layout::calculate_offscreen_rect(
        crate::Size::new(640.0, 480.0),
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    // The record alone holds the cover fact here: Layout Memory already lost
    // the proxy, which is exactly what a second Maximize pass sees.
    let mut memory = LayoutMemory::default();
    memory.record_applied(id, LayoutEffect::ParkedRealWindow { offscreen_rect });
    let mut parked_return_frames = BTreeMap::new();

    let first = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            target_was_proxy: true,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );
    let expected = maximize_target_rect(screen, fixture.tree.config.space_padding.largest_inset());
    assert_eq!(fixture.state.borrow().windows[&id].frame, Some(expected));
    assert_eq!(fixture.standins.reveals.borrow().as_slice(), [id]);
    assert_eq!(first.standin_dismissals.as_slice(), [id]);

    // A later pass of the same mode must see a restored target, not a window
    // that still owes a restore: the record's flag lives for the whole mode.
    fixture.state.borrow_mut().events.clear();
    let second = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            target_was_proxy: true,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );
    assert_eq!(
        second.writes, 0,
        "an already restored target is not rewritten"
    );
    assert_eq!(fixture.standins.reveals.borrow().as_slice(), [id]);
    assert_eq!(
        second
            .window_results
            .first()
            .map(|result| result.status.clone()),
        Some(LayoutWindowStatus::Skipped(
            LayoutWindowReason::AlreadyAtTarget
        ))
    );
}

#[test]
fn maximize_entry_keeps_the_cover_when_the_restore_write_is_refused() {
    let id = WindowId(5_400_706);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    fixture.state.borrow_mut().rejected_window = Some(id);
    let offscreen_rect = crate::layout::calculate_offscreen_rect(
        crate::Size::new(640.0, 480.0),
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    let mut memory = LayoutMemory::default();
    memory.record_applied(
        id,
        LayoutEffect::SnapshotProxy {
            proxy_rect: Rect::new(500.0, 400.0, 640.0, 480.0),
            offscreen_rect,
            target_aspect_ratio: 4.0 / 3.0,
            best_capture_size: crate::Size::new(640.0, 480.0),
        },
    );
    let mut parked_return_frames = BTreeMap::new();

    let report = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            target_was_proxy: true,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );

    // A refused restore is diagnosed and the cover stays up: the real window
    // never moved, so nothing may be revealed in its place (fail closed).
    assert_eq!(report.errors, 1);
    assert_eq!(
        report
            .window_results
            .first()
            .map(|result| result.status.clone()),
        Some(LayoutWindowStatus::Rejected {
            reason: LayoutWindowReason::WriteRefused,
            error: "synthetic refusal".to_string(),
        })
    );
    assert!(
        report.standin_dismissals.is_empty(),
        "the cover is not handed on"
    );
    assert!(memory.parks_real_window(id), "the window is still parked");
}
