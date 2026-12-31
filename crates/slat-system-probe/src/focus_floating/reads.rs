use super::live_ax::{
    DIRECT_AX_INTERVAL, FrameInventory, LiveAxReading, read_live_ax_facts_with,
    read_live_window_fact,
};
use super::writes::{FRAME_WAIT_ATTEMPTS, FRAME_WAIT_INTERVAL};
use crate::*;

/// The Space the desktop is actually showing on its active display.
///
/// A per-Space AppKit surface orders in only while its own Space is visible
/// (ADR-0024/0028). A probe engine on any other Space would lay out a focus
/// bubble the WindowServer refuses to show, and the visibility assertion would
/// fail for a reason the production path never exhibits. Reading the space the
/// desktop shows keeps the probe's local Engine aligned with the surfaces it
/// presents.
pub(crate) fn probe_space(desktop: &SystemDesktop) -> Result<SpaceId, ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    active_display_space(&displays).map_err(ProbeFailure::Failed)
}

/// The current Space of the active display, from an already-read inventory.
pub(crate) fn active_display_space(
    displays: &[slat_platform_api::legacy::DisplayInfo],
) -> Result<SpaceId, String> {
    let display = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .ok_or_else(|| "no display reported".to_string())?;
    display
        .current_space
        .ok_or_else(|| format!("display {} reported no current Space", display.id.0))
}

/// A probe engine that owns one current Known Space.
///
/// Member operations are no-ops without an active Space, so the probe creates and
/// selects its Space first instead of writing into a Space-less engine and then
/// reading an empty projection back. Callers pass the Space the desktop actually
/// shows ([`probe_space`]); a fixed id would only work while the desktop happens
/// to sit on that Space.
pub(crate) struct ProbeEngine {
    pub(crate) facts: EngineFacts,
    pub(crate) spaces: KnownSpaces,
}

pub(crate) fn probe_engine(config: LayoutConfig, space: SpaceId) -> ProbeEngine {
    let mut spaces = KnownSpaces::new(config);
    spaces.ensure_space(space);
    spaces.switch_space(space);
    ProbeEngine {
        facts: EngineFacts::new(),
        spaces,
    }
}

/// The container rect a single window would occupy in `screen_bounds`.
pub(crate) fn container_geometry_for(
    space: SpaceId,
    window_id: WindowId,
    screen_bounds: Rect,
) -> Rect {
    let config = LayoutConfig {
        space_padding: LayoutPadding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        },
        container_padding: 0.0,
        ..LayoutConfig::default()
    };
    let mut probe = probe_engine(config, space);
    probe
        .facts
        .retile(&mut probe.spaces, &[as_logical(window_id)], screen_bounds);
    probe
        .spaces
        .current_view()
        .and_then(|view| {
            view.spine_tree()
                .compute_layout(screen_bounds)
                .into_values()
                .next()
        })
        .unwrap_or_default()
}

/// Retry budget for one frame read or enumeration. It stays far under a second
/// because the AX snapshot is only the fallback source for frames, and a
/// snapshot-only enumeration retries a retired generation rather than waiting
/// for a capture of its own.
const READ_ATTEMPTS: usize = 3;
const READ_INTERVAL: Duration = Duration::from_millis(100);
/// Retry budget for an enumeration only the AX snapshot can answer.
///
/// A full AX capture on this host outlasts both the 750ms snapshot wait and
/// the frame budget above, so a snapshot-only enumeration that lands on a
/// retired generation needs longer than `READ_ATTEMPTS × READ_INTERVAL` to
/// reach the next publishable one. Wait up to one capture instead of
/// reporting the generation the read happened to land on.
pub(super) const ENUMERATION_ATTEMPTS: usize = 3;
const ENUMERATION_INTERVAL: Duration = Duration::from_millis(400);
const ENUMERATION_BUDGET: Duration = Duration::from_millis(1_500);

