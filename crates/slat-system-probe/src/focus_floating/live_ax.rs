use crate::*;

/// The one-window AX facts a case needs, without the shared snapshot.
///
/// `SystemDesktop` answers these as live facts for a window the caller already
/// identified in the WindowServer record. The probe keeps them behind a trait
/// so the bounded-retry policy stays testable with a scripted reader.
pub(crate) trait LiveAxReading {
    fn live_ax_facts(
        &self,
        window: &Window,
    ) -> Result<slat_platform_api::legacy::LiveWindow, ReadError>;
    fn live_ax_limits(
        &self,
        window: &Window,
    ) -> Result<slat_platform_api::legacy::WindowLimits, ReadError>;
}

impl LiveAxReading for SystemDesktop {
    fn live_ax_facts(
        &self,
        window: &Window,
    ) -> Result<slat_platform_api::legacy::LiveWindow, ReadError> {
        SystemDesktop::live_window_facts(self, window)
    }

    fn live_ax_limits(
        &self,
        window: &Window,
    ) -> Result<slat_platform_api::legacy::WindowLimits, ReadError> {
        SystemDesktop::live_window_limits(self, window)
    }
}

/// Retry budget for a direct, generation-free AX fact read.
///
/// One window's read is a single application round trip (about 2-20ms for the
/// probe helper), so three pumped turns only cover a transient `cannotComplete`
/// against a busy application. The case deliberately does not wait for the
/// shared snapshot here: a whole-session capture measured 1.1-1.9s on the
/// reference host and publishes only when no window-fact notification arrives
/// meanwhile (ADR-0034), so waiting for it turned a readable fact into a
/// timeout.
pub(super) const DIRECT_AX_ATTEMPTS: usize = 3;
pub(super) const DIRECT_AX_INTERVAL: Duration = Duration::from_millis(100);

/// A `cannotComplete` from one application is transient; everything else is
/// permanent for this read.
fn direct_ax_is_retryable(error: &ReadError) -> bool {
    matches!(error, ReadError::Timeout(_) | ReadError::Unavailable(_))
}

/// The helper's own AX facts, read for the window the WindowServer already
/// identified.
pub(crate) fn read_live_ax_facts_settled(
    desktop: &impl LiveAxReading,
    window: &Window,
    label: &str,
) -> Result<slat_platform_api::legacy::LiveWindow, ProbeFailure> {
    read_live_ax_facts_with(desktop, window, label, || {
        pump_main_loop(DIRECT_AX_INTERVAL);
    })
}

/// The retry policy of [`read_live_ax_facts_settled`], with the wait split out
/// so the transient-versus-permanent decision stays testable without a run
/// loop.
pub(super) fn read_live_ax_facts_with(
    desktop: &impl LiveAxReading,
    window: &Window,
    label: &str,
    mut wait: impl FnMut(),
) -> Result<slat_platform_api::legacy::LiveWindow, ProbeFailure> {
    read_direct_ax_with(label, || desktop.live_ax_facts(window), &mut wait)
}

/// The helper's size limits, read from SkyLight with one window's AX fill.
pub(crate) fn read_live_ax_limits_settled(
    desktop: &impl LiveAxReading,
    window: &Window,
    label: &str,
) -> Result<slat_platform_api::legacy::WindowLimits, ProbeFailure> {
    read_live_ax_limits_with(desktop, window, label, || {
        pump_main_loop(DIRECT_AX_INTERVAL);
    })
}

pub(super) fn read_live_ax_limits_with(
    desktop: &impl LiveAxReading,
    window: &Window,
    label: &str,
    mut wait: impl FnMut(),
) -> Result<slat_platform_api::legacy::WindowLimits, ProbeFailure> {
    read_direct_ax_with(label, || desktop.live_ax_limits(window), &mut wait)
}

