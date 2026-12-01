use super::live_ax::{FrameInventory, LiveAxReading};
use super::reads::{live_frame, observed_frame};
use crate::*;

const WRITE_SETTLE_TIMEOUT: Duration = Duration::from_secs(2);
const WRITE_SETTLE_INTERVAL: Duration = Duration::from_millis(50);

/// Retry budget for an Accessibility action the probe issues itself.
///
/// `kAXErrorCannotComplete` from one application is transient: the probe raises,
/// activates and writes the same window back to back, and the application
/// answers a request that arrives while it is still finishing the previous one
/// with "cannot complete". Three pumped turns cover that without hiding a real
/// refusal for seconds.
pub(super) const AX_ACTION_ATTEMPTS: usize = 3;
const AX_ACTION_INTERVAL: Duration = Duration::from_millis(150);

/// Run one Accessibility action with a bounded retry.
///
/// What an exhausted retry means is decided by the WindowServer inventory, not
/// by the error text: a window it no longer lists is gone (a real failure),
/// while a window it still lists is one the application did not answer
/// (`UNVERIFIED`, never a false regression).
pub(crate) fn retry_ax_action(
    desktop: &impl FrameInventory,
    window_id: WindowId,
    label: &str,
    perform: impl FnMut() -> Result<(), spool_domain::WindowWriteError>,
) -> Result<(), ProbeFailure> {
    retry_ax_action_with(desktop, window_id, label, perform, || {
        pump_main_loop(AX_ACTION_INTERVAL)
    })
}

/// [`retry_ax_action`] with the wait split out, so the retry budget and the
/// gone-versus-busy verdict stay testable without a run loop.
pub(super) fn retry_ax_action_with(
    desktop: &impl FrameInventory,
    window_id: WindowId,
    label: &str,
    mut perform: impl FnMut() -> Result<(), spool_domain::WindowWriteError>,
    mut wait: impl FnMut(),
) -> Result<(), ProbeFailure> {
    let mut last = None;
    for attempt in 0..AX_ACTION_ATTEMPTS {
        match perform() {
            Ok(()) => return Ok(()),
            Err(spool_domain::WindowWriteError::AccessibilityDenied) => {
                return Err(ProbeFailure::Permission(format!(
                    "{label}: Accessibility permission is not granted"
                )));
            }
            Err(error) => last = Some(error),
        }
        if attempt + 1 < AX_ACTION_ATTEMPTS {
            wait();
        }
    }
    let error = last.expect("the retry budget is not zero");
    match desktop.frame_inventory() {
        Ok(windows) if windows.iter().any(|window| window.id == window_id) => {
            Err(ProbeFailure::Unverified(format!(
                "{label}: the application did not answer after {AX_ACTION_ATTEMPTS} pumped \
                 attempts ({error}); window #{} is still in the WindowServer inventory",
                window_id.0
            )))
        }
        Ok(_) => Err(ProbeFailure::Failed(format!(
            "{label}: window #{} does not exist; the WindowServer inventory does not list it",
            window_id.0
        ))),
        Err(inventory_error) => Err(ProbeFailure::Unverified(format!(
            "{label}: {error}; the WindowServer inventory could not say whether window #{} still \
             exists ({inventory_error})",
            window_id.0
        ))),
    }
}

/// Retry budget for a live, generation-free frame read.
pub(super) const FRAME_WAIT_ATTEMPTS: usize = 20;
pub(super) const FRAME_WAIT_INTERVAL: Duration = Duration::from_millis(100);
/// A before/after frame comparison wants the steady state, so it asks for two
/// repeats of the same frame within [`SETTLE_READ_ATTEMPTS`] reads.
const SETTLE_READ_ATTEMPTS: usize = 40;
const SETTLE_READ_REPEATS: usize = 2;

/// Read one window's frame until consecutive reads agree.
///
/// AppKit animates a minimize, a hide and a deminiaturize; the frame the
/// WindowServer reports during that animation is neither the old nor the new
/// one. A before/after comparison has to bracket the steady states instead of
/// sampling the animation.
pub(crate) fn wait_for_settled_live_frame(
    desktop: &(impl FrameInventory + LiveAxReading),
    window_id: WindowId,
    label: &str,
) -> Result<Rect, ProbeFailure> {
    let mut previous = None;
    let mut identical = 0;
    let mut last = ProbeFailure::Failed(format!("{label}: no read completed"));
    for _ in 0..SETTLE_READ_ATTEMPTS {
        match live_frame(desktop, window_id, label) {
            Ok(frame) => {
                identical = if Some(frame) == previous {
                    identical + 1
                } else {
                    0
                };
                if identical >= SETTLE_READ_REPEATS {
                    return Ok(frame);
                }
                previous = Some(frame);
            }
            Err(failure) => last = failure,
        }
        pump_main_loop(FRAME_WAIT_INTERVAL);
    }
    Err(match last {
        ProbeFailure::Failed(reason) => ProbeFailure::Failed(format!(
            "{label}: the frame never stopped moving ({reason})"
        )),
        other => other,
    })
}