/// One attempt at a window's owning process and frame.
///
/// The WindowServer bounds inventory answers first. This probe's own window
/// observer invalidates the shared AX snapshot on every fact change, and a
/// full AX capture on this host outlasts the 750ms `ensure_window_snapshot`
/// wait, so a read through `live_window` can legitimately arrive while no
/// snapshot generation is publishable. The domain's cached fact APIs are
/// AX-derived too, so they lag the WindowServer truth a movement assertion
/// needs. A frame assertion only needs origin and size, which CoreGraphics
/// reports directly. A window the on-screen inventory omits (minimized or
/// hidden) still falls back to the AX snapshot; an inventory error simply
/// falls through to that fallback, whose error is the one reported.
fn read_frame_once(
    desktop: &impl WindowReading,
    window_id: WindowId,
) -> Result<Option<(ProcessId, Rect)>, ReadError> {
    if let Ok(windows) = desktop.window_rects(None)
        && let Some(bounds) = frame_from_window_server(&windows, window_id)
    {
        return Ok(Some(bounds));
    }
    Ok(desktop
        .live_window(window_id)?
        .and_then(|window| window.frame.map(|frame| (window.window.pid, frame))))
}

pub(super) fn frame_from_window_server(
    windows: &[Window],
    window_id: WindowId,
) -> Option<(ProcessId, Rect)> {
    windows
        .iter()
        .find(|window| window.id == window_id)
        .and_then(|window| window.cg_bounds.map(|frame| (window.pid, frame)))
}

/// The window IDs whose WindowServer bounds contain `point`, in the order the
/// inventory reports them.
///
/// The caller must pass a front-to-back list (`OptionOnScreenOnly`); this
/// function only answers "which records sit under the point", never "what is
/// above what". Bounds-less records are skipped: a window whose position the
/// WindowServer did not report cannot be placed at the pointer.
pub(crate) fn windows_under_point_in_order(windows: &[Window], point: Point) -> Vec<WindowId> {
    windows
        .iter()
        .filter(|window| {
            window
                .cg_bounds
                .is_some_and(|bounds| slat_platform_api::legacy::contains_point(bounds, point))
        })
        .map(|window| window.id)
        .collect()
}

/// A source that is not ready yet names a snapshot generation on its way
/// (`warming` / `invalidated`), not a window that is gone, so a bounded retry
/// can settle the read. Every other error is permanent for this read.
pub(super) fn read_is_retryable(error: &ReadError) -> bool {
    matches!(error, ReadError::Unavailable(_))
}

/// A window's owning process and frame, retried within a fixed budget.
pub(crate) fn observed_window(
    desktop: &impl WindowReading,
    window_id: WindowId,
    label: &str,
) -> Result<(ProcessId, Rect), ProbeFailure> {
    let mut last_error = None;
    for attempt in 0..READ_ATTEMPTS {
        match read_frame_once(desktop, window_id) {
            Ok(Some(bounds)) => return Ok(bounds),
            Ok(None) => {}
            Err(error) if read_is_retryable(&error) => last_error = Some(error.to_string()),
            Err(error) => {
                return Err(ProbeFailure::Failed(format!("{label} frame read: {error}")));
            }
        }
        if attempt + 1 < READ_ATTEMPTS {
            thread::sleep(READ_INTERVAL);
        }
    }
    Err(ProbeFailure::Failed(match last_error {
        Some(error) => format!("{label} frame read: {error}"),
        None => format!("{label} frame was unreadable"),
    }))
}

pub(crate) fn observed_frame(
    desktop: &SystemDesktop,
    window_id: WindowId,
    label: &str,
) -> Result<Rect, ProbeFailure> {
    observed_window(desktop, window_id, label).map(|(_, frame)| frame)
}

/// One window's frame, with "window is gone" and "application is busy" kept apart.
///
/// The WindowServer bounds answer without touching Accessibility at all; the
/// application is asked for its own frame only when the WindowServer reported
/// the window without bounds.
pub(crate) fn live_frame(
    desktop: &(impl FrameInventory + LiveAxReading),
    window_id: WindowId,
    label: &str,
) -> Result<Rect, ProbeFailure> {
    live_frame_with(desktop, window_id, label, || {
        pump_main_loop(DIRECT_AX_INTERVAL)
    })
}

