use super::pointer::pump_main_loop;
use crate::*;
use objc2_app_kit::NSScreen;
use slat_platform_api::legacy::{ProcessId, WindowId, WindowLayer};

/// WindowServer applies an ordered-in panel and its private input shape on a
/// later run loop turn. A hit test issued in the same turn as `show_handles`
/// can still see the pre-commit frame, so the overlay contract polls with the
/// run loop pumped between attempts. Twenty 25 ms turns cover the commit
/// observed on real displays without a fixed sleep.
pub(super) const OVERLAY_HIT_ATTEMPTS: usize = 20;
pub(super) const OVERLAY_HIT_INTERVAL: Duration = Duration::from_millis(25);

/// Daemon-owned, visible non-normal windows containing `point`. Only the
/// probe's own unit test uses the inventory form now; real pass-through is
/// proved by the WindowServer hit test in `assert_no_probe_overlay`.
#[cfg(test)]
pub(crate) fn daemon_overlays_at(
    windows: &[slat_platform_api::legacy::Window],
    daemon_pid: ProcessId,
    point: Point,
) -> Vec<WindowId> {
    windows
        .iter()
        .filter(|window| {
            window.pid == daemon_pid
                && window.layer != WindowLayer::Normal
                && window.is_on_screen
                && window
                    .cg_bounds
                    .is_some_and(|bounds| bounds.contains(point))
        })
        .map(|window| window.id)
        .collect()
}

/// What a WindowServer hit test plus its bounds inventory say about one point.
///
/// The identity question is deliberately separated from the two reads that
/// answer it, so the decision has a deterministic seam: AppKit names the
/// window that receives the mouse-down, CoreGraphics names its owner and
/// layer.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum OverlayHitVerdict {
    /// A window other than a daemon non-normal window receives the mouse-down.
    Clear { hit: WindowId },
    /// A daemon-owned non-normal window (the resident overlay or a stand-in)
    /// receives the mouse-down: the pass-through was intercepted.
    DaemonOverlay { window: Window },
    /// The WindowServer named no window at the point.
    NoHitTarget,
    /// The hit window number is absent from the inventory that was read.
    Unidentified { hit: isize },
}

/// Classify a WindowServer hit-test answer against the bounds inventory.
///
/// The resident Floating Overlay covers the whole display and is
/// mouse-transparent, so finding it in the inventory proves nothing; only
/// winning the hit test does. A hit the inventory cannot identify is
/// `Unidentified`, never `Clear`: the probe must not pass because it failed to
/// read its evidence.
pub(super) fn classify_overlay_hit(
    hit: isize,
    windows: &[Window],
    daemon_pid: ProcessId,
) -> OverlayHitVerdict {
    if hit <= 0 {
        return OverlayHitVerdict::NoHitTarget;
    }
    let Some(window) = windows.iter().find(|window| window.id.0 as isize == hit) else {
        return OverlayHitVerdict::Unidentified { hit };
    };
    if window.pid == daemon_pid && window.layer != WindowLayer::Normal {
        OverlayHitVerdict::DaemonOverlay {
            window: window.clone(),
        }
    } else {
        OverlayHitVerdict::Clear { hit: window.id }
    }
}

/// Name why the overlay assertion never settled. An unreadable inventory is a
/// harness failure, not evidence of an overlay, and neither a missing hit
/// target nor an unidentifiable one is a pass.
pub(super) fn unsettled_overlay_hit(outcome: &Result<OverlayHitVerdict, String>) -> String {
    match outcome {
        Err(error) => format!("the WindowServer window inventory was unreadable: {error}"),
        Ok(OverlayHitVerdict::NoHitTarget) => {
            "the WindowServer hit test named no window".to_string()
        }
        Ok(OverlayHitVerdict::Unidentified { hit }) => format!(
            "the WindowServer hit test named window #{hit}, which the window inventory did not contain"
        ),
        Ok(OverlayHitVerdict::Clear { hit }) => format!("window #{} won the hit test", hit.0),
        Ok(OverlayHitVerdict::DaemonOverlay { window }) => {
            format!("daemon window #{} won the hit test", window.id.0)
        }
    }
}

/// The WindowServer's own sports of hit test, the public proxy for "which
/// window receives this mouse-down". The resident overlay covers the whole
/// display, so its mere presence at `point` proves nothing; what must be true
/// is that it is not the hit target outside its handles.
///
/// The owner and layer of the hit window come from the CoreGraphics bounds
/// inventory, not the AX snapshot. Only id, pid and layer are needed, and the
/// preceding drag/swap changes exactly the windows the shared AX snapshot
/// describes while this probe's own observer retires its generation, so a
/// snapshot read here fails on evidence that CoreGraphics already has. A read
/// that cannot answer within the budget fails with its own message instead of
/// passing.
pub(super) fn assert_no_probe_overlay(
    desktop: &SystemDesktop,
    daemon_pid: ProcessId,
    point: Point,
) -> Result<(), ProbeFailure> {
    let marker = MainThreadMarker::new()
        .ok_or_else(|| ProbeFailure::Failed("overlay hit test needs the main thread".into()))?;
    let primary_height = NSScreen::screens(marker)
        .objectAtIndex(0)
        .frame()
        .size
        .height;
    let appkit_point = NSPoint::new(point.x, primary_height - point.y);
    let mut last_outcome: Result<OverlayHitVerdict, String> = Ok(OverlayHitVerdict::NoHitTarget);
    for _ in 0..OVERLAY_HIT_ATTEMPTS {
        pump_main_loop(OVERLAY_HIT_INTERVAL);
        let hit =
            NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(appkit_point, 0, marker);
        last_outcome = desktop
            .window_bounds_inventory()
            .map(|windows| classify_overlay_hit(hit, &windows, daemon_pid))
            .map_err(|error| error.to_string());
        match &last_outcome {
            Ok(OverlayHitVerdict::Clear { .. }) => return Ok(()),
            Ok(OverlayHitVerdict::DaemonOverlay { window }) => {
                return Err(ProbeFailure::Failed(format!(
                    concat!(
                        "a daemon window #{} (layer {:?}) won the hit test at {point:?}; ",
                        "no resident Slat board may receive the mouse-down outside a handle"
                    ),
                    window.id.0,
                    window.layer,
                    point = point
                )));
            }
            Ok(OverlayHitVerdict::NoHitTarget | OverlayHitVerdict::Unidentified { .. })
            | Err(_) => {}
        }
    }
    Err(ProbeFailure::Failed(format!(
        "overlay assertion did not settle at {point:?} after {OVERLAY_HIT_ATTEMPTS} pumped attempts: {}",
        unsettled_overlay_hit(&last_outcome)
    )))
}
