//! Coalesces user- or application-driven tiled-window geometry changes.
//!
//! macOS may emit many interleaved move and resize notifications for one
//! pointer gesture. During that burst the confirmed OS frame is kept current
//! for overlays, while the layout intent stays stable. Once the notifications
//! go quiet, the final frame is committed to the strip exactly once.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use crate::config::Config;
use bevy::ecs::change_detection::DetectChanges as _;
use bevy::ecs::entity::Entity;
use bevy::ecs::message::MessageReader;
use bevy::ecs::query::{Has, With, Without};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::math::IRect;
use bevy::time::Time;
use tracing::{Level, debug, instrument};

use super::layout::{IntentTicket, LayoutStrip, WidthIntent};
use super::reconcile::WindowUnavailable;
use super::workspace::WindowSpaceReassignmentPending;
use super::{
    Bounds, DesiredWindowFrame, Floating, MouseHeldMarker, NativeFullscreen, ObservedWindowFrame,
    Position, PresentedWindowFrame, RepositionMarker, ResizeMarker, StripOffset,
    WindowFrameCommitSuspended, WindowFrameMotion, WindowVisibility,
    window_frame::WindowFrameReprojectionRequested,
};
use crate::events::Event;
use crate::manager::Window;
use crate::platform::{WinID, WindowIncarnation};

const GEOMETRY_QUIET_PERIOD: Duration = Duration::from_millis(150);

/// Binds an external sample to both the author's edit and the one fact the edit
/// does not carry: which configuration produced the projection.
///
/// The edit half is the strip's own [`IntentTicket`], taken once by
/// [`LayoutStrip::projected_intent_ticket`] — this type never reads the strip a
/// second time for the revisions or slots the ticket already holds. Configuration
/// change ticks also reject a candidate before the layout pass has refreshed
/// inherited width or viewport projections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GeometryContext {
    ticket: IntentTicket,
    target: IRect,
    configuration_tick: u32,
}

impl GeometryContext {
    pub(crate) fn capture(
        entity: Entity,
        target: IRect,
        configuration_tick: u32,
        strip: &LayoutStrip,
        eligible: &impl Fn(Entity) -> bool,
    ) -> Option<Self> {
        Some(Self {
            ticket: strip.projected_intent_ticket(entity, eligible)?,
            target,
            configuration_tick,
        })
    }
}

#[derive(Clone, Debug)]
struct PendingGeometry {
    window_id: WinID,
    incarnation: WindowIncarnation,
    start: IRect,
    latest: IRect,
    last_signal: Duration,
    context: GeometryContext,
    explicit: bool,
}

/// Session-local ledger of tiled windows whose external geometry is still
/// changing. Callers only need to record a confirmed frame or ask whether an
/// entity is settling; notification ordering and quiet-period policy stay
/// inside this module.
#[derive(Debug, Default, Resource)]
pub(crate) struct WindowGeometrySettling {
    pending: HashMap<Entity, PendingGeometry>,
}

impl WindowGeometrySettling {
    #[allow(
        clippy::too_many_arguments,
        reason = "captures identity, frame evidence, time and intent provenance atomically"
    )]
    pub(crate) fn record(
        &mut self,
        entity: Entity,
        window: &Window,
        start: IRect,
        latest: IRect,
        now: Duration,
        context: GeometryContext,
        explicit: bool,
    ) {
        let window_id = window.id();
        let incarnation = window.incarnation();
        self.pending
            .entry(entity)
            .and_modify(|pending| {
                if pending.window_id == window_id && pending.incarnation == incarnation {
                    pending.explicit |= explicit;
                    pending.latest = latest;
                    pending.last_signal = now;
                } else {
                    *pending = PendingGeometry {
                        window_id,
                        incarnation,
                        start,
                        latest,
                        last_signal: now,
                        context: context.clone(),
                        explicit,
                    };
                }
            })
            .or_insert(PendingGeometry {
                window_id,
                incarnation,
                start,
                latest,
                last_signal: now,
                context,
                explicit,
            });
    }

    pub(crate) fn contains(&self, entity: Entity) -> bool {
        self.pending.contains_key(&entity)
    }

    fn take_ready(
        &mut self,
        now: Duration,
        mouse_held: &HashSet<Entity>,
    ) -> Vec<(Entity, PendingGeometry)> {
        let ready = self
            .pending
            .iter()
            .filter_map(|(entity, pending)| {
                (!mouse_held.contains(entity)
                    && now.saturating_sub(pending.last_signal) >= GEOMETRY_QUIET_PERIOD)
                    .then_some(*entity)
            })
            .collect::<Vec<_>>();
        ready
            .into_iter()
            .filter_map(|entity| {
                self.pending
                    .remove(&entity)
                    .map(|pending| (entity, pending))
            })
            .collect()
    }
}