/// [`live_frame`] with the AX wait split out, so the gone-versus-busy decision
/// stays testable without a run loop.
pub(super) fn live_frame_with(
    desktop: &(impl FrameInventory + LiveAxReading),
    window_id: WindowId,
    label: &str,
    mut wait: impl FnMut(),
) -> Result<Rect, ProbeFailure> {
    let Some(window) = desktop
        .frame_inventory()
        .map_err(|error| {
            ProbeFailure::Failed(format!(
                "{label}: WindowServer inventory unreadable: {error}"
            ))
        })?
        .into_iter()
        .find(|window| window.id == window_id)
    else {
        return Err(ProbeFailure::Failed(format!(
            "{label}: window #{} does not exist; the WindowServer inventory does not list it",
            window_id.0
        )));
    };
    if let Some(frame) = window.cg_bounds {
        return Ok(frame);
    }
    match read_live_ax_facts_with(desktop, &window, "window facts", &mut wait) {
        Ok(live) => live.frame.ok_or_else(|| {
            ProbeFailure::Unverified(format!(
                "{label}: window #{} is listed by the WindowServer but its application reported \
                 no AX frame",
                window_id.0
            ))
        }),
        Err(ProbeFailure::Permission(reason)) => {
            Err(ProbeFailure::Permission(format!("{label}: {reason}")))
        }
        Err(ProbeFailure::Failed(reason)) | Err(ProbeFailure::Unverified(reason)) => {
            Err(ProbeFailure::Unverified(format!(
                "{label}: window #{} still exists in the WindowServer inventory but its \
                 application published no frame; the application is not answering \
                 Accessibility ({reason})",
                window_id.0
            )))
        }
    }
}

/// Poll one window's frame until the predicate holds.
///
/// A write only asks the application to move, so the WindowServer frame lands a
/// few turns later. Twenty pumped turns of 100 ms bound the wait. The last read
/// decides how the case ends: a window the inventory no longer lists fails the
/// case as gone, an application that never answered is `UNVERIFIED`, and a
/// frame that stayed readable without ever satisfying the predicate fails with
/// the frame it kept reporting.
pub(crate) fn wait_for_live_frame(
    desktop: &(impl FrameInventory + LiveAxReading),
    window_id: WindowId,
    label: &str,
    holds: impl Fn(Rect) -> bool,
) -> Result<Rect, ProbeFailure> {
    let mut last = ProbeFailure::Failed(format!("{label}: no read completed"));
    for attempt in 0..FRAME_WAIT_ATTEMPTS {
        last = match live_frame(desktop, window_id, label) {
            Ok(frame) if holds(frame) => return Ok(frame),
            Ok(frame) => ProbeFailure::Failed(format!("{label} never settled: frame {frame:?}")),
            Err(failure) => failure,
        };
        if attempt + 1 < FRAME_WAIT_ATTEMPTS {
            pump_main_loop(FRAME_WAIT_INTERVAL);
        }
    }
    Err(last)
}

/// Read a window's frame until it stops reporting the pre-write frame.
///
/// A write request returns before the application moves the window, and the
/// WindowServer frame lands a few turns later still. Polling only while the
/// frame equals the frame read before the write keeps a genuine `refused`
/// verdict for a request the application really ignored, instead of turning
/// write latency into a false one.
pub(super) fn wait_for_geometry(
    desktop: &SystemDesktop,
    window_id: WindowId,
    before: Rect,
    label: &str,
) -> Result<Rect, ProbeFailure> {
    let mut observed = live_frame(desktop, window_id, label)?;
    for _ in 1..FRAME_WAIT_ATTEMPTS {
        if !FloatingGeometry::rects_equal(observed, before) {
            break;
        }
        pump_main_loop(FRAME_WAIT_INTERVAL);
        observed = live_frame(desktop, window_id, label)?;
    }
    Ok(observed)
}

/// One window's live AX facts, with the same gone-versus-busy split as
/// [`live_frame`].
pub(super) fn live_window_facts(
    desktop: &(impl FrameInventory + LiveAxReading),
    window_id: WindowId,
    label: &str,
) -> Result<slat_platform_api::legacy::LiveWindow, ProbeFailure> {
    let read = read_live_window_fact(desktop, window_id).map_err(|error| {
        ProbeFailure::Failed(format!(
            "{label}: WindowServer inventory unreadable: {error}"
        ))
    })?;
    if !read.exists() {
        return Err(ProbeFailure::Failed(format!(
            "{label}: window #{} does not exist; the WindowServer inventory does not list it",
            window_id.0
        )));
    }
    match read.facts() {
        Some(facts) => Ok(facts.clone()),
        None => Err(ProbeFailure::Unverified(format!(
            "{label}: window #{} still exists in the WindowServer inventory but its application \
             did not answer Accessibility ({})",
            window_id.0,
            read.problem()
        ))),
    }
}

