use super::generation::capture_with;
use crate::accessibility::{self, AXWindowFacts};
use crate::cg;
use crate::window_snapshot::budget::ApplicationResponsiveness;
use crate::window_snapshot::types::{FocusedWindowSnapshot, WindowSnapshot};
use slat_platform_api::legacy::{ProcessId, ReadError, WindowId};
use std::time::Duration;
use std::time::Instant;

/// Debug-only system-probe seam: hold every snapshot generation for this long
/// before it publishes.
///
/// The appeared-window fast path exists because one unresponsive application
/// can make a whole-session capture take over a second, during which the
/// reconcile gate stays shut. That state is not reproducible on demand -- it
/// needs a system process that stops answering Accessibility -- so the
/// real-machine check injects the same stall instead of waiting for it.
/// Compiled out of release builds; bounded so a typo cannot wedge a debug
/// daemon for a minute.
#[cfg(debug_assertions)]
pub(in crate::window_snapshot) const CAPTURE_STALL_ENV: &str =
    "SLAT_SYSTEM_PROBE_SNAPSHOT_CAPTURE_STALL_MS";

#[cfg(debug_assertions)]
pub(in crate::window_snapshot) fn system_probe_capture_stall() -> Option<Duration> {
    let milliseconds = std::env::var(CAPTURE_STALL_ENV)
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()?;
    (1..=5_000)
        .contains(&milliseconds)
        .then(|| Duration::from_millis(milliseconds))
}

/// The Accessibility and AppKit reads one capture generation makes.
///
/// Behind a port so the generation's time budget and the dormancy policy can
/// be exercised deterministically: a fake can make one application time out
/// without a real Accessibility round trip or a real wall-clock wait, and the
/// injected clock makes the elapsed generation time an assertion rather than a
/// measurement.
pub(in crate::window_snapshot) trait GenerationReads {
    type Window;

    fn app_is_hidden(&mut self, pid: ProcessId) -> bool;
    fn bundle_identifier(&mut self, pid: ProcessId) -> Result<Option<String>, ReadError>;
    fn application_is_hidden(&mut self, pid: ProcessId, timeout: Duration) -> Option<bool>;
    fn window_elements(
        &mut self,
        pid: ProcessId,
        timeout: Duration,
    ) -> Result<Vec<Self::Window>, ReadError>;
    fn window_id(
        &mut self,
        window: &Self::Window,
        timeout: Duration,
    ) -> Result<Option<WindowId>, ReadError>;
    fn read_facts(
        &mut self,
        window: &Self::Window,
        timeout: Duration,
    ) -> Result<AXWindowFacts, ReadError>;
    fn focused(&mut self, timeout: Duration) -> Result<Option<FocusedWindowSnapshot>, ReadError>;
}

/// The real Accessibility and AppKit reads.
struct SystemReads;

impl GenerationReads for SystemReads {
    type Window = accessibility::WindowElement;

    fn app_is_hidden(&mut self, pid: ProcessId) -> bool {
        crate::appkit::app_is_hidden(pid.0)
    }

    fn bundle_identifier(&mut self, pid: ProcessId) -> Result<Option<String>, ReadError> {
        crate::appkit::bundle_identifier(pid.0).map_err(ReadError::Platform)
    }

    fn application_is_hidden(&mut self, pid: ProcessId, timeout: Duration) -> Option<bool> {
        accessibility::application_is_hidden_within(pid, timeout)
    }

    fn window_elements(
        &mut self,
        pid: ProcessId,
        timeout: Duration,
    ) -> Result<Vec<Self::Window>, ReadError> {
        accessibility::window_elements_within(pid, timeout)
    }

    fn window_id(
        &mut self,
        window: &Self::Window,
        timeout: Duration,
    ) -> Result<Option<WindowId>, ReadError> {
        accessibility::window_id_within(window, timeout)
    }

    fn read_facts(
        &mut self,
        window: &Self::Window,
        timeout: Duration,
    ) -> Result<AXWindowFacts, ReadError> {
        accessibility::read_facts_within(window, timeout)
    }

    fn focused(&mut self, timeout: Duration) -> Result<Option<FocusedWindowSnapshot>, ReadError> {
        capture_focused_within(timeout)
    }
}

pub(in crate::window_snapshot) fn capture(
    current_invalidation_seq: &dyn Fn() -> u64,
    responsiveness: &mut ApplicationResponsiveness,
    resume_at: &mut Option<ProcessId>,
) -> Result<WindowSnapshot, ReadError> {
    // Debug-only system-probe injection: emulate the generation whose
    // `AXWindows` read is stuck on an unresponsive process. The check is
    // compiled out of release builds.
    #[cfg(debug_assertions)]
    if let Some(stall) = system_probe_capture_stall() {
        std::thread::sleep(stall);
    }
    if !accessibility::accessibility_granted() {
        return Err(ReadError::AccessibilityDenied);
    }
    capture_with(
        cg::enumerate_all,
        &mut SystemReads,
        &|| Instant::now(),
        current_invalidation_seq,
        responsiveness,
        resume_at,
    )
}

pub(in crate::window_snapshot) fn capture_focused_within(
    timeout: Duration,
) -> Result<Option<FocusedWindowSnapshot>, ReadError> {
    let Some((window_id, pid, element)) = accessibility::focused_window_within(timeout)? else {
        return Ok(None);
    };
    Ok(Some(focused_snapshot(
        window_id,
        pid,
        accessibility::read_facts_within(&element, timeout),
    )))
}

/// Identifying the focused window and reading its facts are separate reads.
///
/// A failed fact read must not throw away the window the user is actually
/// looking at: that would freeze focus adoption on the previous owner even
/// though the system focus was read fine. Unknown facts degrade to empty; the
/// backdrop already treats unknown coverage as "show" rather than "hide".
pub(in crate::window_snapshot) fn focused_snapshot(
    window_id: WindowId,
    pid: ProcessId,
    facts: Result<AXWindowFacts, ReadError>,
) -> FocusedWindowSnapshot {
    FocusedWindowSnapshot {
        window_id,
        pid,
        facts: facts.unwrap_or_default(),
    }
}
