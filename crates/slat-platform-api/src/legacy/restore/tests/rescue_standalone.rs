//! `try_orphan_rescue` propagates enumeration failures and `standalone_rescue`
//! rescues offscreen orphans across every Space without an engine behind it.

use super::super::{RESCUE_SIZE, RestoreService, centered, is_offscreen};
use super::support::{FakeWorld, VISIBLE, fake};
use crate::legacy::{DiagnosticEvent, DiagnosticLevel, LogicalWindowId, ReadError, Rect, SpaceId};
use std::time::Duration;

const OFFSCREEN: Rect = Rect::new(2_000.0, 100.0, 500.0, 400.0);
const BACKGROUND: SpaceId = SpaceId(5);

/// One fake desktop and one real `RestoreService` over it, as
/// `standalone_rescue` is used by the CLI: no engine, no parked predicate.
struct Standalone {
    desktop: super::support::FakeDesktop,
    writer: super::support::FakeWriter,
    diagnostics: super::support::FakeDiagnostics,
}

impl Standalone {
    /// Every window belongs to `pid = 1` unless overridden; Spaces and frames
    /// are given per window.
    fn new(windows: &[(LogicalWindowId, i32, SpaceId, Rect, &str)]) -> Self {
        let (desktop, writer, diagnostics, _) = fake(
            &windows
                .iter()
                .map(|(id, pid, ..)| (u32::try_from(id.0).unwrap_or(u32::MAX), *pid))
                .collect::<Vec<_>>(),
            &[],
            0,
            1,
        );
        {
            let mut world = desktop.0.lock().unwrap();
            world.windows.clear();
            for (id, pid, space, frame, app) in windows {
                world.windows.push(crate::legacy::Window {
                    id: crate::legacy::ids::legacy_logical_to_surface(*id),
                    pid: crate::legacy::ProcessId(*pid),
                    app_name: Some((*app).into()),
                    layer: crate::legacy::WindowLayer::Normal,
                    is_on_screen: true,
                    snapshot: None,
                    cg_bounds: Some(*frame),
                });
                world.frames.insert(*id, *frame);
                world.spaces.insert(*id, vec![*space]);
            }
        }
        Self {
            desktop,
            writer,
            diagnostics,
        }
    }

    fn service(&self) -> RestoreService<'_> {
        RestoreService::new(
            &self.desktop,
            &self.desktop,
            &self.writer,
            &self.diagnostics,
        )
        .with_policy(1, Duration::ZERO)
    }

    fn world(&self) -> std::sync::MutexGuard<'_, FakeWorld> {
        self.desktop.0.lock().unwrap()
    }

    fn events(&self) -> Vec<DiagnosticEvent> {
        self.diagnostics.events()
    }
}

#[test]
fn try_orphan_rescue_returns_the_enumeration_error_instead_of_an_empty_outcome() {
    let (desktop, writer, diagnostics, _) = fake(&[(10, 1)], &[], 1, 1);
    desktop.0.lock().unwrap().enumeration_error = Some(ReadError::AccessibilityDenied);
    let parked = |_: LogicalWindowId| false;

    let error = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .try_orphan_rescue(parked)
        .unwrap_err();

    assert_eq!(error, ReadError::AccessibilityDenied);
    assert!(diagnostics.events().iter().any(|event| {
        event.level == DiagnosticLevel::Error
            && event.message == "rescue window enumeration failed"
            && event
                .fields
                .get("reason")
                .is_some_and(|reason| reason.contains("Accessibility"))
    }));

    // The legacy entry point keeps its shape: a failed read is an empty outcome.
    desktop.0.lock().unwrap().fail_enumerations = 1;
    let outcome =
        RestoreService::new(&desktop, &desktop, &writer, &diagnostics).orphan_rescue(parked);
    assert_eq!(outcome, crate::legacy::RescueOutcome::new(0, 0, 0, 0));
}

#[test]
fn standalone_rescue_crosses_spaces_and_excludes_slat_owned_windows() {
    let standalone = Standalone::new(&[
        (LogicalWindowId(1), 1, SpaceId(1), VISIBLE, "Finder"),
        (LogicalWindowId(2), 2, SpaceId(1), OFFSCREEN, "Terminal"),
        (LogicalWindowId(3), 3, BACKGROUND, OFFSCREEN, "Notes"),
        (LogicalWindowId(4), 4, BACKGROUND, OFFSCREEN, "Slat"),
        (LogicalWindowId(5), 5, BACKGROUND, OFFSCREEN, "SlatApp"),
        (LogicalWindowId(6), 6, BACKGROUND, OFFSCREEN, "Slat App"),
    ]);

    let outcome = standalone.service().standalone_rescue().unwrap();

    // Slat's own windows are dropped before `scanned` is counted.
    assert_eq!(outcome.scanned, 3);
    assert_eq!(outcome.readable, 3);
    assert_eq!(outcome.offscreen, 2);
    assert_eq!(outcome.moved, 2);
    let world = standalone.world();
    assert_eq!(
        world.frames[&LogicalWindowId(2)],
        centered(RESCUE_SIZE, VISIBLE)
    );
    assert_eq!(
        world.frames[&LogicalWindowId(3)],
        centered(RESCUE_SIZE, VISIBLE)
    );
    for own in [4, 5, 6] {
        assert_eq!(
            world.frames[&LogicalWindowId(own)],
            OFFSCREEN,
            "Slat's own window is left alone"
        );
    }
}