/// Poll one window's live facts until the predicate holds.
pub(crate) fn wait_for_live_fact(
    desktop: &(impl FrameInventory + LiveAxReading),
    window_id: WindowId,
    label: &str,
    attempts: usize,
    holds: impl Fn(&slat_platform_api::legacy::LiveWindow) -> bool,
) -> Result<(), ProbeFailure> {
    let mut last = ProbeFailure::Failed(format!("{label}: no read completed"));
    for attempt in 0..attempts {
        last = match live_window_facts(desktop, window_id, label) {
            Ok(facts) if holds(&facts) => return Ok(()),
            Ok(_) => ProbeFailure::Failed(format!("{label} never settled")),
            Err(failure) => failure,
        };
        if attempt + 1 < attempts {
            pump_main_loop(FRAME_WAIT_INTERVAL);
        }
    }
    Err(last)
}

/// Enumerate windows through the shared bounded retry.
///
/// `windows` answers from the AX snapshot, which this probe's own observer
/// keeps invalidating. Filters only the snapshot can express (own-process
/// windows, off-screen windows, sub-50pt handle windows, AX subroles) still
/// need it, so a `warming` / `invalidated` generation is retried instead of
/// failing the case.
pub(crate) fn read_windows_settled(
    desktop: &impl WindowReading,
    filter: WindowFilterOptions,
    display: Option<&DisplayId>,
    label: &str,
) -> Result<Vec<Window>, ProbeFailure> {
    retry_window_read_with_budget(
        label,
        ENUMERATION_ATTEMPTS,
        ENUMERATION_INTERVAL,
        ENUMERATION_BUDGET,
        || desktop.windows(filter, display),
    )
}

/// The on-screen WindowServer inventory, with the AX snapshot as fallback.
///
/// CoreGraphics answers without pinning a snapshot generation. An inventory
/// that cannot answer at all (the port is denied or the list is unreadable)
/// falls back to the snapshot, so a slow capture cannot fail an enumeration
/// the AX path could still serve.
pub(crate) fn read_on_screen_windows(
    desktop: &impl WindowReading,
    label: &str,
) -> Result<Vec<Window>, ProbeFailure> {
    match retry_window_read(label, || desktop.window_rects(None)) {
        Ok(windows) => Ok(windows),
        Err(_) => read_windows_settled(
            desktop,
            WindowFilterOptions::on_screen_any_window(),
            None,
            label,
        ),
    }
}

fn retry_window_read(
    label: &str,
    mut read: impl FnMut() -> Result<Vec<Window>, ReadError>,
) -> Result<Vec<Window>, ProbeFailure> {
    retry_window_read_with_budget(
        label,
        READ_ATTEMPTS,
        READ_INTERVAL,
        READ_INTERVAL * (READ_ATTEMPTS as u32 - 1),
        &mut read,
    )
}

fn retry_window_read_with_budget(
    label: &str,
    attempts: usize,
    interval: Duration,
    budget: Duration,
    mut read: impl FnMut() -> Result<Vec<Window>, ReadError>,
) -> Result<Vec<Window>, ProbeFailure> {
    let started = Instant::now();
    let mut last_error = None;
    for attempt in 0..attempts {
        match read() {
            Ok(windows) => return Ok(windows),
            Err(error) if read_is_retryable(&error) => last_error = Some(error.to_string()),
            Err(error) => return Err(ProbeFailure::Failed(format!("{label}: {error}"))),
        }
        if attempt + 1 < attempts {
            let remaining = budget.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                break;
            }
            thread::sleep(interval.min(remaining));
        }
    }
    Err(ProbeFailure::Failed(format!(
        "{label}: {}",
        last_error.unwrap_or_else(|| "window enumeration was unreadable".into())
    )))
}