type GeometryWindows<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Window,
        Entity,
        &'static mut Position,
        &'static mut Bounds,
        &'static mut DesiredWindowFrame,
        &'static mut PresentedWindowFrame,
        Option<&'static mut ObservedWindowFrame>,
        Option<&'static WindowVisibility>,
        Has<RepositionMarker>,
        Has<ResizeMarker>,
        Has<WindowFrameMotion>,
        Has<Floating>,
    ),
    (
        Without<LayoutStrip>,
        Without<WindowUnavailable>,
        Without<WindowSpaceReassignmentPending>,
        Without<super::tiled_visibility::ParkedTile>,
    ),
>;

/// Reads move and resize notifications through one seam so their ordering
/// cannot produce two different partial layout updates.
#[instrument(level = Level::TRACE, skip_all)]
#[allow(
    clippy::too_many_lines,
    clippy::too_many_arguments,
    reason = "observation and admissible external intent have distinct ordered gates"
)]
pub(crate) fn observe_external_window_geometry(
    mut messages: MessageReader<Event>,
    mut windows: GeometryWindows,
    layout_strips: Query<&LayoutStrip>,
    focused: super::params::ConfirmedFocus,
    fullscreen: Query<(), With<NativeFullscreen>>,
    participants: super::params::LayoutParticipants,
    config: Res<Config>,
    time: Res<Time>,
    mut settling: ResMut<WindowGeometrySettling>,
    mouse_held: Query<&MouseHeldMarker>,
    mut commands: Commands,
) {
    for event in messages.read() {
        let (window_id, incarnation) = match event {
            Event::WindowMoved {
                window_id,
                incarnation,
            }
            | Event::WindowResized {
                window_id,
                incarnation,
            } => (*window_id, *incarnation),
            _ => continue,
        };

        let Some((
            mut window,
            entity,
            mut position,
            mut bounds,
            mut desired,
            mut presented,
            observed,
            visibility,
            moving,
            resizing,
            presenting,
            floating,
        )) = windows
            .iter_mut()
            .find(|window| window.0.id() == window_id && window.0.incarnation() == incarnation)
        else {
            continue;
        };
        if visibility.is_some()
            || layout_strips
                .iter()
                .any(|strip| strip.is_inactive_tab(entity, focused.focused()))
        {
            continue;
        }
        let Ok(frame) = window.update_frame() else {
            continue;
        };
        let prior_fulfilled = observed
            .as_ref()
            .is_some_and(|value| super::reconcile::frames_equivalent(value.0, desired.0));
        let explicit_gesture = mouse_held.iter().any(|marker| marker.0 == entity);
        let echoed_write = observed
            .as_ref()
            .is_some_and(|observed| super::reconcile::frames_equivalent(observed.0, frame));
        if let Some(mut observed) = observed {
            if observed.0 != frame {
                observed.0 = frame;
            }
        } else {
            commands.entity(entity).insert(ObservedWindowFrame(frame));
        }
        if echoed_write || moving || resizing || presenting {
            continue;
        }
        if fullscreen.contains(entity) || window.try_is_full_screen().unwrap_or(true) {
            continue;
        }

        if floating {
            // Floating windows have no neighbours to disturb, so their ECS
            // projection remains live instead of waiting for the quiet period.
            if position.0 != frame.min {
                position.0 = frame.min;
            }
            if bounds.0 != frame.size() {
                bounds.0 = frame.size();
            }
            if desired.0 != frame {
                desired.0 = frame;
            }
            if presented.0 != frame {
                presented.0 = frame;
            }
            continue;
        }

        // Stable geometry alone does not prove user intent. Never adopt a
        // conflicting observation over an outstanding target without a gesture.
        if !explicit_gesture && !prior_fulfilled && !settling.contains(entity) {
            continue;
        }
        let Some(context) = layout_strips.iter().find_map(|strip| {
            GeometryContext::capture(
                entity,
                desired.0,
                config.last_changed().get(),
                strip,
                &|member| participants.contains(member),
            )
        }) else {
            continue;
        };
        if !explicit_gesture
            && layout_strips
                .iter()
                .find(|strip| strip.contains(entity))
                .is_some_and(|strip| {
                    height_adoption_blocked(strip, entity, &participants)
                        || strip.index_of(entity).ok().is_none_or(|index| {
                            strip.effective_column_width(index).map_or(true, |width| {
                                width.constrained || width.slot != desired.0.width()
                            })
                        })
                })
        {
            continue;
        }
        // The pre-gesture frame is the one the window was presenting, which is
        // not always `Position` + `Bounds`: a Column Tabs item presents its
        // column's Tabs viewport while those projections keep the item's own
        // size, so reading them here would make a pure move look like a resize.
        let start = presented.0;
        settling.record(
            entity,
            &window,
            start,
            frame,
            time.elapsed(),
            context,
            explicit_gesture,
        );
    }
}

