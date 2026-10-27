//! Explicit command targets are resolved without changing focus or active markers.

use bevy::prelude::*;
use tracing::debug;

use super::admission::Admission;
use super::{Action, Direction, Operation};
use crate::config::Config;
use crate::ecs::layout::clamp_origin_to_viewport;
use crate::ecs::params::{LayoutParticipants, Windows};
use crate::ecs::placement::{PlacementDecision, apply_placement};
use crate::ecs::scroll::{RevealMode, RevealReason, RevealRequest, ScrollTarget, apply_reveal};
use crate::ecs::{FullWidthMarker, RetilePending, RetileWindow, SpawnCommandsExt};

/// A floating frame the intent can hold: origin and size, both representable.
fn floating_target(origin: IVec2, size: IVec2) -> crate::errors::Result<IRect> {
    super::checked_window_frame(origin, size)
        .ok_or_else(|| crate::errors::Error::rejected("invalid_geometry"))
}

type BlockedWindows<'w, 's> = Query<
    'w,
    's,
    (),
    Or<(
        With<crate::ecs::NativeFullscreen>,
        With<crate::ecs::WindowDefaultsPending>,
    )>,
>;

/// Validates and publishes one directly addressed operation.
#[allow(
    clippy::too_many_lines,
    reason = "exhaustive command/source branches share one admission or capture boundary"
)]
#[allow(
    clippy::too_many_arguments,
    reason = "Bevy injects independent system parameters"
)]
pub(super) fn execute(
    In(action): In<Action>,
    windows: Windows,
    participants: LayoutParticipants,
    pending_retiles: Query<(), With<RetilePending>>,
    blocked: BlockedWindows,
    mut admission: Admission,
    config: Res<Config>,
    window_manager: Res<crate::manager::WindowManager>,
    mission_control: Option<Res<crate::ecs::MissionControlActive>>,
    exiting: Option<Res<crate::ecs::exit_restore::ExitInProgress>>,
    mut commands: Commands,
) -> crate::errors::Result<()> {
    let Action::TargetedWindow {
        window_id,
        operation,
    } = action
    else {
        return Err(crate::errors::Error::rejected(
            "unsupported explicit operation",
        ));
    };
    let entity = admission.window(window_id).map(|(_, entity)| entity)?;
    let (_, _, state) = windows
        .get_tracked(entity)
        .ok_or_else(|| crate::errors::Error::rejected("window_unavailable"))?;
    if !state.is_visible() {
        return Err(crate::errors::Error::rejected("window_unavailable"));
    }
    // Floating classification edits Layout State without touching geometry, so
    // it needs neither a writable layout nor a resolved Space: a native move in
    // flight does not refuse it. It is still refused by the session gate, and a
    // default and an explicit target admit it the same way.
    if matches!(operation, Operation::ToggleFloating) {
        if pending_retiles.contains(entity) || !state.is_floating() {
            // A queued tile request and a tiled window are both cancelled by
            // stating the float: the writer retires the retile latch with it.
            apply_placement(&mut commands, &[entity], PlacementDecision::Float);
        } else {
            // Already floating with nothing queued: the toggle asks to tile.
            commands.trigger(RetileWindow(entity));
        }
        return Ok(());
    }
    if !windows.layout_is_writable(entity) || blocked.contains(entity) {
        return Err(crate::errors::Error::rejected("window_unavailable"));
    }
    // One query carries both the topology refresh this path needs and the
    // window's Space. It deliberately does not require that Space to be the
    // visible one: an edit to a Space the user is not looking at is realizable
    // on the window's retained AX reference, and `space_view` below still
    // refuses an unknown, detached or ambiguously owned Space.
    let space = admission.window_space(window_id)?;
    let view = admission.space_view(space)?;
    let strip_entity = view.strip_entity;
    let strip = view.strip;
    let display = view.display;
    let viewport = view.viewport;
    if state.is_tiled() {
        Admission::tiled_column(strip, entity)?;
    }
    let frame = windows
        .input_frame(entity)
        .ok_or_else(|| crate::errors::Error::rejected("geometry_unavailable"))?;
    match operation {
        Operation::Move(direction) => {
            if state.is_floating() {
                let step = config.floating_window_move_step();
                let delta = match direction {
                    Direction::West => IVec2::new(-step, 0),
                    Direction::East => IVec2::new(step, 0),
                    Direction::North => IVec2::new(0, -step),
                    Direction::South => IVec2::new(0, step),
                    _ => return Err(crate::errors::Error::rejected("invalid_floating_direction")),
                };
                let origin = IVec2::new(
                    frame.min.x.saturating_add(delta.x),
                    frame.min.y.saturating_add(delta.y),
                );
                let target = floating_target(
                    clamp_origin_to_viewport(origin, frame.size(), viewport),
                    frame.size(),
                )?;
                commands.reposition_entity(entity, target.min);
                return Ok(());
            }
            Err(crate::errors::Error::rejected("invalid_geometry_domain"))
        }
        Operation::ToggleFloating => unreachable!("answered above the geometry bar"),
        Operation::Snap => {
            let frame = windows
                .input_frame(entity)
                .ok_or_else(|| crate::errors::Error::rejected("geometry_unavailable"))?;
            let origin = clamp_origin_to_viewport(frame.min, frame.size(), viewport);
            if state.is_floating() {
                commands.reposition_entity(entity, origin);
            } else {
                Admission::tiled_column(strip, entity)?;
                // `Snap` anchors the content's left edge where the window itself
                // was clamped to; the reveal applies the column slot's content
                // offset, which includes a left-side bar. It is an anchored
                // reveal, not a minimum shortfall: the command named a place.
                apply_reveal(
                    RevealRequest {
                        target: ScrollTarget {
                            entity: strip_entity,
                            strip,
                            mode: config.position_mode(),
                            viewport,
                            current: view.strip_offset,
                        },
                        entity,
                        reason: RevealReason::Command,
                        mode: RevealMode::Anchor { screen_x: origin.x },
                        target_y: view.strip_offset.y,
                    },
                    &windows,
                    &participants,
                    &mut commands,
                );
            }
            Ok(())
        }
        Operation::Maximize => {
            if state.is_tiled() {
                admission.writable_column(strip, entity)?;
            }
            let marker = windows.full_width(entity).or_else(|| {
                state
                    .is_tiled()
                    .then(|| strip.tab_group(entity))
                    .flatten()
                    .and_then(|members| {
                        members
                            .into_iter()
                            .find_map(|member| windows.full_width(member))
                    })
            });
            let restoring = marker.is_some();
            let target = if let Some(marker) = marker {
                if let Some(frame) = marker.floating_frame {
                    super::checked_frame_size(frame)
                        .ok_or_else(|| crate::errors::Error::rejected("invalid_restore_frame"))?;
                    frame
                } else {
                    let width = super::checked_ratio_width(marker.width_ratio, viewport.width())
                        .ok_or_else(|| crate::errors::Error::rejected("invalid_restore_width"))?;
                    super::checked_window_frame(frame.min, viewport.size().with_x(width))
                        .ok_or_else(|| crate::errors::Error::rejected("invalid_restore_frame"))?
                }
            } else {
                viewport
            };
            // Tiled maximize is admitted by the column intent domain.
            if !state.is_floating() {
                return Err(crate::errors::Error::rejected("invalid_geometry_domain"));
            }
            super::apply_column_sizes(vec![(entity, target.size())], &mut commands);
            if !restoring {
                commands.entity(entity).insert(FullWidthMarker {
                    width_ratio: f64::from(frame.width()) / f64::from(viewport.width()),
                    floating_frame: state.is_floating().then_some(frame),
                });
            }
            commands.reposition_entity(entity, target.min);
            if state.is_tiled() {
                commands.reshuffle_around(entity);
            }
            Ok(())
        }
        Operation::Center => {
            if state.is_tiled() {
                if !strip.contains(entity) {
                    return Err(crate::errors::Error::rejected(
                        "layout_membership_unresolved",
                    ));
                }
                // `Center` is the same anchored reveal as `Snap` with a different
                // content-edge anchor x. The vertical offset is not part of the
                // anchor, so the reveal keeps the strip's current y.
                let screen_x = display.screen_area().center().x - frame.width() / 2;
                apply_reveal(
                    RevealRequest {
                        target: ScrollTarget {
                            entity: strip_entity,
                            strip,
                            mode: config.position_mode(),
                            viewport,
                            current: view.strip_offset,
                        },
                        entity,
                        reason: RevealReason::Command,
                        mode: RevealMode::Anchor { screen_x },
                        target_y: view.strip_offset.y,
                    },
                    &windows,
                    &participants,
                    &mut commands,
                );
            } else {
                let origin = clamp_origin_to_viewport(
                    viewport.center() - frame.size() / 2,
                    frame.size(),
                    viewport,
                );
                commands.reposition_entity(entity, origin);
            }
            // Centering also brings the pointer to the display, but only under
            // the option that governs keyboard pointer movement: a user who
            // turned that off still expects no pointer jump.
            //
            // The centering itself is retained state and waits for the desktop
            // like any other edit; the pointer move is an immediate side effect
            // with no later realization, so it happens only when the desktop is
            // Spool's to move a pointer on, and is skipped with a reason
            // otherwise (ADR 0011).
            //
            // A Space the display is not showing is the third such case. The
            // window that motivated the command is not on screen there, so
            // there is no arriving focus for the pointer to follow: the move
            // would only steal the pointer, and on a display with its own
            // Spaces it would steal it onto another monitor entirely.
            if config.mouse_follows_focus() {
                let showing = admission.visible_display_for_space(space) == Ok(display.id());
                let reason = if mission_control.as_ref().is_some_and(|overview| overview.0) {
                    Some("Mission Control is open")
                } else if exiting.is_some() {
                    Some("the session is exiting")
                } else if !showing {
                    Some("the window's Space is not being displayed")
                } else {
                    None
                };
                match reason {
                    Some(reason) => debug!(
                        window_id,
                        reason, "centered the window but skipped the pointer move"
                    ),
                    None => window_manager.warp_mouse(viewport.center()),
                }
            }
            Ok(())
        }
        operation @ (Operation::Resize { .. } | Operation::SetWidth(_) | Operation::CycleWidth) => {
            if state.is_floating() {
                let limits = windows.floating_size_limits(entity);
                let Some(target) =
                    super::floating_resize_frame(&operation, frame, viewport, &config, limits)
                else {
                    return if matches!(operation, Operation::Resize { .. } | Operation::CycleWidth)
                    {
                        Ok(())
                    } else {
                        Err(crate::errors::Error::rejected("invalid_geometry"))
                    };
                };
                if target != frame {
                    commands.entity(entity).remove::<FullWidthMarker>();
                    commands.reposition_entity(entity, target.min);
                    commands.resize_entity(entity, target.size());
                }
                return Ok(());
            }
            Err(crate::errors::Error::rejected("invalid_geometry_domain"))
        }
        _ => Err(crate::errors::Error::rejected(
            "unsupported explicit operation",
        )),
    }
}