#[test]
fn standalone_rescue_returns_the_enumeration_error() {
    let (desktop, writer, diagnostics, _) = fake(&[(10, 1)], &[], 1, 1);
    desktop.0.lock().unwrap().enumeration_error = Some(ReadError::AccessibilityDenied);

    let error = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .standalone_rescue()
        .unwrap_err();

    assert_eq!(error, ReadError::AccessibilityDenied);
    assert!(diagnostics.events().iter().any(|event| {
        event.message == "standalone rescue window enumeration failed"
            && event.level == DiagnosticLevel::Error
    }));
}

#[test]
fn standalone_rescue_skips_minimized_hidden_full_screen_and_immovable_windows() {
    let standalone = Standalone::new(&[
        (LogicalWindowId(1), 1, SpaceId(1), OFFSCREEN, "Min"),
        (LogicalWindowId(2), 2, SpaceId(1), OFFSCREEN, "Hid"),
        (LogicalWindowId(3), 3, SpaceId(1), OFFSCREEN, "Full"),
        (LogicalWindowId(4), 4, SpaceId(1), OFFSCREEN, "Stuck"),
    ]);
    {
        let mut world = standalone.world();
        world.minimized.insert(LogicalWindowId(1));
        world.hidden.insert(LogicalWindowId(2));
        world.full_screen.insert(LogicalWindowId(3));
        world.immovable.insert(LogicalWindowId(4));
    }

    let outcome = standalone.service().standalone_rescue().unwrap();

    let skipped: Vec<_> = standalone
        .events()
        .iter()
        .filter(|event| {
            event.message
                == "standalone rescue skipped: the application keeps the window off screen"
        })
        .map(|event| event.fields.get("window").cloned())
        .collect();
    assert_eq!(
        skipped,
        ["1", "2", "3", "4"]
            .iter()
            .map(|id| Some((*id).to_string()))
            .collect::<Vec<_>>()
    );
    assert_eq!(outcome.readable, 4, "all four are readable");
    assert_eq!(outcome.offscreen, 0, "none is a rescue failure");
    assert_eq!(outcome.moved, 0);
    assert!(standalone.world().writes.is_empty());
    for event in standalone.events() {
        assert_ne!(event.level, DiagnosticLevel::Error, "{event:?}");
    }
    let skipped = standalone
        .events()
        .iter()
        .filter(|event| {
            event.message
                == "standalone rescue skipped: the application keeps the window off screen"
        })
        .count();
    assert_eq!(skipped, 4);
}

#[test]
fn standalone_rescue_rereads_missing_ax_facts_before_moving_a_background_orphan() {
    let standalone = Standalone::new(&[(LogicalWindowId(1), 1, BACKGROUND, OFFSCREEN, "Notes")]);
    standalone
        .world()
        .ax_facts_missing
        .insert(LogicalWindowId(1));

    let outcome = standalone.service().standalone_rescue().unwrap();

    // The snapshot frame alone is enough to see the window is offscreen; the
    // refresh only restores the facts needed to judge whether it may move.
    assert_eq!(outcome, crate::legacy::RescueOutcome::new(1, 1, 1, 1));
    assert_eq!(
        standalone.world().frames[&LogicalWindowId(1)],
        centered(RESCUE_SIZE, VISIBLE)
    );
}

#[test]
fn standalone_rescue_skips_a_window_the_direct_read_cannot_find() {
    let standalone = Standalone::new(&[(LogicalWindowId(1), 1, BACKGROUND, OFFSCREEN, "Notes")]);
    {
        let mut world = standalone.world();
        // The snapshot saw the window without AX facts; by the time of the
        // direct read the window is gone (`live_window_read_now` → `Ok(None)`).
        world.ax_facts_missing.insert(LogicalWindowId(1));
        world.unreadable.insert(LogicalWindowId(1));
    }

    let outcome = standalone.service().standalone_rescue().unwrap();

    assert_eq!(
        outcome,
        crate::legacy::RescueOutcome::new(1, 0, 0, 0),
        "no fresh read, no write"
    );
    assert!(standalone.world().writes.is_empty());
}