type SettledWindows<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Window,
        &'static mut Position,
        &'static mut Bounds,
        &'static mut DesiredWindowFrame,
        &'static mut PresentedWindowFrame,
        Has<Floating>,
    ),
    (
        With<Window>,
        Without<LayoutStrip>,
        Without<WindowUnavailable>,
        Without<WindowSpaceReassignmentPending>,
        Without<super::tiled_visibility::ParkedTile>,
    ),
>;

type GeometryStrips<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut LayoutStrip,
        &'static mut StripOffset,
        &'static mut Position,
    ),
    (With<LayoutStrip>, Without<Window>),
>;

fn height_adoption_blocked(
    strip: &LayoutStrip,
    entity: Entity,
    participants: &super::params::LayoutParticipants,
) -> bool {
    let Some(item) = strip.height_state(entity) else {
        return true;
    };
    let Ok(index) = strip.index_of(entity) else {
        return true;
    };
    strip
        .effective_stack_heights_for(index, strip.height_viewport(), &|member| {
            participants.contains(member)
        })
        .map_or(true, |heights| {
            heights
                .iter()
                .find(|(id, _)| *id == item.id())
                .is_none_or(|(_, height)| height.constrained)
        })
}

/// A top-edge gesture transfers space from the preceding *participating* item.
/// Other gestures update the target share and redistribute participating
/// siblings proportionally. Retained-but-ordered-out items keep their raw
/// weights and never absorb or donate space.
fn adopt_external_height(
    strip: &mut LayoutStrip,
    entity: Entity,
    start: IRect,
    latest: IRect,
    participants: &super::params::LayoutParticipants,
) -> crate::errors::Result<()> {
    let eligible = |member: Entity| participants.contains(member);
    let index = strip.index_of(entity)?;
    if strip
        .column_height_items(index)
        .map_or(0, <[super::layout::WindowItem]>::len)
        < 2
    {
        return Ok(());
    }
    let viewport = strip.height_viewport();
    let vertical_shift = f64::from(start.min.y) - f64::from(latest.min.y);
    // A vertical gesture belongs to the participant immediately above. It must
    // be the previous *participating* item, never a retained but ordered-out
    // sibling, or the drag would corrupt an excluded weight.
    let has_donor = vertical_shift != 0.0
        && strip
            .height_state(entity)
            .zip(
                strip
                    .effective_stack_heights_for(index, viewport, &eligible)
                    .ok(),
            )
            .is_some_and(|(item, projection)| {
                projection
                    .iter()
                    .position(|(id, _)| *id == item.id())
                    .is_some_and(|ordinal| ordinal > 0)
            });
    let target_points = f64::from(latest.height());
    if has_donor {
        // The previous participant is the sole donor: it alone yields the
        // remainder so untouched siblings keep their exact shares.
        strip.adopt_height_from_previous_for(entity, target_points, viewport, &eligible)?;
    } else {
        strip.adopt_height_for(entity, target_points, viewport, &eligible)?;
    }
    Ok(())
}

