use super::reads::{ProbeEngine, live_frame, probe_engine, probe_space};
use super::writes::{FRAME_WAIT_INTERVAL, retry_ax_action};
use crate::*;

pub(crate) fn probe_focus(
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
    let space = probe_space(desktop)?;
    let mut probe = probe_engine(LayoutConfig::default(), space);
    probe.facts.retile(
        &mut probe.spaces,
        &[window_a, window_b, window_c],
        focus_bounds,
    );
    let writer = SystemWindowWriter::new();
    let mut underlay = SystemUnderlay::new(BackdropPresentationSpec::default())
        .map_err(|error| ProbeFailure::Failed(format!("create focus backdrop: {error}")))?;

    focus_command(
        &mut probe,
        spool_domain::FocusCommand::Right,
        Some(window_b),
        "right",
    )?;
    verify_focus_target(desktop, &writer, window_b, window_ids, "right")?;
    present_and_verify_bubble(&mut underlay, &probe, screen, "right leaf")?;

    focus_command(
        &mut probe,
        spool_domain::FocusCommand::Down,
        Some(window_c),
        "down",
    )?;
    verify_focus_target(desktop, &writer, window_c, window_ids, "down")?;
    focus_command(
        &mut probe,
        spool_domain::FocusCommand::Up,
        Some(window_b),
        "up",
    )?;
    verify_focus_target(desktop, &writer, window_b, window_ids, "up")?;
    focus_command(
        &mut probe,
        spool_domain::FocusCommand::Left,
        Some(window_a),
        "left",
    )?;
    verify_focus_target(desktop, &writer, window_a, window_ids, "left")?;

    focus_command(
        &mut probe,
        spool_domain::FocusCommand::Next,
        Some(window_b),
        "next",
    )?;
    verify_focus_target(desktop, &writer, window_b, window_ids, "next")?;
    present_and_verify_bubble(&mut underlay, &probe, screen, "next window")?;
    focus_command(
        &mut probe,
        spool_domain::FocusCommand::Prev,
        Some(window_a),
        "prev",
    )?;
    verify_focus_target(desktop, &writer, window_a, window_ids, "prev")?;

    underlay.present(None, &[]);
    if underlay.is_visible() {
        return Err(ProbeFailure::Failed(
            "focus backdrop stayed visible after present(None)".into(),
        ));
    }
    probe_log!("focus_bubble=hidden");

    let floating = focus_surfaces(
        probe
            .spaces
            .current_view()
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
    underlay.present(probe.spaces.current_space(), &floating);
    if underlay.is_visible() {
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
    probe: &mut ProbeEngine,
    command: spool_domain::FocusCommand,
    expected_window: Option<WindowId>,
    label: &str,
) -> Result<(), ProbeFailure> {
    let outcome = probe.facts.execute(
        &mut probe.spaces,
        EngineCommand::Focus {
            command,
            floating_entry: None,
        },
    );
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

pub(super) fn verify_focus_target(
    desktop: &SystemDesktop,
    writer: &SystemWindowWriter,
    expected: WindowId,
    helper_windows: &[WindowId],
    label: &str,
) -> Result<(), ProbeFailure> {
    // `activate` and `AXRaise` are Accessibility actions against an application
    // that just answered `AXMain` / `AXFocused`; a busy application answers the
    // next request with `cannotComplete`. Both go through the bounded retry, and
    // a window the WindowServer still lists but the application will not answer
    // is `UNVERIFIED` rather than a case failure -- the focus assertion itself
    // is still checked below from generation-free reads.
    retry_ax_action(desktop, expected, &format!("{label} activate"), || {
        writer.activate(expected)
    })?;
    thread::sleep(Duration::from_millis(120));
    retry_ax_action(desktop, expected, &format!("{label} AXRaise"), || {
        writer.raise(expected)
    })?;
    thread::sleep(Duration::from_millis(250));
    let focused = focus_window_settled(desktop, writer, expected, label)?;
    if focused != Some(expected) {
        return Err(ProbeFailure::Failed(format!(
            "{label} focused window mismatch: expected #{}, got {focused:?}",
            expected.0
        )));
    }
    let frame = live_frame(desktop, expected, &format!("{label} frame"))?;
    let center = Point::new(
        frame.origin.x + frame.size.width / 2.0,
        frame.origin.y + frame.size.height / 2.0,
    );
    // The WindowServer's on-screen order is the stacking order; the shared
    // snapshot's order is not (`window_ids_at` reads the snapshot). A window
    // list the adapter cannot answer leaves the raise unproven rather than
    // failing an otherwise verified focus move.
    let order = desktop.window_hit_test_order().map_err(|error| {
        ProbeFailure::Unverified(format!(
            "{label} layer order: the WindowServer order is unreadable: {error}"
        ))
    })?;
    let helper_order: Vec<_> = order
        .iter()
        .filter(|window| {
            window
                .cg_bounds
                .is_some_and(|bounds| spool_domain::contains_point(bounds, center))
        })
        .map(|window| window.id)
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

/// Poll the system's focused window and recover once from an activation race.
///
/// `NSRunningApplication.activate` answers before the application is frontmost,
/// and the application's own key window becomes focused when activation lands —
/// overwriting an `AXFocused` written before that. Once the application is
/// active the same writes stick, so one repeat is enough. Returns the last
/// window the system named, or `UNVERIFIED` when nobody answers.
pub(super) fn focus_window_settled(
    desktop: &SystemDesktop,
    writer: &SystemWindowWriter,
    window_id: WindowId,
    label: &str,
) -> Result<Option<WindowId>, ProbeFailure> {
    let mut focused = wait_for_focused_window(desktop, window_id, label)?;
    if focused != Some(window_id)
        && wait_for_application_active(desktop, window_id, label)?.is_some()
    {
        retry_ax_action(desktop, window_id, &format!("{label} refocus"), || {
            writer.activate(window_id)
        })?;
        pump_main_loop(Duration::from_millis(200));
        focused = wait_for_focused_window(desktop, window_id, label)?;
    }
    Ok(focused)
}

/// Wait until the window's application is frontmost.
///
/// `NSRunningApplication.activate` only reports that activation was accepted.
/// The focus writes that follow are applied by the application, so they have to
/// wait for it to be active or the application's own key window wins. Returns
/// the owning pid, or `None` when the WindowServer no longer lists the window.
fn wait_for_application_active(
    desktop: &SystemDesktop,
    window_id: WindowId,
    label: &str,
) -> Result<Option<spool_domain::ProcessId>, ProbeFailure> {
    let pid = read_live_window_fact(desktop, window_id)
        .ok()
        .and_then(|fact| fact.window_record().map(|window| window.pid));
    let Some(pid) = pid else {
        return Ok(None);
    };
    for attempt in 0..FOCUS_READ_ATTEMPTS {
        if desktop.application_is_active(pid) {
            return Ok(Some(pid));
        }
        if attempt + 1 < FOCUS_READ_ATTEMPTS {
            pump_main_loop(FRAME_WAIT_INTERVAL);
        }
    }
    Err(ProbeFailure::Unverified(format!(
        "{label}: application {} never became the active application",
        pid.0
    )))
}

/// The system's focused window, read directly and polled while activation lands.
///
/// `focused_window` answers from the shared snapshot generation, whose capture
/// lags the `ApplicationActivated` event by a second or more and is retired by
/// every window fact the probe's own fixture emits. `focused_window_now` asks
/// AppKit's frontmost application and that application's `AXFocusedWindow`,
/// which is the same cheap read the engine's event-time fact uses. A read that
/// never answers is `UNVERIFIED`; a window the WindowServer no longer lists is
/// a real failure.
fn wait_for_focused_window(
    desktop: &SystemDesktop,
    expected: WindowId,
    label: &str,
) -> Result<Option<WindowId>, ProbeFailure> {
    let mut last: Option<WindowId> = None;
    let mut unreadable = None;
    for attempt in 0..FOCUS_READ_ATTEMPTS {
        match desktop.focused_window_now() {
            Ok(Some(window)) => {
                last = Some(window.id());
                if last == Some(expected) {
                    return Ok(last);
                }
            }
            Ok(None) => last = None,
            Err(error) => unreadable = Some(error),
        }
        if attempt + 1 < FOCUS_READ_ATTEMPTS {
            pump_main_loop(FRAME_WAIT_INTERVAL);
        }
    }
    match (last, unreadable) {
        (Some(window_id), _) => Ok(Some(window_id)),
        (None, Some(error)) => Err(ProbeFailure::Unverified(format!(
            "{label} focused read: the application did not answer Accessibility: {error}"
        ))),
        (None, None) => Ok(None),
    }
}

const FOCUS_READ_ATTEMPTS: usize = 10;

pub(super) fn present_and_verify_bubble(
    underlay: &mut SystemUnderlay,
    probe: &ProbeEngine,
    screen: Rect,
    label: &str,
) -> Result<(), ProbeFailure> {
    let view = probe.spaces.current_view().ok_or_else(|| {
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
    underlay.present(probe.spaces.current_space(), &surfaces);
    if !underlay.is_visible() {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble was not visible after placement"
        )));
    }
    // The focus band is one layer inside one per-Space panel; the panel is the
    // window the probe can observe, and the layer is its geometry.
    if underlay.panel_count() != 1 || underlay.layer_count() != surfaces.len() {
        return Err(ProbeFailure::Failed(format!(
            "{label} underlay panel shape was {} panels / {} layers, expected 1 / {}",
            underlay.panel_count(),
            underlay.layer_count(),
            surfaces.len()
        )));
    }
    if underlay.level() != NSNormalWindowLevel - 1 {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble level was {}, expected {}",
            underlay.level(),
            NSNormalWindowLevel - 1
        )));
    }
    let required_behavior =
        NSWindowCollectionBehavior::Transient | NSWindowCollectionBehavior::IgnoresCycle;
    if !underlay.collection_behavior().contains(required_behavior)
        || underlay
            .collection_behavior()
            .contains(NSWindowCollectionBehavior::CanJoinAllSpaces)
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble collection behavior was {:?}",
            underlay.collection_behavior()
        )));
    }
    if (underlay.corner_radius() - surface.corner_radius).abs() > 0.1 {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble corner radius was {}, expected {}",
            underlay.corner_radius(),
            surface.corner_radius
        )));
    }
    if (underlay.border_width() - 1.0).abs() > 0.01 {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble border width was {}, expected 1",
            underlay.border_width()
        )));
    }
    let actual = underlay.frame();
    if !actual.contains_rect(surface.rect) {
        return Err(ProbeFailure::Failed(format!(
            "{label} underlay panel frame {actual:?} does not contain the focus band {:?}",
            surface.rect
        )));
    }
    if underlay.focus_rect() != Some(surface.rect) {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus band geometry was {:?}, expected {:?}",
            underlay.focus_rect(),
            surface.rect
        )));
    }
    probe_log!(
        "focus_bubble={label} panel:{} layers:{} frame:{:.0}x{:.0} at {:.0},{:.0} level:{} \
         radius:{:.1} border:{:.1} visible:true",
        underlay.window_number(),
        underlay.layer_count(),
        actual.size.width,
        actual.size.height,
        actual.origin.x,
        actual.origin.y,
        underlay.level(),
        underlay.corner_radius(),
        underlay.border_width()
    );
    Ok(())
}