/// Enumerate windows through the shared bounded retry.
///
/// `windows` answers from the AX snapshot, which this probe's own observer
/// keeps invalidating. Filters only the snapshot can express (own-process
/// windows, off-screen windows, sub-50pt handle windows, AX subroles) still
/// need it, so a `warming` / `invalidated` generation is retried instead of
/// failing the case.

pub(crate) fn frame_matches(actual: Rect, expected: Rect) -> bool {
    (actual.origin.x - expected.origin.x).abs() <= spool_domain::ORIGIN_TOLERANCE
        && (actual.origin.y - expected.origin.y).abs() <= spool_domain::ORIGIN_TOLERANCE
        && (actual.size.width - expected.size.width).abs() <= spool_domain::SIZE_TOLERANCE
        && (actual.size.height - expected.size.height).abs() <= spool_domain::SIZE_TOLERANCE
}

/// Observe the live frame until `accept` holds, or the settle timeout expires.
///
/// A geometry write is a request (ADR-0014 §4), so a probe cannot assert
/// convergence in the pass that issued it. Polling here belongs to the probe
/// only: it stands in for the next layout pass reading live frames, never for a
/// confirmation wait inside the engine.
pub(super) fn wait_for_frame(
    desktop: &SystemDesktop,
    window_id: WindowId,
    label: &str,
    mut accept: impl FnMut(Rect) -> bool,
) -> Result<Option<Rect>, ProbeFailure> {
    let deadline = Instant::now() + WRITE_SETTLE_TIMEOUT;
    loop {
        let observed = observed_frame(desktop, window_id, label)?;
        if accept(observed) {
            return Ok(Some(observed));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        thread::sleep(WRITE_SETTLE_INTERVAL);
    }
}

/// Wait for the frame the previous pass recorded; `false` means the application
/// has not applied it yet and the caller still owes it a next pass.
pub(super) fn settle_frame(
    desktop: &SystemDesktop,
    window_id: WindowId,
    expected: Rect,
    label: &str,
) -> Result<bool, ProbeFailure> {
    let observed = wait_for_frame(desktop, window_id, label, |actual| {
        frame_matches(actual, expected)
    })?;
    if let Some(observed) = observed {
        log_observed_frame("write_applied", label, observed);
        return Ok(true);
    }
    Ok(false)
}

/// Issue one write request, then play the next layout pass: observe the live
/// frame, and rewrite once when the application did not apply the first request.
pub(crate) fn request_write_until_applied(
    desktop: &SystemDesktop,
    writer: &SystemWindowWriter,
    window_id: WindowId,
    frame: Rect,
    label: &str,
) -> Result<(), ProbeFailure> {
    writer
        .place(window_id, frame, false)
        .map_err(|error| ProbeFailure::Failed(format!("{label} write request: {error}")))?;
    if settle_frame(desktop, window_id, frame, label)? {
        return Ok(());
    }
    let observed = observed_frame(desktop, window_id, label)?;
    probe_log!(
        "write_conflict={label} requested:{:.0}x{:.0} at {:.0},{:.0} observed:{:.0}x{:.0} at {:.0},{:.0}",
        frame.size.width,
        frame.size.height,
        frame.origin.x,
        frame.origin.y,
        observed.size.width,
        observed.size.height,
        observed.origin.x,
        observed.origin.y
    );
    writer
        .place(window_id, frame, false)
        .map_err(|error| ProbeFailure::Failed(format!("{label} rewrite request: {error}")))?;
    if settle_frame(desktop, window_id, frame, label)? {
        return Ok(());
    }
    let observed = observed_frame(desktop, window_id, label)?;
    Err(ProbeFailure::Failed(format!(
        "{label} frame did not reach {frame:?} after two requests, observed {observed:?}"
    )))
}

pub(super) fn log_observed_frame(event: &str, label: &str, frame: Rect) {
    probe_log!(
        "{event}={label} frame:{:.0}x{:.0} at {:.0},{:.0}",
        frame.size.width,
        frame.size.height,
        frame.origin.x,
        frame.origin.y
    );
}

pub(crate) fn assert_eq_rect(
    actual: Rect,
    expected: Rect,
    label: &str,
) -> Result<(), ProbeFailure> {
    if actual != expected {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed: expected {expected:?}, got {actual:?}"
        )));
    }
    Ok(())
}