/// Commits the final frame of each quiet gesture and invalidates its strip
/// once. Left/top edge corrections are calculated from the pre-gesture frame,
/// never from intermediate notifications.
#[instrument(level = Level::TRACE, skip_all)]
#[allow(
    clippy::too_many_lines,
    clippy::too_many_arguments,
    reason = "fresh read and version validation precede one atomic geometry adoption"
)]
pub(crate) fn settle_external_window_geometry(
    time: Res<Time>,
    config: Res<Config>,
    mut settling: ResMut<WindowGeometrySettling>,
    mut windows: SettledWindows,
    mut strips: GeometryStrips,
    focused: super::params::ConfirmedFocus,
    fullscreen: Query<(), With<NativeFullscreen>>,
    participants: super::params::LayoutParticipants,
    mouse_held: Query<&MouseHeldMarker>,
    mut sync: ResMut<super::reconcile::WindowStateSync>,
    mut commands: Commands,
) {
    let mouse_held = mouse_held.iter().map(|marker| marker.0).collect();
    for (entity, pending) in settling.take_ready(time.elapsed(), &mouse_held) {
        let Ok((_, _, _, desired, _, _)) = windows.get(entity) else {
            continue;
        };
        let current = strips.iter().find_map(|(_, strip, _, _)| {
            GeometryContext::capture(
                entity,
                desired.0,
                config.last_changed().get(),
                strip,
                &|member| participants.contains(member),
            )
        });
        if current.as_ref() != Some(&pending.context) {
            continue;
        }
        if !pending.explicit
            && strips
                .iter()
                .find(|(_, strip, _, _)| strip.contains(entity))
                .is_some_and(|(_, strip, _, _)| {
                    height_adoption_blocked(strip, entity, &participants)
                        || strip.index_of(entity).ok().is_none_or(|index| {
                            strip
                                .effective_column_width(index)
                                .map_or(true, |width| width.constrained)
                        })
                })
        {
            continue;
        }
        if fullscreen.contains(entity)
            || strips
                .iter()
                .any(|(_, strip, _, _)| strip.is_inactive_tab(entity, focused.focused()))
        {
            continue;
        }
        {
            let Ok((mut window, _, _, _, _, floating)) = windows.get_mut(entity) else {
                continue;
            };
            if floating
                || window.id() != pending.window_id
                || window.incarnation() != pending.incarnation
            {
                continue;
            }
            let Ok(fresh) = window.update_frame() else {
                continue;
            };
            commands.entity(entity).insert(ObservedWindowFrame(fresh));
            if fresh != pending.latest {
                settling.record(
                    entity,
                    &window,
                    pending.start,
                    fresh,
                    time.elapsed(),
                    pending.context,
                    pending.explicit,
                );
                continue;
            }
        }
        let Some((_strip_entity, mut strip, mut strip_offset, mut strip_position)) = strips
            .iter_mut()
            .find(|(_, strip, _, _)| strip.contains(entity))
        else {
            continue;
        };
        let mut proposed = strip.clone();
        if pending.start.width() != pending.latest.width()
            && proposed
                .set_width_intent(
                    pending.context.ticket.column,
                    WidthIntent::Absolute(f64::from(pending.latest.width())),
                )
                .is_err()
        {
            continue;
        }
        if pending.start.height() != pending.latest.height()
            && adopt_external_height(
                &mut proposed,
                entity,
                pending.start,
                pending.latest,
                &participants,
            )
            .is_err()
        {
            continue;
        }
        if !proposed.width_budget_is_valid() {
            continue;
        }
        let resized = pending.start.size() != pending.latest.size();
        let next_x = if resized && !strip.tabbed(entity) {
            i64::from(strip_offset.0.x) + i64::from(pending.latest.min.x)
                - i64::from(pending.start.min.x)
        } else {
            i64::from(strip_offset.0.x)
        };
        let Ok(next_x) = i32::try_from(next_x) else {
            continue;
        };
        if resized {
            *strip = proposed;
            // Part of the gesture's own edit, not a motion: the user just let
            // go, so it lands now rather than animating. It belongs on the
            // retained offset — that is what the neighbours' placement is
            // computed from — and the presentation moves with it.
            strip_offset.0.x = next_x;
            strip_position.0.x = next_x;
        }
        // Reality is a presentation starting point; the layout pass alone
        // derives Bounds/Desired from the newly accepted domain transaction.
        if let Ok((_, mut position, _, desired, mut presented, _)) = windows.get_mut(entity) {
            if resized {
                position.0 = pending.latest.min;
            }
            if presented.0 != pending.latest {
                presented.0 = pending.latest;
            }
            // A pure movement is a temporary displacement, not authored
            // position intent: `Position` and `DesiredWindowFrame` keep the
            // target the strip still owns, and only the presentation follows the
            // gesture — so the return animation starts where the user let go
            // instead of jumping. The suspended commit from the drag is resumed
            // against that same target, and one reprojection request makes
            // Render re-derive the unchanged target so Diff animates from the
            // dragged frame back to it.
            if !resized && desired.0 != pending.latest {
                // The realization round that ended with the old physical frame
                // (confirmed, or out of attempts) would refuse this new
                // presentation, so the return starts a fresh one.
                sync.restart_frame_round(entity);
                if let Ok(mut entity_commands) = commands.get_entity(entity) {
                    entity_commands.try_remove::<WindowFrameCommitSuspended>();
                    entity_commands
                        .try_insert((WindowFrameMotion, WindowFrameReprojectionRequested));
                }
            }
        }

        debug!(
            window_id = pending.window_id,
            start = ?pending.start,
            final_frame = ?pending.latest,
            "settled external window geometry"
        );
    }
}

