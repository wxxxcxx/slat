use super::overlay_hit::{OVERLAY_HIT_ATTEMPTS, OVERLAY_HIT_INTERVAL};
use super::pointer::{center, pump_main_loop};
use crate::*;
use slat_platform_api::legacy::ProcessId;
use slat_platform_macos::SystemInteraction;

/// The window a WindowServer hit test must report for one probe point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExpectedHit {
    /// A point inside the panel's input shape: the panel itself wins.
    Panel,
    /// A point outside the shape: any window but the panel wins.
    AnythingElse,
}

/// Whether `hit` already reflects the committed input shape.
pub(super) fn hit_is_settled(window_number: isize, expected: ExpectedHit, hit: isize) -> bool {
    match expected {
        ExpectedHit::Panel => hit == window_number,
        ExpectedHit::AnythingElse => hit != window_number,
    }
}

/// Whether WindowServer has committed the Underlay panel state the probe
/// installed: the panel is not reported off screen, and the hit test agrees
/// with the expected shape.
///
/// `windowserver_is_onscreen` is `None` while the window is absent from the
/// CoreGraphics list or unreadable; only an explicit `false` blocks the read.
pub(super) fn panel_read_settled(
    window_number: isize,
    expected: ExpectedHit,
    windowserver_is_onscreen: Option<bool>,
    hit: isize,
) -> bool {
    windowserver_is_onscreen != Some(false) && hit_is_settled(window_number, expected, hit)
}

/// Poll until `poll` reports a settled observation, calling `wait` between
/// attempts. Returns `None` when the bounded budget runs out.
pub(crate) fn retry_settled<T>(
    attempts: usize,
    mut poll: impl FnMut() -> Option<T>,
    mut wait: impl FnMut(),
) -> Option<T> {
    for attempt in 0..attempts {
        if let Some(settled) = poll() {
            return Some(settled);
        }
        if attempt + 1 < attempts {
            wait();
        }
    }
    None
}

/// Whether the probe process owns the AppKit frontmost slot.
///
/// `NSWindow.windowNumber(at:)` only performs a geometric WindowServer hit test
/// while the calling application is frontmost. A non-front caller is answered
/// with the frontmost application's key window for every point, so an
/// underlay-contract read issued then measures a foreign window and reports a
/// z-order regression the product does not have.
fn probe_is_frontmost() -> bool {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .is_some_and(|application| application.processIdentifier() == std::process::id() as i32)
}

/// The application currently frontmost, named for a refusal message.
fn frontmost_application() -> (i32, Option<String>) {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|application| {
            (
                application.processIdentifier(),
                application.localizedName().map(|name| name.to_string()),
            )
        })
        .unwrap_or((-1, None))
}

