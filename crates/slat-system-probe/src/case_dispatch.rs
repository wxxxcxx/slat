use crate::*;

pub(crate) struct ProbeFixture<'a> {
    pub(crate) desktop: &'a SystemDesktop,
    pub(crate) marker: MainThreadMarker,
    pub(crate) window_ids: &'a [WindowId],
    pub(crate) helper_pid: slat_platform_api::legacy::ProcessId,
    pub(crate) root: &'a Path,
    pub(crate) events: &'a Rc<RefCell<Vec<SystemEvent>>>,
    pub(crate) pointer_events: &'a Arc<Mutex<Vec<PointerEvent>>>,
}

pub(crate) fn run_selected_case(
    case: ProbeCase,
    fixture: &ProbeFixture<'_>,
) -> Result<ProbeOutcome, ProbeFailure> {
    match case {
        ProbeCase::Env => unreachable!("environment case exits before AppKit fixture setup"),
        ProbeCase::Ax => Ok(ProbeOutcome::Passed),
        ProbeCase::Event => {
            verify_system_events(fixture.events)?;
            probe_mouse_monitors(
                fixture.desktop,
                fixture.marker,
                fixture.window_ids[0],
                fixture.helper_pid,
                fixture.pointer_events,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::InputLatency => {
            probe_interactive_latency(
                fixture.desktop,
                fixture.window_ids,
                fixture.pointer_events,
                fixture.root,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::InputSlotDrag => {
            probe_slot_drag_swap(fixture.desktop, fixture.window_ids, fixture.root)?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Profile => {
            probe_split_handle_profile_lifecycle(
                fixture.desktop,
                fixture.window_ids,
                fixture.pointer_events,
                fixture.root,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::EngineLoop => {
            probe_engine_loop_diagnostics(
                fixture.desktop,
                fixture.window_ids,
                fixture.pointer_events,
                fixture.root,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Input => {
            probe_mouse_monitors(
                fixture.desktop,
                fixture.marker,
                fixture.window_ids[0],
                fixture.helper_pid,
                fixture.pointer_events,
            )?;
            probe_global_hotkeys(fixture.root)?;
            probe_native_input_pass_through(
                fixture.desktop,
                &fixture.window_ids[..3],
                fixture.root,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Desktop => {
            let context =
                probe_desktop_reads(fixture.desktop, fixture.window_ids, fixture.helper_pid)?;
            // The surface half passed; an unreadable AX half is missing
            // evidence, not a regression, so it must not read as a pass
            // either.
            Ok(match context.ax_unverified {
                Some(reason) => ProbeOutcome::Unverified(reason),
                None => ProbeOutcome::Passed,
            })
        }
        ProbeCase::Write => {
            let context =
                probe_desktop_reads(fixture.desktop, fixture.window_ids, fixture.helper_pid)?;
            let Some(limits) = context.limits else {
                return Ok(ProbeOutcome::Unverified(
                    context
                        .ax_unverified
                        .unwrap_or_else(|| "window constraints were unreadable".into()),
                ));
            };
            probe_window_writes(
                fixture.desktop,
                fixture.window_ids[0],
                context.display.visible_frame,
                limits,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Capture => {
            // The capture contract is the ScreenCaptureKit image and the
            // stand-in's AppKit attributes plus Space membership. None of
            // those needs the helper title or size limits, so the case reads
            // only the surface preconditions and never blocks on an AX
            // snapshot generation.
            let surface =
                probe_desktop_surface(fixture.desktop, fixture.window_ids, fixture.helper_pid)?;
            probe_capture_and_standin(
                fixture.desktop,
                fixture.window_ids[0],
                surface.display.visible_frame,
                surface.active_space,
                fixture.root,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Focus => {
            let display = active_display(fixture.desktop)?;
            probe_focus(fixture.desktop, fixture.window_ids, display.visible_frame)?;
            probe_floating(fixture.desktop, fixture.window_ids, display.visible_frame)?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Reconcile => {
            probe_manual_reconcile(fixture.desktop, fixture.window_ids, fixture.root)?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Restore => {
            let context =
                probe_desktop_reads(fixture.desktop, fixture.window_ids, fixture.helper_pid)?;
            probe_restore_visible_and_clamp(
                fixture.desktop,
                fixture.window_ids[0],
                fixture.window_ids[2],
                context.display.visible_frame,
            )?;
            probe_shutdown_restore_paths(fixture.desktop, fixture.window_ids, fixture.root)?;
            probe_restore_skip_boundaries(
                fixture.desktop,
                fixture.window_ids,
                fixture.helper_pid,
                fixture.root,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Space => {
            let context =
                probe_desktop_reads(fixture.desktop, fixture.window_ids, fixture.helper_pid)?;
            let switched = probe_space_switch(
                fixture.desktop,
                &context.display,
                &context.spaces,
                context.active_space,
            )?;
            Ok(if switched {
                ProbeOutcome::Passed
            } else {
                ProbeOutcome::Skipped("Space switching requires another managed Space".into())
            })
        }
        ProbeCase::SpaceAnimation => {
            let desktop = fixture.desktop;
            let displays = desktop
                .displays()
                .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
            let display = displays
                .iter()
                .find(|display| display.is_active)
                .ok_or_else(|| ProbeFailure::Failed("no active display reported".into()))?;
            let inventory = display
                .spaces
                .as_ref()
                .ok_or_else(|| ProbeFailure::Failed("Space inventory is unreadable".into()))?;
            // The ticket's stop condition: a machine with one ordinary user
            // Space cannot host this case. A fullscreen application Space is
            // not a stand-in, even though SkyLight lists it as managed.
            let user_spaces = inventory
                .iter()
                .filter(|space| space.kind == slat_platform_api::legacy::SpaceType::UserDesktop)
                .map(|space| space.id)
                .collect::<Vec<_>>();
            if user_spaces.len() < 2 {
                return Ok(ProbeOutcome::Skipped(format!(
                    "RM-SPACE-003 requires two ordinary user Spaces; found {}",
                    user_spaces.len()
                )));
            }
            let spaces = inventory.iter().map(|info| info.id).collect::<Vec<_>>();
            // The scenario matrix switches with delta -1, +1 and +2 from a
            // single source, so the source must be an ordinary user Space
            // whose managed neighbours in those directions are ordinary too.
            // The canonical first user Space is not usable in general: it has
            // no predecessor, and a fullscreen Space can sit directly after
            // it. Pick the first ordinary user Space that satisfies the whole
            // matrix instead of assuming adjacency; no candidate is BLOCKED.
            let source = (0..spaces.len())
                .filter(|index| user_spaces.contains(&spaces[*index]))
                .find(|index| {
                    [-1i32, 1, 2].iter().all(|delta| {
                        let neighbour = *index as i32 + delta;
                        neighbour >= 0
                            && spaces
                                .get(neighbour as usize)
                                .is_some_and(|target| user_spaces.contains(target))
                    })
                })
                .map(|index| spaces[index]);
            let Some(source) = source else {
                return Ok(ProbeOutcome::Skipped(format!(
                    concat!(
                        "RM-SPACE-003 requires a user Space with ordinary neighbours ",
                        "at delta -1/+1/+2; managed order {spaces:?}, user Spaces {user_spaces:?}"
                    ),
                    spaces = spaces,
                    user_spaces = user_spaces
                )));
            };
            space_animation_probes::probe_space_animation_modes(
                desktop,
                display,
                source,
                &spaces,
                fixture.root,
            )
        }
        ProbeCase::WindowSpace => {
            probe_window_chain_space_move(fixture.desktop, fixture.window_ids, fixture.root)
        }
        ProbeCase::Rules => probe_window_rules(
            fixture.desktop,
            fixture.window_ids,
            fixture.helper_pid,
            fixture.root,
        ),
        ProbeCase::RulesIgnore => probe_window_rule_ignore(
            fixture.desktop,
            fixture.window_ids,
            fixture.helper_pid,
            fixture.root,
        ),
        ProbeCase::RulesUndo => probe_window_rule_undo(
            fixture.desktop,
            fixture.window_ids,
            fixture.helper_pid,
            fixture.root,
        ),
        ProbeCase::RulesDisabled => probe_window_rule_disabled(
            fixture.desktop,
            fixture.window_ids,
            fixture.helper_pid,
            fixture.root,
        ),
        ProbeCase::RulesAdopt => probe_window_rule_adopt_existing(
            fixture.desktop,
            fixture.window_ids,
            fixture.helper_pid,
            fixture.root,
        ),
        ProbeCase::Display => {
            let displays = fixture
                .desktop
                .displays()
                .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
            if !displays.iter().any(|display| !display.is_active) {
                return Ok(ProbeOutcome::Skipped(
                    "multi-display restore requires a second display".into(),
                ));
            }
            probe_multidisplay_restore(fixture.desktop, fixture.window_ids[1], &displays)?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::DisplayMove => {
            probe_container_display_move(fixture.desktop, fixture.window_ids, fixture.root)
        }
        ProbeCase::DisplayMoveRejection => {
            probe_floating_display_move_rejection(fixture.desktop, fixture.window_ids, fixture.root)
        }
        ProbeCase::FocusDisplay => {
            probe_focus_display(fixture.desktop, fixture.window_ids, fixture.root)
        }
    }
}

pub(crate) fn verify_system_events(
    events: &Rc<RefCell<Vec<SystemEvent>>>,
) -> Result<(), ProbeFailure> {
    if !events
        .borrow()
        .iter()
        .any(|event| matches!(event, SystemEvent::ApplicationActivated(_)))
    {
        return Err(ProbeFailure::Failed(format!(
            "system event source did not report application activation; got {:?}",
            events.borrow()
        )));
    }

    let hide_deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < hide_deadline
        && (!events.borrow().contains(&SystemEvent::ApplicationHidden)
            || !events.borrow().contains(&SystemEvent::ApplicationUnhidden))
    {
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.1, false);
    }
    for event in [
        SystemEvent::ApplicationHidden,
        SystemEvent::ApplicationUnhidden,
    ] {
        if !events.borrow().contains(&event) {
            return Err(ProbeFailure::Failed(format!(
                "system event source did not report {event:?}; got {:?}",
                events.borrow()
            )));
        }
    }
    probe_log!("system_event_sources=applicationActivated,hidden,unhidden");
    Ok(())
}