#[cfg(test)]
mod context_tests {
    use super::*;
    use crate::config::MainOptions;
    use crate::tests::{TestHarness, find_window_entity};
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::ecs::world::World;

    fn candidate() -> (TestHarness, Entity) {
        let config: Config = (
            MainOptions {
                window_width_presets: vec![0.5],
                ..Default::default()
            },
            vec![{
                let mut rule = crate::config::WindowParams::new(".*", None);
                rule.width = Some(0.5);
                rule
            }],
        )
            .into();
        let mut harness = TestHarness::new().with_config(config).with_windows(1);
        harness.pump_frames(15);
        let entity = find_window_entity(0, harness.world());
        let initial = harness.world().get::<DesiredWindowFrame>(entity).unwrap().0;
        let external =
            IRect::from_corners(initial.min, initial.max + bevy::math::IVec2::new(80, 0));
        let incarnation = harness.world().get::<Window>(entity).unwrap().incarnation();
        harness.mock_state.os_set_window_frame_silently(0, external);
        harness.world().write_message(Event::WindowResized {
            window_id: 0,
            incarnation,
        });
        harness.pump_frames(1);
        assert!(
            harness
                .world()
                .resource::<WindowGeometrySettling>()
                .contains(entity)
        );
        (harness, entity)
    }

    fn assert_inherited(harness: &mut TestHarness, entity: Entity) {
        let world = harness.world();
        let mut strips = world.query::<&LayoutStrip>();
        let strip = strips
            .iter(world)
            .find(|strip| strip.contains(entity))
            .unwrap();
        assert_eq!(
            strip
                .column_state(strip.index_of(entity).unwrap())
                .unwrap()
                .width,
            WidthIntent::InheritConfig
        );
        assert!(!world.resource::<WindowGeometrySettling>().contains(entity));
    }