/// Put the probe in front and prove it, because the underlay contract's
/// WindowServer hit tests are only truthful for the frontmost application.
///
/// The standalone AppKit repro that pinned this defect needed the `.regular`
/// activation policy; the probe normally runs as an `.accessory` app. Failing
/// to become frontmost is a failure, never a silent read of another
/// application's window.
///
/// Returns the process that was frontmost before the probe took the front, so
/// [`restore_previous_frontmost`] can hand it back: a probe left frontmost
/// keeps the fixture helper from taking the front, which makes the later
/// capability self-check and focus facts measure the wrong application.
pub(super) fn activate_probe_for_windowserver_reads(
    marker: MainThreadMarker,
) -> Result<Option<i32>, ProbeFailure> {
    let own_pid = std::process::id() as i32;
    let previous = frontmost_application().0;
    let previous = (previous > 0 && previous != own_pid).then_some(previous);
    let application = NSApplication::sharedApplication(marker);
    if !application.setActivationPolicy(NSApplicationActivationPolicy::Regular) {
        return Err(ProbeFailure::Failed(
            "the system probe could not take the regular activation policy its underlay hit \
             tests need"
                .into(),
        ));
    }
    // `NSRunningApplication.activate` (even with the deprecated ignoring flag)
    // returned false and left the previous application frontmost on macOS 27;
    // the `NSApplication` activation entry point is what actually takes the
    // front for this bundle-less probe.
    #[allow(deprecated)]
    application.activateIgnoringOtherApps(true);
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if probe_is_frontmost() {
            return Ok(previous);
        }
        if Instant::now() >= deadline {
            let (pid, name) = frontmost_application();
            return Err(ProbeFailure::Failed(format!(
                "the underlay contract must run while the system probe is frontmost, but \
                 {name:?} (pid {pid}) is; NSWindow.windowNumber(at:) only runs a geometric hit \
                 test for the frontmost application, so this run cannot assert the underlay \
                 input shape"
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

/// Hand the front back to the application that had it before the hit tests, and
/// return to the accessory policy the probe launched with.
///
/// This is not cosmetic: macOS's cooperative activation lets an application
/// reclaim the front from the process that just took it, but it does not let
/// the probe hand the front to a third application. Leaving the probe active
/// therefore starves the fixture helper that launches next.
pub(super) fn restore_previous_frontmost(
    marker: MainThreadMarker,
    previous: Option<i32>,
) -> Result<(), ProbeFailure> {
    let application = NSApplication::sharedApplication(marker);
    let _ = application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    if let Some(previous) = previous
        && let Some(previous_application) =
            NSRunningApplication::runningApplicationWithProcessIdentifier(previous)
    {
        let _ = previous_application.activateWithOptions(NSApplicationActivationOptions::empty());
        let deadline = Instant::now() + Duration::from_secs(1);
        while probe_is_frontmost() && Instant::now() < deadline {
            pump_main_loop(Duration::from_millis(50));
        }
    }
    if probe_is_frontmost() {
        return Err(ProbeFailure::Failed(
            "the underlay contract could not hand the front back to the application that had \
             it; a probe left frontmost keeps the fixture helper from taking the front"
                .into(),
        ));
    }
    Ok(())
}

/// The on-screen rectangles that out-stack the probe's `BelowNormal(-1)` panel.
///
/// Once the caller is frontmost, `NSWindow.windowNumber(at:)` is a geometric
/// WindowServer hit test across the whole desktop, not a query scoped to this
/// application: a `BelowNormal` panel loses to every window at
/// `NSNormalWindowLevel` or above that covers the point. ADR-0038 accepts
/// exactly that ("handles reachable only on uncovered pixels"), so the probe's
/// synthetic handles have to sit on pixels no such window covers.
pub(super) fn hit_test_cover_rects(own_process: ProcessId) -> Result<Vec<Rect>, ProbeFailure> {
    let windows = SystemDesktop::new()
        .on_screen_window_records()
        .map_err(|error| {
            ProbeFailure::Failed(format!(
                "read on-screen windows for underlay handle placement: {error}"
            ))
        })?;
    let cover_level = (NSNormalWindowLevel - 1) as i32;
    Ok(windows
        .into_iter()
        .filter(|window| window.pid != own_process && window.layer.raw() >= cover_level)
        .filter_map(|window| window.cg_bounds)
        .collect())
}

/// Whether two half-open rectangles overlap.
pub(super) fn rects_overlap(left: Rect, right: Rect) -> bool {
    left.origin.x < right.origin.x + right.size.width
        && right.origin.x < left.origin.x + left.size.width
        && left.origin.y < right.origin.y + right.size.height
        && right.origin.y < left.origin.y + left.size.height
}

/// Every candidate origin along one axis: a fixed grid, plus the far edge so a
/// strip shorter than the step is still searched.
fn scan_axis(origin: f64, extent: f64, size: f64, step: f64) -> impl Iterator<Item = f64> {
    let last = origin + extent - size;
    let mut positions = Vec::new();
    if size > 0.0 && extent >= size {
        let mut position = origin;
        while position <= last {
            positions.push(position);
            position += step;
        }
        if positions
            .last()
            .is_none_or(|value| (value - last).abs() > f64::EPSILON)
        {
            positions.push(last);
        }
    }
    positions.into_iter()
}

/// The first rectangle of `width`x`height` inside `bounds`, scanning from the
/// bounds' top-left, that overlaps neither `blocked` nor `occupied`.
pub(super) fn find_uncovered_rect(
    bounds: Rect,
    width: f64,
    height: f64,
    blocked: &[Rect],
    occupied: &[Rect],
) -> Option<Rect> {
    // 8 pt keeps every free interval at least as wide as either handle on the
    // grid (the Slot Drag Handle is 24x18, the Split Handle 8x64) while keeping
    // the scan bounded.
    const STEP: f64 = 8.0;
    for y in scan_axis(bounds.origin.y, bounds.size.height, height, STEP) {
        for x in scan_axis(bounds.origin.x, bounds.size.width, width, STEP) {
            let candidate = Rect::new(x, y, width, height);
            if blocked
                .iter()
                .chain(occupied.iter())
                .all(|rect| !rects_overlap(candidate, *rect))
            {
                return Some(candidate);
            }
        }
    }
    None
}

/// The first uncovered pixel rect for one synthetic handle, or a failure that
/// names why the contract cannot be asserted truthfully.
pub(super) fn place_uncovered_handle(
    bounds: Rect,
    width: f64,
    height: f64,
    blocked: &[Rect],
    occupied: &[Rect],
    label: &str,
) -> Result<Rect, ProbeFailure> {
    find_uncovered_rect(bounds, width, height, blocked, occupied).ok_or_else(|| {
        ProbeFailure::Failed(format!(
            "the underlay {label} has no uncovered pixel in the display visible frame \
             {bounds:?}: {} on-screen window(s) at or above normal level cover it. ADR-0038 \
             only makes handles reachable on pixels no window covers, so the probe has no \
             truthful placement to assert.",
            blocked.len()
        ))
    })
}

/// The WindowServer's answer to "which window receives a mouse-down here".
fn hit_test_at(marker: MainThreadMarker, rect: Rect, primary_height: f64) -> isize {
    let point = center(rect);
    NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(
        NSPoint::new(point.x, primary_height - point.y),
        0,
        marker,
    )
}

/// Wait for a WindowServer-committed panel hit test, reading the panel's
/// on-screen fact through its presenter (a borrowed reader, so callers keep
/// mutating their presenters between rounds). One helper serves the Underlay
/// contract (`verify_underlay_contract`) and the Overlay slot contract
/// (`verify_overlay_slot_contract`).
pub(super) fn wait_for_panel_hit_with<T>(
    marker: MainThreadMarker,
    presenter: &T,
    window_number: isize,
    rect: Rect,
    primary_height: f64,
    expected: ExpectedHit,
    label: &str,
) -> Result<(), ProbeFailure>
where
    T: PanelHitFacts,
{
    wait_for_panel_hit(
        marker,
        &mut || presenter.windowserver_is_onscreen(window_number),
        window_number,
        rect,
        primary_height,
        expected,
        label,
    )
}

/// The on-screen fact one resident panel reports, keyed by window number.
pub(super) trait PanelHitFacts {
    fn windowserver_is_onscreen(&self, window_number: isize) -> Option<bool>;
}

impl PanelHitFacts for slat_platform_macos::SystemUnderlay {
    fn windowserver_is_onscreen(&self, window_number: isize) -> Option<bool> {
        self.panel_attributes()
            .iter()
            .find(|attributes| attributes.window_number == window_number)
            .and_then(|attributes| attributes.windowserver_is_onscreen)
    }
}

impl PanelHitFacts for SystemInteraction {
    fn windowserver_is_onscreen(&self, window_number: isize) -> Option<bool> {
        self.overlay_panel_facts()
            .iter()
            .find(|panel| panel.window_number == window_number)
            .and_then(|panel| panel.windowserver_is_onscreen)
    }
}

/// Wait for WindowServer to commit a panel's frame and input shape that the
/// preceding presentation pass installed, then assert the hit test at `rect`.
///
/// `NSWindow.windowNumber(at:)` is answered by the WindowServer, so reading it
/// in the same run loop turn as `orderFrontRegardless` or a shape install can
/// observe the previous frame. Pumping the main loop between bounded attempts
/// is the minimum wait that makes the read truthful: a fixed sleep would be
/// both slower and no more correct, and skipping the assertion would hide a
/// real shape regression.
///
/// The WindowServer only runs that geometric hit test for the frontmost
/// application; a non-front caller gets the frontmost application's key window
/// for every point. A read without the probe in front is therefore refused
/// loudly instead of silently measuring a foreign window.
pub(super) fn wait_for_panel_hit(
    marker: MainThreadMarker,
    onscreen: &mut dyn FnMut() -> Option<bool>,
    window_number: isize,
    rect: Rect,
    primary_height: f64,
    expected: ExpectedHit,
    label: &str,
) -> Result<(), ProbeFailure> {
    if !probe_is_frontmost() {
        let (pid, name) = frontmost_application();
        return Err(ProbeFailure::Failed(format!(
            "panel probe: {label} would read the WindowServer while {name:?} \
             (pid {pid}) is frontmost; only the frontmost application gets a geometric \
             NSWindow.windowNumber(at:) answer, so this read is refused instead of measuring \
             another application's window"
        )));
    }
    let mut last_hit = 0;
    let mut last_onscreen = None;
    let settled = retry_settled(
        OVERLAY_HIT_ATTEMPTS,
        || {
            last_onscreen = onscreen();
            last_hit = hit_test_at(marker, rect, primary_height);
            panel_read_settled(window_number, expected, last_onscreen, last_hit).then_some(())
        },
        || pump_main_loop(OVERLAY_HIT_INTERVAL),
    );
    if settled.is_some() {
        return Ok(());
    }
    let expectation = match expected {
        ExpectedHit::Panel => format!("panel #{window_number}"),
        ExpectedHit::AnythingElse => format!("any window other than panel #{window_number}"),
    };
    Err(ProbeFailure::Failed(format!(
        "panel probe: {label} at {:?} expected {expectation}, got window #{last_hit} \
         after {OVERLAY_HIT_ATTEMPTS} pumped attempts
         (panel #{window_number} windowserver_is_onscreen={last_onscreen:?})",
        center(rect)
    )))
}
