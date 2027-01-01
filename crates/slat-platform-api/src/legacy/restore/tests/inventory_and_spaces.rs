use super::super::RestoreService;
use super::support::{OFFSCREEN, VISIBLE, fake, managed_and_parked};
use crate::legacy::{DisplayId, DisplayInfo, LogicalWindowId, Rect, SpaceId, SpaceInfo, SpaceType};
use slat_core::{RESTORE_SIZE, centered, frame_is_visible};
use std::time::Duration;

#[test]
fn restore_retries_an_inventory_read_invalidated_by_the_snapshot() {
    let windows = [(10, 1), (11, 1)];
    let (desktop, writer, diagnostics, _) = fake(&windows, &[], 2, 1);
    let (managed, parked) = managed_and_parked(&windows);

    let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .graceful_restore(&managed, &parked);

    assert_eq!(unrestored, 0);
    assert!(
        !diagnostics
            .events()
            .iter()
            .any(|event| event.message == "restore window enumeration failed"),
        "a retry that succeeds is not a failure"
    );
    assert!(
        desktop
            .0
            .lock()
            .unwrap()
            .frames
            .values()
            .all(|frame| frame_is_visible(*frame, &[VISIBLE]))
    );
}

/// The shared snapshot can answer from a generation captured before the
/// park writes, so its `cg_bounds` can still show an onscreen frame for a
/// window the engine has since written offscreen. Candidacy follows the
/// WindowServer frame — the generation-free compositor truth the landing
/// verdict already trusts — not the snapshot, or the pass reports a clean
/// quit while the window stays parked offscreen.
#[test]
fn a_stale_snapshot_cg_frame_does_not_hide_an_offscreen_window_from_the_plan() {
    let windows = [(10, 1)];
    let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
    {
        let mut world = desktop.0.lock().unwrap();
        // The snapshot generation predates the write that parked the
        // window: its cg_bounds still show the frame the WindowServer has
        // since replaced with the parked one.
        world.windows[0].cg_bounds = Some(VISIBLE);
        world.frames.insert(LogicalWindowId(10), OFFSCREEN);
    }
    let managed = vec![LogicalWindowId(10)];

    let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .graceful_restore(&managed, &[]);

    assert_eq!(unrestored, 0);
    assert_eq!(
        desktop.0.lock().unwrap().writes.len(),
        1,
        "the offscreen window is a candidate even though the snapshot still shows it on screen"
    );
    let frame = desktop.0.lock().unwrap().frames[&LogicalWindowId(10)];
    assert!(
        frame_is_visible(frame, &[VISIBLE]),
        "the window the snapshot wrongly called onscreen is restored: {frame:?}"
    );
}

/// The restore target comes from the same ownership rule as presentation
/// and the dump (ADR-0035). `left` merely lists the window's background
/// Space; `right` shows it. The deleted "first display that lists it"
/// scan centred this window on `left`.
#[test]
fn a_background_space_restores_onto_the_display_that_owns_it() {
    let windows = [(10, 1)];
    let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
    let left = Rect::new(0.0, 25.0, 1000.0, 700.0);
    let right = Rect::new(1000.0, 25.0, 1200.0, 800.0);
    {
        let mut world = desktop.0.lock().unwrap();
        world.spaces.insert(LogicalWindowId(10), vec![SpaceId(2)]);
        // The default fake frame overlaps the right display; move it well
        // past both so the restore pass sees an offscreen window.
        let far_away = Rect::new(2600.0, 100.0, 500.0, 400.0);
        world.windows[0].cg_bounds = Some(far_away);
        world.frames.insert(LogicalWindowId(10), far_away);
        world.displays = Some(vec![
            DisplayInfo {
                id: DisplayId("left".into()),
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                visible_frame: left,
                menu_bar_height: 25.0,
                spaces: Some(vec![
                    SpaceInfo {
                        id: SpaceId(1),
                        kind: SpaceType::UserDesktop,
                    },
                    SpaceInfo {
                        id: SpaceId(2),
                        kind: SpaceType::UserDesktop,
                    },
                ]),
                current_space: Some(SpaceId(1)),
                name: "Left".into(),
                is_active: false,
            },
            DisplayInfo {
                id: DisplayId("right".into()),
                frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
                visible_frame: right,
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(2),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(2)),
                name: "Right".into(),
                is_active: true,
            },
        ]);
    }
    let managed = vec![LogicalWindowId(10)];

    let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .graceful_restore(&managed, &[]);

    assert_eq!(unrestored, 0);
    let frame = desktop.0.lock().unwrap().frames[&LogicalWindowId(10)];
    assert_eq!(frame, centered(RESTORE_SIZE, right));
    assert!(
        !frame_is_visible(frame, &[left]),
        "the window is not restored onto the display that only lists its Space: {frame:?}"
    );
}

#[test]
fn an_unreadable_inventory_still_restores_parked_windows_and_counts_failures() {
    // More failures than retries: the inventory never becomes readable.
    let windows = [(10, 1), (20, 2)];
    let (desktop, writer, diagnostics, _) = fake(&windows, &[10, 20], 10, 1);
    let (managed, parked) = managed_and_parked(&windows);

    let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .graceful_restore(&managed, &parked);

    assert_eq!(
        unrestored, 3,
        "the failed inventory read counts too: every refused parked window plus one incomplete pass"
    );
    assert_eq!(
        desktop.0.lock().unwrap().writes.len(),
        2,
        "the engine's own parked windows are still attempted without the inventory"
    );
    assert!(
        diagnostics
            .events()
            .iter()
            .any(|event| event.message == "restore window enumeration failed"),
        "the read failure is still diagnosed"
    );
}

#[test]
fn an_unreadable_inventory_can_still_restore_parked_windows_cleanly() {
    let windows = [(10, 1)];
    let (desktop, writer, diagnostics, _) = fake(&windows, &[], 10, 1);
    let (managed, parked) = managed_and_parked(&windows);

    let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .graceful_restore(&managed, &parked);

    assert_eq!(
        unrestored, 1,
        "the parked window landed, but the unreadable inventory is still one unfinished pass"
    );
    assert!(frame_is_visible(
        desktop.0.lock().unwrap().frames[&LogicalWindowId(10)],
        &[VISIBLE]
    ));
}

/// A pass that could not enumerate cannot claim it restored everything:
/// managed windows may still be offscreen and unknown to the pass, and a
/// parked window that "landed" is only a readback, not a complete plan.
/// The failed read itself must therefore count toward `unrestored`, even
/// when no parked window was refused (ADR-0032 — a failed read is not
/// "nothing left to restore").
#[test]
fn an_unreadable_inventory_is_never_a_clean_restore_pass() {
    let windows = [(10, 1), (20, 2), (30, 3)];
    let (desktop, writer, diagnostics, _) = fake(&windows, &[], 10, 1);
    let (managed, _) = managed_and_parked(&windows);

    let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .graceful_restore(&managed, &[]);

    assert!(
        unrestored > 0,
        "a pass with an unreadable inventory must not report a clean quit: {unrestored}"
    );
    assert!(
        diagnostics
            .events()
            .iter()
            .any(|event| event.message == "restore window enumeration failed"),
        "the read failure is diagnosed"
    );
}