    /// A quiet pure-move gesture changes no intent: the drag becomes the
    /// presentation the return starts from, `Position`/`DesiredWindowFrame` keep
    /// the strip's target, and exactly the one-shot request that re-derives that
    /// target and walks the presentation back is raised.
    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "the regression asserts the whole settle decision, one render pass and the return trip"
    )]
    fn pure_move_settles_as_a_presentation_and_requests_one_reprojection() {
        let mut harness = TestHarness::new().with_windows(1);
        harness.pump_frames(15);
        let entity = find_window_entity(0, harness.world());
        let target = harness.world().get::<DesiredWindowFrame>(entity).unwrap().0;
        let position = harness.world().get::<Position>(entity).unwrap().0;
        assert_eq!(
            position, target.min,
            "fixture: the tiled window is on target"
        );
        let dragged = IRect::from_corners(
            target.min + bevy::math::IVec2::new(40, 30),
            target.max + bevy::math::IVec2::new(40, 30),
        );
        let incarnation = harness.world().get::<Window>(entity).unwrap().incarnation();
        let (structure_revision, intent_revision) = {
            let world = harness.world();
            let mut strips = world.query::<&LayoutStrip>();
            let strip = strips
                .iter(world)
                .find(|strip| strip.contains(entity))
                .unwrap();
            let index = strip.index_of(entity).unwrap();
            (
                strip.structure_revision(),
                strip.column_state(index).unwrap().intent_revision,
            )
        };

        harness.mock_state.os_set_window_frame_silently(0, dragged);
        harness.world().write_message(Event::WindowMoved {
            window_id: 0,
            incarnation,
        });
        harness.pump_frames(1);
        assert!(
            harness
                .world()
                .resource::<WindowGeometrySettling>()
                .contains(entity),
            "the gesture is still in flight, so nothing may be adopted yet"
        );
        // A commit that was suspended against this same target while the drag
        // was in flight must not outlive the gesture, or the presentation that
        // carries the window back could never resume.
        harness
            .world()
            .entity_mut(entity)
            .insert(super::WindowFrameCommitSuspended::new(target));

        harness
            .world()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(200));
        harness
            .world()
            .run_system_once(settle_external_window_geometry)
            .unwrap();

        let world = harness.world();
        assert_eq!(
            world.get::<Position>(entity).unwrap().0,
            position,
            "a pure move is not authored position intent"
        );
        assert_eq!(
            world.get::<DesiredWindowFrame>(entity).unwrap().0,
            target,
            "the derived target survives a pure move unchanged"
        );
        assert_eq!(
            world.get::<PresentedWindowFrame>(entity).unwrap().0,
            dragged,
            "the presentation keeps the drag so the return starts there"
        );
        assert_eq!(world.get::<ObservedWindowFrame>(entity).unwrap().0, dragged);
        assert!(
            world.get::<WindowFrameMotion>(entity).is_some(),
            "the return needs the animation stage to carry the presentation back"
        );
        assert!(
            world
                .get::<super::super::window_frame::WindowFrameReprojectionRequested>(entity)
                .is_some(),
            "Render must re-derive the target once so Diff can return the window"
        );
        // One render pass is what turns the request into a Diff: the target is
        // re-derived (unchanged), and because the presented frame is still the
        // drag, the change is a motion from there rather than a snap.
        harness
            .world()
            .run_system_once(crate::ecs::layout::position_layout_windows)
            .unwrap();
        let world = harness.world();
        assert_eq!(
            world.get::<DesiredWindowFrame>(entity).unwrap().0,
            target,
            "Render publishes the same target the strip still owns"
        );
        assert_eq!(
            world.get::<PresentedWindowFrame>(entity).unwrap().0,
            dragged,
            "Diff keeps the drag as the animation origin instead of snapping"
        );
        assert!(world.get::<WindowFrameMotion>(entity).is_some());
        assert!(
            world
                .get::<super::super::window_frame::WindowFrameReprojectionRequested>(entity)
                .is_none(),
            "the request is one-shot: one render consumes it"
        );
        assert!(
            world
                .get::<super::WindowFrameCommitSuspended>(entity)
                .is_none(),
            "the drag's suspended commit must resume against the same target"
        );
        let mut strips = world.query::<&LayoutStrip>();
        let strip = strips
            .iter(world)
            .find(|strip| strip.contains(entity))
            .unwrap();
        let index = strip.index_of(entity).unwrap();
        assert_eq!(
            strip.structure_revision(),
            structure_revision,
            "a pure move invalidates no strip structure"
        );
        assert_eq!(
            strip.column_state(index).unwrap().intent_revision,
            intent_revision,
            "a pure move edits no width or height intent"
        );

        harness.pump_frames(5);
        assert_eq!(
            harness.mock_state.actual_window_frame(0),
            Some(target),
            "the window ends up back on the target it never stopped owning"
        );
        assert_eq!(harness.world().get::<Position>(entity).unwrap().0, position);
    }

    #[test]
    fn configuration_change_invalidates_candidate_even_before_layout_refresh() {
        for refresh_layout in [false, true] {
            let (mut harness, entity) = candidate();
            let config: Config = (
                MainOptions {
                    window_width_presets: vec![0.75],
                    ..Default::default()
                },
                vec![{
                    let mut rule = crate::config::WindowParams::new(".*", None);
                    rule.width = Some(0.75);
                    rule
                }],
            )
                .into();
            harness.world().insert_resource(config);
            if refresh_layout {
                harness.pump_frames(3);
                assert_eq!(
                    harness
                        .world()
                        .get::<DesiredWindowFrame>(entity)
                        .unwrap()
                        .0
                        .width(),
                    768
                );
            } else {
                // No layout/config projection system has run yet: only the
                // configuration tick can distinguish this newer accepted input.
                harness
                    .world()
                    .resource_mut::<Time>()
                    .advance_by(Duration::from_millis(200));
                harness
                    .world()
                    .run_system_once(settle_external_window_geometry)
                    .unwrap();
                assert_eq!(
                    harness
                        .world()
                        .get::<DesiredWindowFrame>(entity)
                        .unwrap()
                        .0
                        .width(),
                    512
                );
            }
            assert_inherited(&mut harness, entity);
        }
    }

    #[test]
    fn viewport_change_invalidates_candidate_before_new_frame_projection() {
        let (mut harness, entity) = candidate();
        {
            let world = harness.world();
            let mut strips = world.query::<&mut LayoutStrip>();
            let mut strip = strips
                .iter_mut(world)
                .find(|strip| strip.contains(entity))
                .unwrap();
            strip.set_width_context(Some(2048), WidthIntent::ViewportRatio(0.5));
        }
        harness
            .world()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(200));
        harness
            .world()
            .run_system_once(settle_external_window_geometry)
            .unwrap();
        assert_inherited(&mut harness, entity);
        assert_eq!(
            harness
                .world()
                .get::<DesiredWindowFrame>(entity)
                .unwrap()
                .0
                .width(),
            512
        );
    }
    #[test]
    fn height_edit_invalidates_an_older_external_geometry_sample() {
        let (mut harness, entity) = candidate();
        {
            let world = harness.world();
            let mut strips = world.query::<&mut LayoutStrip>();
            let mut strip = strips
                .iter_mut(world)
                .find(|strip| strip.contains(entity))
                .unwrap();
            strip.set_height_weight(entity, 2.0).unwrap();
        }
        harness
            .world()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(200));
        harness
            .world()
            .run_system_once(settle_external_window_geometry)
            .unwrap();
        assert_inherited(&mut harness, entity);
        let world = harness.world();
        let mut strips = world.query::<&LayoutStrip>();
        let strip = strips
            .iter(world)
            .find(|strip| strip.contains(entity))
            .unwrap();
        assert_eq!(
            strip.height_state(entity).unwrap().weight().to_bits(),
            2.0_f64.to_bits()
        );
    }

    #[test]
    fn unsupported_column_does_not_block_valid_neighbor_settling_and_adoption() {
        let config: Config = (
            MainOptions {
                window_width_presets: vec![
                    f64::from(crate::tests::TEST_WINDOW_WIDTH)
                        / f64::from(crate::tests::TEST_DISPLAY_WIDTH),
                ],
                ..Default::default()
            },
            vec![],
        )
            .into();
        let mut harness = TestHarness::new().with_config(config).with_windows(2);
        harness.pump_frames(20);
        let blocked = find_window_entity(0, harness.world());
        let valid = find_window_entity(1, harness.world());
        {
            let world = harness.world();
            let mut strips = world.query::<&mut LayoutStrip>();
            let mut strip = strips
                .iter_mut(world)
                .find(|strip| strip.contains(valid))
                .unwrap();
            let column = strip.column_id(blocked).unwrap();
            strip
                .set_column_constraints(
                    column,
                    vec![crate::ecs::layout::WidthConstraint::Unsupported],
                )
                .unwrap();
        }

        let initial = harness.world().get::<DesiredWindowFrame>(valid).unwrap().0;
        let external =
            IRect::from_corners(initial.min, initial.max + bevy::math::IVec2::new(80, 0));
        let incarnation = harness.world().get::<Window>(valid).unwrap().incarnation();
        harness.mock_state.os_set_window_frame_silently(1, external);
        harness.world().write_message(Event::WindowResized {
            window_id: 1,
            incarnation,
        });
        harness.pump_frames(1);

        assert!(
            harness
                .world()
                .resource::<WindowGeometrySettling>()
                .contains(valid),
            "a blocked neighbouring column must not prevent valid geometry from settling"
        );
        harness
            .world()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(200));
        harness
            .world()
            .run_system_once(settle_external_window_geometry)
            .unwrap();
        harness.pump_frames(3);

        assert!(
            !harness
                .world()
                .resource::<WindowGeometrySettling>()
                .contains(valid)
        );
        let adopted = harness.world().get::<DesiredWindowFrame>(valid).unwrap().0;
        assert_eq!(adopted.width(), external.width());
        assert_eq!(harness.mock_state.actual_window_frame(1), Some(adopted));
    }

    /// A strip with `count` stacked windows in one column, a known viewport, and
    /// resolvable width and height projections.
    fn stacked_strip(count: usize) -> (World, LayoutStrip, Vec<Entity>) {
        let mut world = World::new();
        let entities = (0..count)
            .map(|_| world.spawn_empty().id())
            .collect::<Vec<_>>();
        let mut strip = LayoutStrip::new(11);
        for entity in &entities {
            strip.append(*entity);
        }
        for entity in entities.iter().skip(1) {
            strip.stack(*entity).expect("stack the neighbours");
        }
        strip.set_width_context(Some(1200), WidthIntent::Absolute(600.0));
        strip.set_height_context(Some(780));
        (world, strip, entities)
    }

    /// The captured context *is* the strip's ticket: it holds no second copy of
    /// the revisions or slots, so a strip edit cannot leave them disagreeing.
    #[test]
    fn a_captured_context_is_the_strips_projected_ticket() {
        let (_world, strip, entities) = stacked_strip(2);
        let entity = entities[1];
        let target = IRect::new(0, 0, 600, 390);
        let context =
            GeometryContext::capture(entity, target, 7, &strip, &|_| true).expect("context");

        let ticket = strip
            .projected_intent_ticket(entity, &|_| true)
            .expect("projected ticket");
        assert_eq!(context.ticket, ticket, "one ticket, read once");
        assert_eq!(context.target, target);
        assert_eq!(context.configuration_tick, 7);

        // Every fact the context compares comes from that one ticket.
        let index = strip.index_of(entity).expect("stacked member");
        let column = strip.column_state(index).expect("column state");
        assert_eq!(context.ticket.column, column.id);
        assert_eq!(context.ticket.width, column.intent_revision);
        assert_eq!(context.ticket.height, column.height_revision);
        assert_eq!(context.ticket.structure, strip.structure_revision());
    }

    /// A stale candidate is rejected when the configuration, the viewport, or the
    /// structure moved, because each changes what the captured ticket resolves to.
    #[test]
    fn a_captured_context_is_rejected_after_a_configuration_viewport_or_structure_change() {
        let (mut world, mut strip, entities) = stacked_strip(2);
        let entity = entities[1];
        let target = IRect::new(0, 0, 600, 390);
        let captured =
            GeometryContext::capture(entity, target, 7, &strip, &|_| true).expect("context");

        assert_eq!(
            GeometryContext::capture(entity, target, 7, &strip, &|_| true).as_ref(),
            Some(&captured),
            "an unchanged strip and configuration reproduce the same context"
        );
        assert_ne!(
            GeometryContext::capture(entity, target, 8, &strip, &|_| true),
            Some(captured.clone()),
            "a configuration change tick rejects the old candidate"
        );

        // The height viewport is part of what the ticket resolves to, so a
        // viewport change alone invalidates the capture.
        assert!(strip.set_height_context(Some(600)));
        let after_viewport = GeometryContext::capture(entity, target, 7, &strip, &|_| true)
            .expect("context after the viewport change");
        assert_ne!(
            after_viewport.ticket, captured.ticket,
            "a height viewport change re-resolves the same edit differently"
        );

        // A structural edit changes the structure revision, which is also part
        // of the ticket.
        strip.append(world.spawn_empty().id());
        let after_structure = GeometryContext::capture(entity, target, 7, &strip, &|_| true)
            .expect("context after the structural edit");
        assert_ne!(
            after_structure.ticket.structure, after_viewport.ticket.structure,
            "a structural edit is a different edit"
        );
        assert_ne!(
            after_structure.ticket, captured.ticket,
            "and the old candidate is still rejected"
        );
    }
}