fn read_direct_ax_with<T>(
    label: &str,
    mut read: impl FnMut() -> Result<T, ReadError>,
    mut wait: impl FnMut(),
) -> Result<T, ProbeFailure> {
    let mut last_status = String::from("no read completed");
    let settled = retry_settled(
        DIRECT_AX_ATTEMPTS,
        || match read() {
            Ok(value) => Some(Ok(value)),
            Err(error) if direct_ax_is_retryable(&error) => {
                last_status = error.to_string();
                None
            }
            Err(error) => Some(Err(error.to_string())),
        },
        &mut wait,
    );
    match settled {
        Some(Ok(value)) => Ok(value),
        Some(Err(error)) => Err(ProbeFailure::Failed(format!("{label}: {error}"))),
        None => Err(ProbeFailure::Failed(format!(
            "{label} stayed unreadable after {DIRECT_AX_ATTEMPTS} pumped attempts; last read: {last_status}"
        ))),
    }
}

/// The WindowServer inventory, including windows it does not report on screen.
///
/// [`WindowReading::window_rects`] is the on-screen, front-to-back list the
/// pointer paths read. A case that just parked a helper at the edge of the
/// display, or that is judging whether a window still exists at all, needs the
/// wider list: `OptionAll` still names a window the WindowServer reports
/// off-screen, and it never waits for an Accessibility generation. Its order is
/// not the WindowServer stacking order, so nothing here may read it as
/// front-to-back.
pub(crate) trait FrameInventory {
    fn frame_inventory(&self) -> Result<Vec<Window>, ReadError>;
}

impl FrameInventory for SystemDesktop {
    fn frame_inventory(&self) -> Result<Vec<Window>, ReadError> {
        self.window_bounds_inventory()
    }
}

/// One window's facts, read without a shared snapshot generation.
///
/// This is the single-window read every assertion about *this* helper should
/// use: the shared snapshot only publishes between window-fact notifications
/// (ADR-0034), and the probe's own fixture emits a storm of them right before a
/// case, so waiting for a generation turns a readable window into a timeout.
pub(crate) struct LiveWindowFact {
    /// `None` when the WindowServer inventory does not list the window at all.
    window: Option<Window>,
    facts: Option<slat_platform_api::legacy::LiveWindow>,
    /// Why the application did not answer, when the record exists without AX.
    problem: Option<String>,
}

impl LiveWindowFact {
    pub(crate) fn facts(&self) -> Option<&slat_platform_api::legacy::LiveWindow> {
        self.facts.as_ref()
    }

    /// The WindowServer record, when the inventory still lists the window.
    pub(crate) fn window_record(&self) -> Option<&Window> {
        self.window.as_ref()
    }

    pub(crate) fn exists(&self) -> bool {
        self.window.is_some()
    }

    pub(super) fn problem(&self) -> &str {
        self.problem
            .as_deref()
            .unwrap_or("no AX frame was reported")
    }
}

/// Read one window through the WindowServer record and its own AX element.
///
/// Only the WindowServer inventory can fail here; an application that does not
/// answer becomes `facts: None` with the reason kept, so the caller can tell
/// "the window is gone" from "the application is busy".
pub(crate) fn read_live_window_fact(
    desktop: &(impl FrameInventory + LiveAxReading),
    window_id: WindowId,
) -> Result<LiveWindowFact, ReadError> {
    read_live_window_fact_with(desktop, window_id, || pump_main_loop(DIRECT_AX_INTERVAL))
}

/// [`read_live_window_fact`] with the AX wait split out, so the gone-versus-busy
/// decision stays testable without a run loop.
fn read_live_window_fact_with(
    desktop: &(impl FrameInventory + LiveAxReading),
    window_id: WindowId,
    mut wait: impl FnMut(),
) -> Result<LiveWindowFact, ReadError> {
    let Some(window) = desktop
        .frame_inventory()?
        .into_iter()
        .find(|window| window.id == window_id)
    else {
        return Ok(LiveWindowFact {
            window: None,
            facts: None,
            problem: None,
        });
    };
    let (facts, problem) =
        match read_live_ax_facts_with(desktop, &window, "window facts", &mut wait) {
            Ok(live) => (Some(live), None),
            Err(ProbeFailure::Failed(reason)) | Err(ProbeFailure::Unverified(reason)) => {
                (None, Some(reason))
            }
            Err(ProbeFailure::Permission(reason)) => (None, Some(reason)),
        };
    Ok(LiveWindowFact {
        window: Some(window),
        facts,
        problem,
    })
}