/// A direct read that fails hands back the snapshot's defaults: no facts,
/// `is_movable == false`. That is a failed read, not the application keeping
/// the window immovable (ADR-0032), so the write is still attempted through
/// the off-Space locator and a window that lands is counted as rescued.
#[test]
fn standalone_rescue_still_attempts_the_write_when_the_direct_read_fails() {
    let standalone = Standalone::new(&[(LogicalWindowId(1), 1, BACKGROUND, OFFSCREEN, "Notes")]);
    {
        let mut world = standalone.world();
        world.ax_facts_missing.insert(LogicalWindowId(1));
        world.read_now_error.insert(LogicalWindowId(1));
    }

    let outcome = standalone.service().standalone_rescue().unwrap();

    assert_eq!(outcome, crate::legacy::RescueOutcome::new(1, 1, 1, 1));
    assert_eq!(
        standalone.world().frames[&LogicalWindowId(1)],
        centered(RESCUE_SIZE, VISIBLE),
        "the orphan is written back through the off-Space locator"
    );
    assert!(
        !standalone.events().iter().any(|event| {
            event.message
                == "standalone rescue skipped: the application keeps the window off screen"
        }),
        "a failed read is not reported as the application's choice"
    );
}

/// When that write is refused the refusal is what gets counted: the outcome
/// is a failure the summary reports, never `(1, 1, 0, 0)` reading as
/// "Nothing to rescue" with exit code 0.
#[test]
fn standalone_rescue_counts_a_refused_write_after_a_failed_direct_read() {
    let standalone = Standalone::new(&[(LogicalWindowId(1), 1, BACKGROUND, OFFSCREEN, "Notes")]);
    {
        let mut world = standalone.world();
        world.ax_facts_missing.insert(LogicalWindowId(1));
        world.read_now_error.insert(LogicalWindowId(1));
        world.refused.insert(LogicalWindowId(1));
    }

    let outcome = standalone.service().standalone_rescue().unwrap();

    assert_eq!(outcome, crate::legacy::RescueOutcome::new(1, 1, 1, 0));
    let summary = crate::legacy::RescueSummary::describe(outcome);
    assert!(summary.is_failure);
    assert!(
        !summary.message.contains("Nothing to rescue"),
        "a refused write must not be summarised as a clean pass: {}",
        summary.message
    );
    assert_eq!(standalone.world().frames[&LogicalWindowId(1)], OFFSCREEN);
    assert!(standalone.events().iter().any(|event| {
        event.level == DiagnosticLevel::Error && event.message == "window write refused"
    }));
}

#[test]
fn standalone_rescue_counts_an_unreadable_space_as_a_failed_rescue() {
    let standalone = Standalone::new(&[
        (LogicalWindowId(1), 1, SpaceId(1), OFFSCREEN, "Terminal"),
        (LogicalWindowId(2), 2, BACKGROUND, OFFSCREEN, "Notes"),
    ]);
    standalone
        .world()
        .space_unreadable
        .insert(LogicalWindowId(2));

    let outcome = standalone.service().standalone_rescue().unwrap();

    assert_eq!(
        outcome.offscreen, 2,
        "an unreadable Space is a failure, not a skip"
    );
    assert_eq!(outcome.moved, 1);
    assert_eq!(standalone.world().frames[&LogicalWindowId(2)], OFFSCREEN);
    assert!(standalone.events().iter().any(|event| {
        event.level == DiagnosticLevel::Error
            && event.message == "window Space unreadable during rescue"
            && event.fields.get("window") == Some(&"2".to_string())
    }));
}

#[test]
fn standalone_rescue_counts_an_unreadable_frame_as_unreadable() {
    let standalone = Standalone::new(&[
        (LogicalWindowId(1), 1, SpaceId(1), OFFSCREEN, "Gone"),
        (LogicalWindowId(2), 2, SpaceId(1), VISIBLE, "Here"),
    ]);
    standalone.world().unreadable.insert(LogicalWindowId(1));

    let outcome = standalone.service().standalone_rescue().unwrap();

    assert_eq!(outcome.scanned, 2);
    assert_eq!(outcome.readable, 1);
    assert_eq!(outcome.unreadable(), 1);
    assert!(standalone.events().iter().any(|event| {
        event.level == DiagnosticLevel::Error
            && event.message == "window frame unreadable during rescue"
            && event.fields.get("window") == Some(&"1".to_string())
    }));
}

#[test]
fn standalone_rescue_uses_every_space_and_standard_windows() {
    let standalone = Standalone::new(&[(LogicalWindowId(1), 1, BACKGROUND, OFFSCREEN, "Notes")]);
    let filter = crate::legacy::WindowFilterOptions::all_spaces_standard();
    assert!(!filter.on_screen_only);
    assert!(filter.standard_windows_only);
    assert!(filter.excludes_own_process_windows);
    let outcome = standalone.service().standalone_rescue().unwrap();
    assert_eq!(
        outcome.moved, 1,
        "a window of a background Space is rescued"
    );
    assert!(!is_offscreen(
        standalone.world().frames[&LogicalWindowId(1)],
        &[VISIBLE]
    ));
}
