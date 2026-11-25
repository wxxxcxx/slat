use super::*;

/// A probe engine that owns one current Known Space.
///
/// Member operations are no-ops without an active Space, so the probe creates and
/// selects its Space first instead of writing into a Space-less engine and then
/// reading an empty projection back.
pub(super) fn probe_engine(config: LayoutConfig) -> EngineState {
    let mut engine = EngineState::new(config);
    let space = spool_domain::SpaceId(1);
    engine.ensure_space(space);
    engine.switch_space(space);
    engine
}

/// The container rect a single window would occupy in `screen_bounds`.
pub(super) fn container_geometry_for(window_id: WindowId, screen_bounds: Rect) -> Rect {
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
    let mut engine = probe_engine(config);
    engine.retile(&[window_id], screen_bounds);
    engine
        .current_space_view()
        .and_then(|view| {
            view.spine_tree()
                .compute_layout(screen_bounds)
                .into_values()
                .next()
        })
        .unwrap_or_default()
}

const WRITE_SETTLE_TIMEOUT: Duration = Duration::from_secs(2);
const WRITE_SETTLE_INTERVAL: Duration = Duration::from_millis(50);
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
const ENUMERATION_ATTEMPTS: usize = 3;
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

fn frame_from_window_server(windows: &[Window], window_id: WindowId) -> Option<(ProcessId, Rect)> {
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
pub(super) fn windows_under_point_in_order(windows: &[Window], point: Point) -> Vec<WindowId> {
    windows
        .iter()
        .filter(|window| {
            window
                .cg_bounds
                .is_some_and(|bounds| spool_domain::contains_point(bounds, point))
        })
        .map(|window| window.id)
        .collect()
}

/// A source that is not ready yet names a snapshot generation on its way
/// (`warming` / `invalidated`), not a window that is gone, so a bounded retry
/// can settle the read. Every other error is permanent for this read.
fn read_is_retryable(error: &ReadError) -> bool {
    matches!(error, ReadError::Unavailable(_))
}

/// A window's owning process and frame, retried within a fixed budget.
pub(super) fn observed_window(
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

pub(super) fn observed_frame(
    desktop: &SystemDesktop,
    window_id: WindowId,
    label: &str,
) -> Result<Rect, ProbeFailure> {
    observed_window(desktop, window_id, label).map(|(_, frame)| frame)
}

/// The one-window AX facts a case needs, without the shared snapshot.
///
/// `SystemDesktop` answers these as live facts for a window the caller already
/// identified in the WindowServer record. The probe keeps them behind a trait
/// so the bounded-retry policy stays testable with a scripted reader.
pub(super) trait LiveAxReading {
    fn live_ax_facts(&self, window: &Window) -> Result<spool_domain::LiveWindow, ReadError>;
    fn live_ax_limits(&self, window: &Window) -> Result<spool_domain::WindowLimits, ReadError>;
}

impl LiveAxReading for SystemDesktop {
    fn live_ax_facts(&self, window: &Window) -> Result<spool_domain::LiveWindow, ReadError> {
        SystemDesktop::live_window_facts(self, window)
    }

    fn live_ax_limits(&self, window: &Window) -> Result<spool_domain::WindowLimits, ReadError> {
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
const DIRECT_AX_ATTEMPTS: usize = 3;
const DIRECT_AX_INTERVAL: Duration = Duration::from_millis(100);

/// A `cannotComplete` from one application is transient; everything else is
/// permanent for this read.
fn direct_ax_is_retryable(error: &ReadError) -> bool {
    matches!(error, ReadError::Timeout(_) | ReadError::Unavailable(_))
}

/// The helper's own AX facts, read for the window the WindowServer already
/// identified.
pub(super) fn read_live_ax_facts_settled(
    desktop: &impl LiveAxReading,
    window: &Window,
    label: &str,
) -> Result<spool_domain::LiveWindow, ProbeFailure> {
    read_live_ax_facts_with(desktop, window, label, || {
        pump_main_loop(DIRECT_AX_INTERVAL);
    })
}

/// The retry policy of [`read_live_ax_facts_settled`], with the wait split out
/// so the transient-versus-permanent decision stays testable without a run
/// loop.
fn read_live_ax_facts_with(
    desktop: &impl LiveAxReading,
    window: &Window,
    label: &str,
    mut wait: impl FnMut(),
) -> Result<spool_domain::LiveWindow, ProbeFailure> {
    read_direct_ax_with(label, || desktop.live_ax_facts(window), &mut wait)
}

/// The helper's size limits, read from SkyLight with one window's AX fill.
pub(super) fn read_live_ax_limits_settled(
    desktop: &impl LiveAxReading,
    window: &Window,
    label: &str,
) -> Result<spool_domain::WindowLimits, ProbeFailure> {
    read_live_ax_limits_with(desktop, window, label, || {
        pump_main_loop(DIRECT_AX_INTERVAL);
    })
}

fn read_live_ax_limits_with(
    desktop: &impl LiveAxReading,
    window: &Window,
    label: &str,
    mut wait: impl FnMut(),
) -> Result<spool_domain::WindowLimits, ProbeFailure> {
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

/// Enumerate windows through the shared bounded retry.
///
/// `windows` answers from the AX snapshot, which this probe's own observer
/// keeps invalidating. Filters only the snapshot can express (own-process
/// windows, off-screen windows, sub-50pt handle windows, AX subroles) still
/// need it, so a `warming` / `invalidated` generation is retried instead of
/// failing the case.
pub(super) fn read_windows_settled(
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
pub(super) fn read_on_screen_windows(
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

pub(super) fn frame_matches(actual: Rect, expected: Rect) -> bool {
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
fn wait_for_frame(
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
pub(super) fn request_write_until_applied(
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

fn log_observed_frame(event: &str, label: &str, frame: Rect) {
    probe_log!(
        "{event}={label} frame:{:.0}x{:.0} at {:.0},{:.0}",
        frame.size.width,
        frame.size.height,
        frame.origin.x,
        frame.origin.y
    );
}

pub(super) fn assert_eq_rect(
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

pub(super) fn probe_focus(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    screen: Rect,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 3 {
        return Err(ProbeFailure::Failed(format!(
            "focus probe needs three helper windows, got {window_ids:?}"
        )));
    }
    let (window_a, window_b, window_c) = (window_ids[0], window_ids[1], window_ids[2]);
    // The probe drives the production Focus command over a Known Space instead of
    // owning a second Tree: the tiling world is drained into the current Space
    // once, then every expectation comes back from the read-only projection. The
    // bounds keep the drain a horizontal split of `window_a` beside a vertical
    // split of `window_b` over `window_c` on any display, because focus
    // navigation walks structure and the probe places no window from this layout.
    let focus_bounds = Rect::new(screen.origin.x, screen.origin.y, 1_200.0, 800.0);
    let mut engine = probe_engine(LayoutConfig::default());
    engine.retile(&[window_a, window_b, window_c], focus_bounds);
    let writer = SystemWindowWriter::new();
    let mut backdrop = SystemBackdrop::new(BackdropPresentationSpec::default())
        .map_err(|error| ProbeFailure::Failed(format!("create focus backdrop: {error}")))?;

    focus_command(
        &mut engine,
        spool_domain::FocusCommand::Right,
        Some(window_b),
        "right",
    )?;
    verify_focus_target(desktop, &writer, window_b, window_ids, "right")?;
    present_and_verify_bubble(&mut backdrop, &engine, screen, "right leaf")?;

    focus_command(
        &mut engine,
        spool_domain::FocusCommand::Down,
        Some(window_c),
        "down",
    )?;
    verify_focus_target(desktop, &writer, window_c, window_ids, "down")?;
    focus_command(
        &mut engine,
        spool_domain::FocusCommand::Up,
        Some(window_b),
        "up",
    )?;
    verify_focus_target(desktop, &writer, window_b, window_ids, "up")?;
    focus_command(
        &mut engine,
        spool_domain::FocusCommand::Left,
        Some(window_a),
        "left",
    )?;
    verify_focus_target(desktop, &writer, window_a, window_ids, "left")?;

    focus_command(
        &mut engine,
        spool_domain::FocusCommand::Next,
        Some(window_b),
        "next",
    )?;
    verify_focus_target(desktop, &writer, window_b, window_ids, "next")?;
    present_and_verify_bubble(&mut backdrop, &engine, screen, "next window")?;
    focus_command(
        &mut engine,
        spool_domain::FocusCommand::Prev,
        Some(window_a),
        "prev",
    )?;
    verify_focus_target(desktop, &writer, window_a, window_ids, "prev")?;

    backdrop.present(None, &[]);
    if backdrop.is_visible() {
        return Err(ProbeFailure::Failed(
            "focus backdrop stayed visible after present(None)".into(),
        ));
    }
    probe_log!("focus_bubble=hidden");

    let floating = focus_surfaces(
        engine
            .current_space_view()
            .map(|view| view.spine_tree())
            .as_ref(),
        &FocusOwner::Floating(window_b),
        screen,
    );
    if !floating.is_empty() {
        return Err(ProbeFailure::Failed(
            "floating focus owner produced a tiling bubble placement".into(),
        ));
    }
    backdrop.present(engine.current_space(), &floating);
    if backdrop.is_visible() {
        return Err(ProbeFailure::Failed(
            "ownership switch to floating left the tiling bubble visible".into(),
        ));
    }
    probe_log!("focus_owner=floating bubble:hidden");
    Ok(())
}

fn focus_surfaces(
    tree: Option<&spool_domain::ContainerTree>,
    owner: &FocusOwner,
    screen: Rect,
) -> Vec<BackdropSurface> {
    let Some(tree) = tree else {
        return Vec::new();
    };
    let candidates = BackdropCandidates {
        focus: owner.tiling_window_id(),
        ..BackdropCandidates::default()
    };
    spool_domain::backdrop_surfaces(
        tree,
        screen,
        screen,
        &BackdropPresentationSpec::default(),
        &candidates,
    )
}

/// Runs one Focus command through the engine entry and checks the window it
/// reports. The expected window is the probe's own intent for the direction, so
/// the assertion never re-derives the walk it is checking.
fn focus_command(
    engine: &mut EngineState,
    command: spool_domain::FocusCommand,
    expected_window: Option<WindowId>,
    label: &str,
) -> Result<(), ProbeFailure> {
    let outcome = engine.execute(EngineCommand::Focus {
        command,
        floating_entry: None,
    });
    let EngineCommandResult::Focused {
        focused_window,
        changed,
        ..
    } = outcome
    else {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus command did not report a focus result: {outcome:?}"
        )));
    };
    if focused_window != expected_window {
        return Err(ProbeFailure::Failed(format!(
            "{label} focused {focused_window:?}, expected {expected_window:?}"
        )));
    }
    if !changed {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus command reported no change"
        )));
    }
    Ok(())
}

pub(super) fn probe_floating(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    screen: Rect,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 4 {
        return Err(ProbeFailure::Failed(format!(
            "floating probe needs four helper windows, got {window_ids:?}"
        )));
    }
    let window_a = window_ids[0];
    let window_b = window_ids[1];
    let window_c = window_ids[2];
    let fixed_window = window_ids[3];
    let writer = SystemWindowWriter::new();

    writer.activate(window_c).map_err(|error| {
        ProbeFailure::Failed(format!("bring floating helper app forward: {error}"))
    })?;
    pump_main_loop(Duration::from_millis(120));
    for window_id in [window_a, window_b, window_c] {
        writer.raise(window_id).map_err(|error| {
            ProbeFailure::Failed(format!("floating raise {window_id:?}: {error}"))
        })?;
        pump_main_loop(Duration::from_millis(80));
    }
    probe_log!(
        "floating_raise=accepted windows:{:?} visible_stack:human_verify",
        [window_a, window_b, window_c]
    );

    let mut engine = probe_engine(LayoutConfig::default());
    engine.retile(&[window_a, window_b], screen);
    engine.add_floating_window(window_c);
    engine.add_floating_window(fixed_window);
    if !engine.focus_floating_window(fixed_window) {
        return Err(ProbeFailure::Failed(
            "floating engine did not accept a real helper window".into(),
        ));
    }
    engine.remove_window(fixed_window);
    if engine.focus_owner() != FocusOwner::Floating(window_c) {
        return Err(ProbeFailure::Failed(format!(
            "focus fallback after losing the top float was {:?}",
            engine.focus_owner()
        )));
    }
    writer
        .activate(window_c)
        .map_err(|error| ProbeFailure::Failed(format!("fallback float activate: {error}")))?;
    thread::sleep(Duration::from_millis(150));
    if desktop
        .focused_window()
        .map_err(|error| ProbeFailure::Failed(format!("fallback focused read: {error}")))?
        .map(|window| window.id())
        != Some(window_c)
    {
        return Err(ProbeFailure::Failed(
            "focus fallback chose the wrong surviving floating window".into(),
        ));
    }
    probe_log!("floating_focus_fallback=surviving_float:{}", window_c.0);

    let mut conversion = probe_engine(LayoutConfig::default());
    conversion.retile(&[window_a, window_b], screen);
    if !matches!(
        conversion.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(spool_domain::WindowClass::Floating)
        }
    ) {
        return Err(ProbeFailure::Failed(
            "tree-to-floating probe did not report floating".into(),
        ));
    }
    let to_floating = conversion.current_space_view().ok_or_else(|| {
        ProbeFailure::Failed("tree-to-floating probe has no current Known Space".into())
    })?;
    if to_floating
        .spine_tree()
        .all_window_ids()
        .contains(&window_a)
        || !to_floating.floating_layer().contains(window_a)
    {
        return Err(ProbeFailure::Failed(
            "tree-to-floating probe left the window in both layers or neither".into(),
        ));
    }
    let back_to_tree = conversion.execute(EngineCommand::ToggleFloating);
    let restored = conversion.current_space_view().ok_or_else(|| {
        ProbeFailure::Failed("floating-to-tree probe has no current Known Space".into())
    })?;
    if !matches!(
        back_to_tree,
        EngineCommandResult::ToggledFloating {
            layer: Some(spool_domain::WindowClass::Tiled)
        }
    ) || restored.floating_layer().contains(window_a)
        || !restored.spine_tree().all_window_ids().contains(&window_a)
    {
        return Err(ProbeFailure::Failed(
            "floating-to-tree probe did not restore one layer ownership".into(),
        ));
    }
    probe_log!("tree_floating_conversion=round_trip window:{}", window_a.0);

    let before = desktop
        .live_window(window_a)
        .map_err(|error| ProbeFailure::Failed(format!("floating move read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("floating move frame was unreadable".into()))?;
    let requested_move = FloatingGeometry::move_target(before, FocusDirection::Right);
    writer
        .place(window_a, requested_move, false)
        .map_err(|error| ProbeFailure::Failed(format!("floating move write: {error}")))?;
    let observed_move = desktop
        .live_window(window_a)
        .map_err(|error| ProbeFailure::Failed(format!("floating move readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| {
            ProbeFailure::Failed("floating move readback frame was unreadable".into())
        })?;
    let move_outcome = FloatingGeometry::outcome(before, requested_move, observed_move);
    if move_outcome != GeometryOutcome::Applied {
        return Err(ProbeFailure::Failed(format!(
            "real floating move was not applied: {move_outcome}"
        )));
    }
    probe_log!(
        "floating_move=accepted outcome:applied frame:{:.0}x{:.0} at {:.0},{:.0}",
        observed_move.size.width,
        observed_move.size.height,
        observed_move.origin.x,
        observed_move.origin.y
    );

    // The helper can already be at its maximum height after earlier real-write
    // probes. Shrink instead of growing so this assertion exercises AX resize
    // without depending on the current frame's remaining headroom.
    let requested_resize = FloatingGeometry::resize_target(observed_move, FocusDirection::Up);
    writer
        .place(window_a, requested_resize, false)
        .map_err(|error| ProbeFailure::Failed(format!("floating resize write: {error}")))?;
    let observed_resize = desktop
        .live_window(window_a)
        .map_err(|error| ProbeFailure::Failed(format!("floating resize readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| {
            ProbeFailure::Failed("floating resize readback frame was unreadable".into())
        })?;
    let resize_outcome =
        FloatingGeometry::outcome(observed_move, requested_resize, observed_resize);
    if resize_outcome != GeometryOutcome::Applied {
        return Err(ProbeFailure::Failed(format!(
            "real floating resize was not applied: {resize_outcome}"
        )));
    }
    probe_log!(
        "floating_resize=accepted outcome:applied frame:{:.0}x{:.0} at {:.0},{:.0}",
        observed_resize.size.width,
        observed_resize.size.height,
        observed_resize.origin.x,
        observed_resize.origin.y
    );

    // Earlier screen-boundary moves can leave the helper exactly at its minimum
    // width. A second below-minimum request is then genuinely refused rather than
    // clamped, so establish a known above-minimum baseline before asserting clamp.
    let clamp_baseline_request = Rect::new(
        screen.origin.x + 20.0,
        screen.origin.y + 20.0,
        MIN_SIZE + 100.0,
        observed_resize.size.height,
    );
    writer
        .place(window_a, clamp_baseline_request, false)
        .map_err(|error| ProbeFailure::Failed(format!("floating clamp baseline write: {error}")))?;
    let clamp_baseline = desktop
        .live_window(window_a)
        .map_err(|error| {
            ProbeFailure::Failed(format!("floating clamp baseline readback: {error}"))
        })?
        .and_then(|window| window.frame)
        .ok_or_else(|| {
            ProbeFailure::Failed("floating clamp baseline frame was unreadable".into())
        })?;
    let clamp_baseline_outcome =
        FloatingGeometry::outcome(observed_resize, clamp_baseline_request, clamp_baseline);
    if clamp_baseline_outcome != GeometryOutcome::Applied {
        return Err(ProbeFailure::Failed(format!(
            "real floating clamp baseline was not applied: {clamp_baseline_outcome}"
        )));
    }

    let clamped_request = Rect::new(
        clamp_baseline.origin.x,
        clamp_baseline.origin.y,
        MIN_SIZE - 100.0,
        clamp_baseline.size.height,
    );
    let _ = writer.place(window_a, clamped_request, false);
    let clamped_observed = desktop
        .live_window(window_a)
        .map_err(|error| ProbeFailure::Failed(format!("floating clamp readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("floating clamp frame was unreadable".into()))?;
    let clamp_outcome =
        FloatingGeometry::outcome(clamp_baseline, clamped_request, clamped_observed);
    let GeometryOutcome::Clamped(_) = clamp_outcome else {
        return Err(ProbeFailure::Failed(format!(
            "real below-minimum resize did not report a clamp: {clamp_outcome}"
        )));
    };
    probe_log!(
        "floating_resize=clamped requested:{:.0} observed:{:.0}",
        clamped_request.size.width,
        clamped_observed.size.width
    );

    let fixed = desktop
        .live_window(fixed_window)
        .map_err(|error| ProbeFailure::Failed(format!("fixed floating window read: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed("fixed floating helper disappeared".into()))?;
    if fixed.is_resizable {
        return Err(ProbeFailure::Failed(
            "fixed helper unexpectedly accepted AXSize writes".into(),
        ));
    }
    let refused = GeometryOutcome::Refused;
    probe_log!(
        "floating_resize=refused capability:resizable:{} outcome:{refused}",
        fixed.is_resizable
    );
    Ok(())
}

fn verify_focus_target(
    desktop: &SystemDesktop,
    writer: &SystemWindowWriter,
    expected: WindowId,
    helper_windows: &[WindowId],
    label: &str,
) -> Result<(), ProbeFailure> {
    writer
        .activate(expected)
        .map_err(|error| ProbeFailure::Failed(format!("{label} activate: {error}")))?;
    thread::sleep(Duration::from_millis(120));
    writer
        .raise(expected)
        .map_err(|error| ProbeFailure::Failed(format!("{label} AXRaise: {error}")))?;
    thread::sleep(Duration::from_millis(250));
    let focused = desktop
        .focused_window()
        .map_err(|error| ProbeFailure::Failed(format!("{label} focused read: {error}")))?
        .map(|window| window.id());
    if focused != Some(expected) {
        return Err(ProbeFailure::Failed(format!(
            "{label} focused window mismatch: expected #{}, got {focused:?}",
            expected.0
        )));
    }
    let frame = desktop
        .live_window(expected)
        .map_err(|error| ProbeFailure::Failed(format!("{label} frame read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} frame was unreadable")))?;
    let center = Point::new(
        frame.origin.x + frame.size.width / 2.0,
        frame.origin.y + frame.size.height / 2.0,
    );
    let order = desktop
        .window_ids_at(center)
        .map_err(|error| ProbeFailure::Failed(format!("{label} layer order: {error}")))?;
    let helper_order: Vec<_> = order
        .iter()
        .copied()
        .filter(|window_id| helper_windows.contains(window_id))
        .collect();
    if !helper_order.contains(&expected) {
        return Err(ProbeFailure::Failed(format!(
            "{label} AXRaise left #{} absent from the helper layer order: {helper_order:?}",
            expected.0,
        )));
    }
    probe_log!(
        "focus_direction={label} window:{} ax_raise:accepted helper_layer_order:{helper_order:?}",
        expected.0,
    );
    Ok(())
}

fn present_and_verify_bubble(
    backdrop: &mut SystemBackdrop,
    engine: &EngineState,
    screen: Rect,
    label: &str,
) -> Result<(), ProbeFailure> {
    let view = engine.current_space_view().ok_or_else(|| {
        ProbeFailure::Failed(format!(
            "{label} has no current Known Space to place a bubble in"
        ))
    })?;
    let tree = view.spine_tree();
    let surfaces = focus_surfaces(Some(&tree), &view.focus_owner(), screen);
    let surface = surfaces
        .iter()
        .find(|surface| surface.state == BackdropState::Focus)
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} produced no bubble placement")))?;
    backdrop.present(engine.current_space(), &surfaces);
    if !backdrop.is_visible() {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble was not visible after placement"
        )));
    }
    if backdrop.level() != NSNormalWindowLevel - 1 {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble level was {}, expected {}",
            backdrop.level(),
            NSNormalWindowLevel - 1
        )));
    }
    let required_behavior =
        NSWindowCollectionBehavior::Transient | NSWindowCollectionBehavior::IgnoresCycle;
    if !backdrop.collection_behavior().contains(required_behavior)
        || backdrop
            .collection_behavior()
            .contains(NSWindowCollectionBehavior::CanJoinAllSpaces)
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble collection behavior was {:?}",
            backdrop.collection_behavior()
        )));
    }
    if (backdrop.corner_radius() - surface.corner_radius).abs() > 0.1 {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble corner radius was {}, expected {}",
            backdrop.corner_radius(),
            surface.corner_radius
        )));
    }
    if (backdrop.border_width() - 1.0).abs() > 0.01 {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble border width was {}, expected 1",
            backdrop.border_width()
        )));
    }
    let actual = backdrop.frame();
    if (actual.origin.x - surface.rect.origin.x).abs() > 1.0
        || (actual.origin.y - surface.rect.origin.y).abs() > 1.0
        || (actual.size.width - surface.rect.size.width).abs() > 1.0
        || (actual.size.height - surface.rect.size.height).abs() > 1.0
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble frame mismatch: expected {:?}, got {actual:?}",
            surface.rect
        )));
    }
    probe_log!(
        "focus_bubble={label} window:{} frame:{:.0}x{:.0} at {:.0},{:.0} level:{} radius:{:.1} border:{:.1} visible:true",
        backdrop.window_number(),
        actual.size.width,
        actual.size.height,
        actual.origin.x,
        actual.origin.y,
        backdrop.level(),
        backdrop.corner_radius(),
        backdrop.border_width()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        DIRECT_AX_ATTEMPTS, ENUMERATION_ATTEMPTS, LiveAxReading, frame_from_window_server,
        observed_window, read_is_retryable, read_live_ax_facts_with, read_live_ax_limits_with,
        read_on_screen_windows, read_windows_settled, windows_under_point_in_order,
    };
    use spool_domain::{
        DisplayId, LiveWindow, Point, ProcessId, ReadError, Rect, Window, WindowFilterOptions,
        WindowId, WindowLayer, WindowLimits, WindowReading,
    };
    use std::cell::Cell;

    /// Reproduces the two AX snapshot generations the probe kept losing: the
    /// WindowServer inventory answer is generation-independent, while
    /// `windows` / `live_window` stand in for the AX snapshot.
    struct FakeDesktop {
        inventory: Vec<Window>,
        inventory_error: Option<ReadError>,
        snapshot_windows: Vec<Window>,
        snapshot_error: Option<ReadError>,
        /// `None` with a `Some(snapshot_error)` means the read never settles.
        snapshot_failures_before_success: Option<usize>,
        live_window: Option<LiveWindow>,
        live_error: Option<ReadError>,
        /// `None` with a `Some(live_error)` means the read never settles.
        live_failures_before_success: Option<usize>,
        limits: WindowLimits,
        limits_error: Option<ReadError>,
        /// `None` with a `Some(limits_error)` means the read never settles.
        limits_failures_before_success: Option<usize>,
        snapshot_attempts: Cell<usize>,
        live_attempts: Cell<usize>,
        limits_attempts: Cell<usize>,
    }

    impl FakeDesktop {
        fn new(inventory: Vec<Window>, live_window: Option<LiveWindow>) -> Self {
            Self {
                inventory,
                inventory_error: None,
                snapshot_windows: Vec::new(),
                snapshot_error: None,
                snapshot_failures_before_success: None,
                live_window,
                live_error: Some(ReadError::Unavailable(
                    "AX window snapshot is warming".into(),
                )),
                live_failures_before_success: None,
                limits: WindowLimits::unconstrained(),
                limits_error: None,
                limits_failures_before_success: None,
                snapshot_attempts: Cell::new(0),
                live_attempts: Cell::new(0),
                limits_attempts: Cell::new(0),
            }
        }
    }

    fn read_attempt<T: Clone>(
        attempts: &Cell<usize>,
        error: &Option<ReadError>,
        failures_before_success: Option<usize>,
        value: &T,
    ) -> Result<T, ReadError> {
        let attempt = attempts.get();
        attempts.set(attempt + 1);
        match error {
            Some(error) if failures_before_success.is_none_or(|failures| attempt < failures) => {
                Err(error.clone())
            }
            _ => Ok(value.clone()),
        }
    }

    impl WindowReading for FakeDesktop {
        fn windows(
            &self,
            _filter: WindowFilterOptions,
            _display: Option<&DisplayId>,
        ) -> Result<Vec<Window>, ReadError> {
            read_attempt(
                &self.snapshot_attempts,
                &self.snapshot_error,
                self.snapshot_failures_before_success,
                &self.snapshot_windows,
            )
        }

        fn window_rects(&self, _display: Option<&DisplayId>) -> Result<Vec<Window>, ReadError> {
            match &self.inventory_error {
                Some(error) => Err(error.clone()),
                None => Ok(self.inventory.clone()),
            }
        }

        fn live_window(&self, _window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
            read_attempt(
                &self.live_attempts,
                &self.live_error,
                self.live_failures_before_success,
                &self.live_window,
            )
        }

        fn size_limits(&self, _window_id: WindowId) -> Result<WindowLimits, ReadError> {
            read_attempt(
                &self.limits_attempts,
                &self.limits_error,
                self.limits_failures_before_success,
                &self.limits,
            )
        }

        fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
            Ok(None)
        }

        fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
            Ok(Vec::new())
        }
    }

    fn window(id: u32, pid: i32, cg_bounds: Option<Rect>) -> Window {
        Window {
            id: WindowId(id),
            pid: ProcessId(pid),
            app_name: None,
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds,
        }
    }

    fn live_window(id: u32, pid: i32, frame: Rect) -> LiveWindow {
        LiveWindow {
            window: window(id, pid, None),
            frame: Some(frame),
            title: None,
            subrole: None,
            identifier: None,
            has_titlebar: true,
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        }
    }

    #[test]
    fn a_warming_ax_snapshot_does_not_hide_a_window_server_frame() {
        let frame = Rect::new(100.0, 50.0, 640.0, 480.0);
        let desktop = FakeDesktop::new(vec![window(2, 22, Some(frame))], None);

        assert_eq!(
            observed_window(&desktop, WindowId(2), "warming").unwrap(),
            (ProcessId(22), frame)
        );
        assert_eq!(desktop.live_attempts.get(), 0);
    }

    #[test]
    fn an_invalidated_ax_snapshot_is_retried_until_it_settles() {
        let frame = Rect::new(10.0, 10.0, 400.0, 300.0);
        let mut desktop = FakeDesktop::new(Vec::new(), Some(live_window(2, 22, frame)));
        desktop.live_failures_before_success = Some(2);
        desktop.live_error = Some(ReadError::Unavailable(
            "AX window snapshot was invalidated".into(),
        ));

        assert_eq!(
            observed_window(&desktop, WindowId(2), "invalidated").unwrap(),
            (ProcessId(22), frame)
        );
        assert_eq!(desktop.live_attempts.get(), 3);
    }

    #[test]
    fn a_snapshot_that_never_settles_fails_after_the_retry_budget() {
        let desktop = FakeDesktop::new(Vec::new(), None);

        let error = observed_window(&desktop, WindowId(2), "warming").unwrap_err();
        let message = format!("{error:?}");
        assert!(
            message.contains("AX window snapshot is warming"),
            "{message}"
        );
        assert_eq!(desktop.live_attempts.get(), 3);
    }

    #[test]
    fn a_window_server_inventory_error_falls_back_to_the_ax_snapshot() {
        let frame = Rect::new(30.0, 40.0, 500.0, 350.0);
        let mut desktop = FakeDesktop::new(Vec::new(), Some(live_window(2, 22, frame)));
        desktop.inventory_error = Some(ReadError::Unavailable("CoreGraphics window list".into()));
        desktop.live_failures_before_success = Some(0);

        assert_eq!(
            observed_window(&desktop, WindowId(2), "fallback").unwrap(),
            (ProcessId(22), frame)
        );
    }

    #[test]
    fn a_permanent_ax_failure_is_not_retried() {
        let mut desktop = FakeDesktop::new(Vec::new(), None);
        desktop.live_error = Some(ReadError::AccessibilityDenied);

        assert!(observed_window(&desktop, WindowId(2), "denied").is_err());
        assert_eq!(desktop.live_attempts.get(), 1);
    }

    #[test]
    fn a_warming_snapshot_is_retried_for_a_snapshot_only_enumeration() {
        let expected = vec![window(9, 90, Some(Rect::new(0.0, 0.0, 10.0, 10.0)))];
        let mut desktop = FakeDesktop::new(Vec::new(), None);
        desktop.snapshot_windows = expected.clone();
        desktop.snapshot_error = Some(ReadError::Unavailable(
            "AX window snapshot was invalidated".into(),
        ));
        desktop.snapshot_failures_before_success = Some(1);

        let windows =
            read_windows_settled(&desktop, WindowFilterOptions::all(), None, "enumerate").unwrap();
        assert_eq!(windows, expected);
        assert_eq!(desktop.snapshot_attempts.get(), 2);
        assert_eq!(desktop.live_attempts.get(), 0);
    }

    #[test]
    fn a_permanent_enumeration_failure_is_not_retried() {
        let mut desktop = FakeDesktop::new(Vec::new(), None);
        desktop.snapshot_error = Some(ReadError::AccessibilityDenied);

        assert!(
            read_windows_settled(&desktop, WindowFilterOptions::all(), None, "enumerate").is_err()
        );
        assert_eq!(desktop.snapshot_attempts.get(), 1);
    }

    #[test]
    fn a_snapshot_only_enumeration_uses_the_enumeration_retry_budget() {
        let mut desktop = FakeDesktop::new(Vec::new(), None);
        desktop.snapshot_error = Some(ReadError::Unavailable(
            "AX window snapshot is warming".into(),
        ));

        let error = read_windows_settled(&desktop, WindowFilterOptions::all(), None, "enumerate")
            .unwrap_err();
        assert!(format!("{error:?}").contains("warming"), "{error:?}");
        assert_eq!(desktop.snapshot_attempts.get(), ENUMERATION_ATTEMPTS);
    }

    #[test]
    fn the_on_screen_inventory_answers_without_the_ax_snapshot() {
        let expected = vec![window(3, 30, Some(Rect::new(1.0, 2.0, 300.0, 200.0)))];
        let mut desktop = FakeDesktop::new(expected.clone(), None);
        desktop.snapshot_error = Some(ReadError::Unavailable(
            "AX window snapshot is warming".into(),
        ));

        assert_eq!(
            read_on_screen_windows(&desktop, "inventory").unwrap(),
            expected
        );
        assert_eq!(desktop.snapshot_attempts.get(), 0);
    }

    #[test]
    fn the_on_screen_inventory_falls_back_to_the_ax_snapshot() {
        let expected = vec![window(3, 30, Some(Rect::new(1.0, 2.0, 300.0, 200.0)))];
        let mut desktop = FakeDesktop::new(Vec::new(), None);
        desktop.inventory_error = Some(ReadError::Platform("CG list failed".into()));
        desktop.snapshot_windows = expected.clone();

        assert_eq!(
            read_on_screen_windows(&desktop, "inventory").unwrap(),
            expected
        );
        assert_eq!(desktop.snapshot_attempts.get(), 1);
    }

    #[test]
    fn frame_from_window_server_resolves_the_requested_window() {
        let frame = Rect::new(10.0, 20.0, 300.0, 400.0);
        let windows = [
            window(1, 11, Some(Rect::new(0.0, 0.0, 100.0, 100.0))),
            window(2, 22, Some(frame)),
        ];

        assert_eq!(
            frame_from_window_server(&windows, WindowId(2)),
            Some((ProcessId(22), frame))
        );
        assert_eq!(frame_from_window_server(&windows, WindowId(3)), None);
    }

    #[test]
    fn frame_from_window_server_needs_coregraphics_bounds() {
        let windows = [window(7, 70, None)];

        assert_eq!(frame_from_window_server(&windows, WindowId(7)), None);
    }

    #[test]
    fn only_a_pending_snapshot_generation_is_retryable() {
        assert!(read_is_retryable(&ReadError::Unavailable(
            "AX window snapshot is warming".into()
        )));
        assert!(read_is_retryable(&ReadError::Unavailable(
            "AX window snapshot was invalidated".into()
        )));
        assert!(!read_is_retryable(&ReadError::AccessibilityDenied));
        assert!(!read_is_retryable(&ReadError::Timeout("AX read".into())));
        assert!(!read_is_retryable(&ReadError::Platform("boom".into())));
    }

    /// A direct (generation-free) AX reader whose failures are scripted.
    struct FakeLiveAx {
        facts: LiveWindow,
        facts_error: Option<ReadError>,
        facts_failures_before_success: Option<usize>,
        facts_attempts: Cell<usize>,
        limits: WindowLimits,
        limits_error: Option<ReadError>,
        limits_attempts: Cell<usize>,
    }

    impl FakeLiveAx {
        fn new() -> Self {
            Self {
                facts: live_window(2, 22, Rect::new(0.0, 0.0, 320.0, 200.0)),
                facts_error: None,
                facts_failures_before_success: None,
                facts_attempts: Cell::new(0),
                limits: WindowLimits::unconstrained(),
                limits_error: None,
                limits_attempts: Cell::new(0),
            }
        }
    }

    impl LiveAxReading for FakeLiveAx {
        fn live_ax_facts(&self, _window: &Window) -> Result<LiveWindow, ReadError> {
            read_attempt(
                &self.facts_attempts,
                &self.facts_error,
                self.facts_failures_before_success,
                &self.facts,
            )
        }

        fn live_ax_limits(&self, _window: &Window) -> Result<WindowLimits, ReadError> {
            self.limits_attempts.set(self.limits_attempts.get() + 1);
            match &self.limits_error {
                Some(error) => Err(error.clone()),
                None => Ok(self.limits),
            }
        }
    }

    #[test]
    fn a_transient_ax_timeout_is_retried_for_the_helper_facts() {
        let mut desktop = FakeLiveAx::new();
        desktop.facts_error = Some(ReadError::Timeout("AX messaging timed out".into()));
        desktop.facts_failures_before_success = Some(2);
        let window = window(2, 22, None);

        assert_eq!(
            read_live_ax_facts_with(&desktop, &window, "facts", || {}).unwrap(),
            desktop.facts
        );
        assert_eq!(desktop.facts_attempts.get(), 3);
    }

    #[test]
    fn a_permanent_direct_ax_failure_is_not_retried() {
        let mut desktop = FakeLiveAx::new();
        desktop.facts_error = Some(ReadError::AccessibilityDenied);
        let window = window(2, 22, None);

        assert!(read_live_ax_facts_with(&desktop, &window, "facts", || {}).is_err());
        assert_eq!(desktop.facts_attempts.get(), 1);
    }

    #[test]
    fn a_direct_ax_read_that_never_settles_reports_the_last_status() {
        let mut desktop = FakeLiveAx::new();
        desktop.facts_error = Some(ReadError::Timeout("AX messaging timed out".into()));
        let window = window(2, 22, None);

        let error = read_live_ax_facts_with(&desktop, &window, "facts", || {}).unwrap_err();
        let message = format!("{error:?}");
        assert!(message.contains("AX messaging timed out"), "{message}");
        assert_eq!(desktop.facts_attempts.get(), DIRECT_AX_ATTEMPTS);
    }

    #[test]
    fn direct_constraint_reads_use_the_same_bounded_budget() {
        let mut desktop = FakeLiveAx::new();
        desktop.limits_error = Some(ReadError::Timeout("SLS constraint query".into()));
        let window = window(2, 22, None);

        let error = read_live_ax_limits_with(&desktop, &window, "constraints", || {}).unwrap_err();
        assert!(
            format!("{error:?}").contains("stayed unreadable"),
            "{error:?}"
        );
        assert_eq!(desktop.limits_attempts.get(), DIRECT_AX_ATTEMPTS);
    }

    #[test]
    fn the_layer_order_keeps_the_window_server_order_under_the_point() {
        let point = Point::new(50.0, 50.0);
        let windows = [
            window(1, 11, Some(Rect::new(0.0, 0.0, 100.0, 100.0))),
            window(2, 22, Some(Rect::new(0.0, 0.0, 100.0, 100.0))),
            window(3, 33, Some(Rect::new(200.0, 200.0, 100.0, 100.0))),
            window(4, 44, None),
        ];

        assert_eq!(
            windows_under_point_in_order(&windows, point),
            vec![WindowId(1), WindowId(2)]
        );
    }
}
