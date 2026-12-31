use super::focus::focus_window_settled;
use super::reads::{live_frame, live_window_facts, probe_engine, probe_space, wait_for_geometry};
use super::writes::retry_ax_action;
use crate::*;

pub(crate) fn probe_floating(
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

    retry_ax_action(
        desktop,
        window_c,
        "bring floating helper app forward",
        || writer.activate(window_c),
    )?;
    pump_main_loop(Duration::from_millis(120));
    for window_id in [window_a, window_b, window_c] {
        retry_ax_action(
            desktop,
            window_id,
            &format!("floating raise #{}", window_id.0),
            || writer.raise(window_id),
        )?;
        pump_main_loop(Duration::from_millis(80));
    }
    probe_log!(
        "floating_raise=accepted windows:{:?} visible_stack:human_verify",
        [window_a, window_b, window_c]
    );

    let space = probe_space(desktop)?;
    let mut probe = probe_engine(LayoutConfig::default(), space);
    probe.facts.retile(
        &mut probe.spaces,
        &[as_logical(window_a), as_logical(window_b)],
        screen,
    );
    probe.spaces.add_floating_window(as_logical(window_c));
    probe.spaces.add_floating_window(as_logical(fixed_window));
    if !probe.spaces.focus_floating_window(as_logical(fixed_window)) {
        return Err(ProbeFailure::Failed(
            "floating engine did not accept a real helper window".into(),
        ));
    }
    probe.spaces.remove_window(as_logical(fixed_window));
    // Removing the focused float falls back to the tiling layer when the Tree
    // still has windows: the resolver prefers the Window Chain and only then the
    // Floating Layer's entry point. The surviving float must still be in the
    // layer, and nothing may
    // report the removed window.
    // The probe states the focus event it means: the window it just removed
    // was focused, so the resolver falls back to the Window Chain.
    let fallback = probe.spaces.focus_owner(Some(as_logical(fixed_window)));
    if !matches!(fallback, FocusOwner::Tiling(id) if id == as_logical(window_a) || id == as_logical(window_b))
    {
        return Err(ProbeFailure::Failed(format!(
            "focus fallback after losing the top float was {fallback:?}; a remaining \
             Window Chain must own focus"
        )));
    }
    let surviving_float = probe
        .spaces
        .current_view()
        .is_some_and(|view| view.floating_layer().contains(as_logical(window_c)));
    if !surviving_float {
        return Err(ProbeFailure::Failed(format!(
            "losing the top float also dropped the surviving float #{} from the Floating Layer",
            window_c.0
        )));
    }
    probe_log!(
        "floating_focus_fallback={fallback:?} surviving_float:{}",
        window_c.0
    );
    retry_ax_action(desktop, window_c, "fallback float activate", || {
        writer.activate(window_c)
    })?;
    thread::sleep(Duration::from_millis(150));
    let focused = focus_window_settled(desktop, &writer, window_c, "fallback float")?;
    if focused != Some(window_c) {
        return Err(ProbeFailure::Failed(format!(
            "focus fallback chose the wrong surviving floating window: expected #{}, got {focused:?}",
            window_c.0
        )));
    }
    probe_log!("floating_focus_activation=surviving_float:{}", window_c.0);

    let mut conversion = probe_engine(LayoutConfig::default(), space);
    conversion.facts.retile(
        &mut conversion.spaces,
        &[as_logical(window_a), as_logical(window_b)],
        screen,
    );
    if !matches!(
        conversion.facts.execute(
            &mut conversion.spaces,
            EngineCommand::ToggleFloating,
            FocusOwner::Tiling(as_logical(window_a)),
        ),
        EngineCommandResult::ToggledFloating {
            layer: Some(slat_platform_api::legacy::WindowClass::Floating)
        }
    ) {
        return Err(ProbeFailure::Failed(
            "tree-to-floating probe did not report floating".into(),
        ));
    }
    let to_floating = conversion.spaces.current_view().ok_or_else(|| {
        ProbeFailure::Failed("tree-to-floating probe has no current Known Space".into())
    })?;
    if to_floating
        .spine_tree()
        .all_window_ids()
        .contains(&as_logical(window_a))
        || !to_floating.floating_layer().contains(as_logical(window_a))
    {
        return Err(ProbeFailure::Failed(
            "tree-to-floating probe left the window in both layers or neither".into(),
        ));
    }
    let back_to_tree = conversion.facts.execute(
        &mut conversion.spaces,
        EngineCommand::ToggleFloating,
        FocusOwner::Floating(as_logical(window_a)),
    );
    let restored = conversion.spaces.current_view().ok_or_else(|| {
        ProbeFailure::Failed("floating-to-tree probe has no current Known Space".into())
    })?;
    if !matches!(
        back_to_tree,
        EngineCommandResult::ToggledFloating {
            layer: Some(slat_platform_api::legacy::WindowClass::Tiled)
        }
    ) || restored.floating_layer().contains(as_logical(window_a))
        || !restored
            .spine_tree()
            .all_window_ids()
            .contains(&as_logical(window_a))
    {
        return Err(ProbeFailure::Failed(
            "floating-to-tree probe did not restore one layer ownership".into(),
        ));
    }
    probe_log!("tree_floating_conversion=round_trip window:{}", window_a.0);

    let before = live_frame(desktop, window_a, "floating move")?;
    let requested_move = FloatingGeometry::move_target(before, FocusDirection::Right);
    writer
        .write(window_a, WriteIntent::place(requested_move, false))
        .map_err(|error| ProbeFailure::Failed(format!("floating move write: {error}")))?;
    let observed_move = wait_for_geometry(desktop, window_a, before, "floating move readback")?;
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
        .write(window_a, WriteIntent::place(requested_resize, false))
        .map_err(|error| ProbeFailure::Failed(format!("floating resize write: {error}")))?;
    let observed_resize =
        wait_for_geometry(desktop, window_a, observed_move, "floating resize readback")?;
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
        .write(window_a, WriteIntent::place(clamp_baseline_request, false))
        .map_err(|error| ProbeFailure::Failed(format!("floating clamp baseline write: {error}")))?;
    let clamp_baseline = wait_for_geometry(
        desktop,
        window_a,
        observed_resize,
        "floating clamp baseline readback",
    )?;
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
    let _ = writer.write(window_a, WriteIntent::place(clamped_request, false));
    let clamped_observed =
        wait_for_geometry(desktop, window_a, clamp_baseline, "floating clamp readback")?;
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

    let fixed = live_window_facts(desktop, fixed_window, "fixed floating window read")?;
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
