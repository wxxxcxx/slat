use bevy::app::{App, Plugin, Update};
use bevy::ecs::change_detection::{DetectChanges as _, DetectChangesMut, Ref};
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::message::MessageReader;
use bevy::ecs::query::With;
use bevy::ecs::schedule::IntoScheduleConfigs as _;
use bevy::ecs::system::{Commands, In, Populated, Query, Res, Single};
use bevy::math::IRect;
use bevy::time::Time;
use std::time::Duration;
use tracing::{Level, instrument, trace};

use crate::config::Config;
use crate::config::swipe::SwipeGestureDirection;
use crate::ecs::focus::FocusCoordinator;
use crate::ecs::layout::LayoutStrip;
use crate::ecs::params::{ActiveDisplay, LayoutParticipants, LayoutPlacement, Windows};
use crate::ecs::window_frame::checked_frame_size;
use crate::ecs::{
    ActiveWorkspaceMarker, ColumnScrolling, DockPosition, MissionControlActive, Scrolling,
    SendMessageTrigger, SpawnCommandsExt, StripOffset,
};
use crate::events::{Event, InputEvent, ScrollRoute};
use crate::manager::{Display, HitSurface, Origin, WindowManager};
use crate::platform::Modifiers;
use crate::position::{ColumnSlot, PositionMode, placement_offset, scroll_range};
use crate::util::round_px;

pub struct ScrollEventsPlugin;

/// The strip the gesture moves, its laid-out columns and resting offset, and
/// the gesture state when one is running.
type ActiveStrip<'w, 's> = Single<
    'w,
    's,
    (
        Entity,
        &'static LayoutStrip,
        &'static StripOffset,
        Option<&'static mut Scrolling>,
    ),
    With<ActiveWorkspaceMarker>,
>;

impl Plugin for ScrollEventsPlugin {
    fn build(&self, app: &mut App) {
        let mission_control_inactive = |mission_control: Option<Res<MissionControlActive>>| {
            mission_control.is_none_or(|active| !active.0)
        };

        // A gesture must keep running after the fingers stop sending events,
        // since that is when momentum takes over, so it is not gated on input.
        app.add_systems(
            Update,
            ((
                scroll_strip.run_if(mission_control_inactive),
                swiping_timeout,
                column_scrolling_timeout,
            )
                .chain(),),
        );
    }
}

/// Which column projection a placement reads.
///
/// The two differ only while a column's width intent is unresolved, and the
/// difference is the whole point: a **bound** may use the observed-width fallback
/// (it stays close to the truth and keeps a gesture from leaving the strip out of
/// range), while a **target** may not, because a fallback width is not a
/// published position and the ready width moves it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ColumnProjection {
    /// Every anchored column, a blocked one included.
    Anchored,
    /// Only the columns the render has published.
    Published,
}

/// The strip's columns as placement slots, plus the index of `focused` when it
/// is one of them, read from the whole anchored projection.
///
/// The origin and the width both come from [`LayoutStrip::column_positions`],
/// so a placement measures a column exactly as the render lays it out: the
/// projection's eligibility (a member of an in-flight Space reassignment or a
/// retained window whose absence is confirmed holds no slot) and the column's
/// complete slot, padding and Column Tabs bar included. Measuring the width from
/// the window's own frame instead reports it a few points per side narrower than
/// its slot and would understate [`scroll_range`].
pub(super) fn column_slots(
    strip: &LayoutStrip,
    windows: &Windows,
    focused: Option<Entity>,
    participants: &LayoutParticipants,
    viewport_height: i32,
) -> (Vec<ColumnSlot>, Option<usize>) {
    let (slots, focused_index, _) = column_slots_from(
        ColumnProjection::Anchored,
        strip,
        windows,
        focused,
        participants,
        viewport_height,
    );
    (slots, focused_index)
}

fn column_slots_from(
    projection: ColumnProjection,
    strip: &LayoutStrip,
    windows: &Windows,
    focused: Option<Entity>,
    participants: &LayoutParticipants,
    viewport_height: i32,
) -> (Vec<ColumnSlot>, Option<usize>, Option<i32>) {
    let get_window_frame = |entity| {
        participants
            .contains(entity)
            .then(|| windows.target_frame(entity))
            .flatten()
    };
    let get_observed_frame = |entity| {
        participants
            .contains(entity)
            .then(|| windows.observed_frame(entity))
            .flatten()
    };
    let columns = match projection {
        ColumnProjection::Anchored => strip
            .column_positions_with_observed(
                &get_window_frame,
                &get_observed_frame,
                Some(viewport_height),
            )
            .collect::<Vec<_>>(),
        ColumnProjection::Published => strip
            .published_column_positions(
                &get_window_frame,
                &get_observed_frame,
                Some(viewport_height),
            )
            .collect::<Vec<_>>(),
    };
    let mut slots = Vec::with_capacity(columns.len());
    let mut focused_index = None;
    let mut focused_content_left = None;
    for placement in columns {
        if focused.is_some_and(|entity| {
            participants.contains(entity)
                && placement
                    .column
                    .window_iter()
                    .any(|member| member == entity)
        }) {
            focused_index = Some(slots.len());
            focused_content_left = Some(placement.content_left);
        }
        // Reveal placement and the scroll range both measure the column's content
        // rectangle, which is the whole column: a floating Column Tabs bar adds no
        // width, so it can neither widen the scroll range nor be required by a
        // reveal ([ADR
        // 0049](../../docs/adr/0049-column-tabs-bar-floats-outside-column-layout.md)).
        slots.push(ColumnSlot::new(placement.content_left, placement.extent));
    }
    (slots, focused_index, focused_content_left)
}

/// One strip's resting offset and the geometry that bounds where it may go.
/// The one clamped writer takes this as one value, so the write path stays one
/// shape.
pub(crate) struct ScrollTarget<'a> {
    pub entity: Entity,
    pub strip: &'a LayoutStrip,
    /// The position mode whose [`scroll_range`] bounds the write. A target and a
    /// bound are different questions: the target comes from [`RevealMode`], the
    /// bound from this mode.
    pub mode: PositionMode,
    /// The strip's own display viewport, from [`strip_viewport`].
    pub viewport: IRect,
    pub current: Origin,
}

/// The one viewport a strip's placement reads: the usable area of the display
/// that owns the strip.
///
/// A strip lives on exactly one display, so its own `ChildOf` answers which
/// viewport bounds its offsets. Asking [`ActiveDisplay`](crate::ecs::params::ActiveDisplay)
/// instead would make a hidden Space's structural change read the Space the user
/// is looking at, and asking the native topology would make the same strip answer
/// twice.
pub(crate) fn strip_viewport(
    strip_display: Entity,
    displays: &Query<(&Display, Option<&DockPosition>)>,
    config: &Config,
) -> Option<IRect> {
    let (display, dock) = displays.get(strip_display).ok()?;
    let viewport = display.viewport(dock, config);
    checked_frame_size(viewport).is_some().then_some(viewport)
}

/// What asked for a reveal.
///
/// The reason is the caller's purpose, nothing more: it is traced and it keeps
/// the caller from describing geometry, but it is not state a later pass reads
/// back. A reveal leaves no arrival state behind
/// ([ADR 0036](../../docs/adr/0036-active-visible-space-gates-reveal.md)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RevealReason {
    /// A confirmed focus change the coordinator reported as an intent: a
    /// keyboard change, a command, or a click that has confirmed.
    ConfirmedFocus,
    /// The focus an explicitly requested Space arrived with, revealed once on
    /// the frame that Space becomes active.
    SpaceArrival,
    /// A settled structural edit: a column added, removed or resized, or a
    /// viewport change.
    StructuralChange,
    /// A cross-Space follow's target, placed while the native slide runs.
    SpaceFollow,
    /// The `reveal` command: the user's way back after a manual scroll parked
    /// the focused window out of view.
    Command,
    /// An [`EnsureVisibleMarker`](crate::ecs::EnsureVisibleMarker): a click
    /// ([ADR 0034](../../docs/adr/0034-click-intent-owns-reveal.md)), a
    /// navigation request, or an edit that must keep its window on screen.
    EnsureVisible,
}

/// Whether a reveal pass may write for a strip on this frame.
///
/// Three passes asked this question with the same expression, which made "the
/// activation frame writes nothing" a rule to remember in three places
/// ([ADR 0035](../../docs/adr/0035-one-reveal-one-target.md) §1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StripActivation {
    /// The strip is not the active one. A pass that edits a hidden Space's
    /// retained layout still writes; a pass that answers the user's intent waits
    /// for the Space to become visible.
    Waiting,
    /// The strip became the active one this tick. Its focus and its widths are
    /// the handover's, not settled layout, so the arrival writes nothing.
    Arrival,
    /// A settled strip: the pass owns its target.
    Settled,
}

/// Reads [`StripActivation`] from the strip's marker.
pub(crate) fn strip_activation(
    active_marker: Option<&Ref<ActiveWorkspaceMarker>>,
) -> StripActivation {
    match active_marker {
        None => StripActivation::Waiting,
        Some(marker) if marker.is_added() => StripActivation::Arrival,
        Some(_) => StripActivation::Settled,
    }
}

/// Where a reveal takes the strip's resting x from.
///
/// The modes are different **questions**, not different writers: every mode is
/// written by the same clamped write, and none may be rewritten into another,
/// because the callers mean different things by "show me this column".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RevealMode {
    /// The position mode decides, including its anchors (`left`/`right`/`center`
    /// /`packed`) and the minimum-shortfall [`PositionMode::Visible`], which
    /// leaves a fully visible column exactly where it is.
    Position(PositionMode),
    /// A command named the screen x this window's content left edge should land
    /// on. `Snap` and `Center` differ in that x, not in how it is written: the
    /// target subtracts the placement's `content_left`. The column's content
    /// extent is still what bounds the write, and a floating Column Tabs bar never
    /// widens it.
    Anchor { screen_x: i32 },
}

/// The `visible` target, made stable under re-derivation.
///
/// `visible` is the one mode that reads the offset it is replacing. A column that
/// **cannot** fit the viewport therefore has two equally valid answers — press
/// its left edge or its right edge against the viewport — and the mode picks
/// between them from the current offset. Two passes revealing the same column in
/// one frame would then each move the strip: `-912` puts the right edge flush,
/// and re-deriving from there answers "the left edge is off screen" and moves to
/// `-400`.
///
/// A reveal therefore keeps an offset that already presses one of the column's
/// edges against the viewport. Both are "as visible as this column can be", so
/// the second pass finds the strip where it would have put it and one intent
/// keeps one target, whichever pass runs first. A column that fits is already
/// stable: the mode returns the current offset once the column is fully visible.
fn settled_visible_offset(
    columns: &[ColumnSlot],
    focused: usize,
    viewport: IRect,
    current: i32,
) -> Option<i32> {
    let column = *columns.get(focused)?;
    let left = i64::from(column.layout_x) + i64::from(current);
    let right = left + i64::from(column.width);
    let wider_than_viewport = column.width > viewport.width();
    let pressed_left = left == i64::from(viewport.min.x);
    let pressed_right = right == i64::from(viewport.max.x);
    if wider_than_viewport && (pressed_left || pressed_right) {
        return Some(current);
    }
    placement_offset(PositionMode::Visible, columns, focused, viewport, current)
}

/// One reveal: which window, why, and how its column's resting place is chosen.
pub(crate) struct RevealRequest<'a> {
    /// The strip and the geometry that bounds its write.
    pub target: ScrollTarget<'a>,
    /// The window whose column should be revealed.
    pub entity: Entity,
    /// The caller's purpose. Traced; never read back.
    pub reason: RevealReason,
    /// How the resting x is chosen.
    pub mode: RevealMode,
    /// The y the strip rests at. Every reveal keeps the current y except the
    /// reshuffle pass, which also re-derives it from the strip's display.
    pub target_y: i32,
}

/// The one reveal entry point: derive the target, then write it through the one
/// clamped writer.
///
/// Callers state a [`RevealRequest`] and no geometry: no trigger, command or
/// structural pass picks a viewport, reads a window's own frame, or writes an
/// offset itself. The target comes from
/// [`LayoutStrip::published_column_positions`] only
/// ([ADR 0035](../../docs/adr/0035-one-reveal-one-target.md)): while a
/// column's width is unresolved the render publishes no place for it, so the
/// strip keeps the offset it has and the change that publishes the width
/// re-enters this path with the final layout.
pub(crate) fn apply_reveal(
    request: RevealRequest<'_>,
    windows: &Windows,
    participants: &LayoutParticipants,
    commands: &mut Commands,
) {
    let RevealRequest {
        target: scroll,
        entity,
        reason,
        mode,
        target_y,
    } = request;
    let ScrollTarget {
        entity: strip_entity,
        strip,
        viewport,
        current,
        ..
    } = scroll;
    let (columns, focused_index, focused_content_left) = column_slots_from(
        ColumnProjection::Published,
        strip,
        windows,
        Some(entity),
        participants,
        viewport.height(),
    );
    let Some(focused_index) = focused_index else {
        trace!(
            "reveal: strip {strip_entity} has no published slot for {entity:?} ({reason:?}); keeping offset {}",
            current.x
        );
        return;
    };
    let desired_x = match mode {
        RevealMode::Position(PositionMode::Visible) => {
            settled_visible_offset(&columns, focused_index, viewport, current.x)
        }
        RevealMode::Position(mode) => {
            placement_offset(mode, &columns, focused_index, viewport, current.x)
        }
        RevealMode::Anchor { screen_x } => focused_content_left.and_then(|content_left| {
            i32::try_from(i64::from(screen_x) - i64::from(content_left)).ok()
        }),
    };
    let Some(desired_x) = desired_x else {
        trace!(
            "reveal: no representable target for {entity:?} ({reason:?}); keeping offset {}",
            current.x
        );
        return;
    };
    set_strip_offset_clamped(
        scroll,
        Origin::new(desired_x, target_y),
        windows,
        participants,
        commands,
    );
}

/// Scroll `focused` within its column under the vertical meaning of `mode`.
/// `Center` centers the item; every other position mode makes the smallest move
/// that exposes it. The write is deferred so this composes with the horizontal
/// strip writer and structural layout publication in one command batch.
pub(super) fn scroll_column_into_view(
    strip_entity: Entity,
    strip: &LayoutStrip,
    focused: Entity,
    viewport_height: i32,
    mode: PositionMode,
    eligible: &impl Fn(Entity) -> bool,
    commands: &mut Commands,
) {
    let target = strip.column_scroll_target(
        focused,
        Some(viewport_height),
        eligible,
        mode == PositionMode::Center,
    );
    match target {
        Ok(Some(offset)) => {
            let Ok(index) = strip.index_of(focused) else {
                return;
            };
            commands.queue(move |world: &mut bevy::prelude::World| {
                let Some(mut strip) = world.get_mut::<LayoutStrip>(strip_entity) else {
                    return;
                };
                if strip.set_scroll_offset_y(index, offset).unwrap_or(false) {
                    strip.set_changed();
                }
            });
        }
        Ok(None) => {}
        Err(error) => {
            trace!(%error, "unable to derive a column scroll offset");
        }
    }
}

/// Scrolls the focused window into view on both layout axes under `mode`, or
/// the configured position mode when `None`.
///
/// The command is the way back after a manual scroll parks the focused window
/// out of view. The horizontal strip keeps the existing position-mode
/// semantics. A column has no left/right axis, so only `Center` has a distinct
/// vertical meaning; every other mode makes the smallest move needed to expose
/// the focused item and leaves an already-visible item where it is.
///
/// Both offsets go through their normal clamped writers, so an explicit reveal
/// cannot park either content surface out of range. A floating window is a
/// member of no strip, so there is nothing to scroll and the command succeeds
/// having moved nothing; with nothing focused it is refused.
#[instrument(level = Level::DEBUG, skip_all)]
pub(crate) fn reveal_focused_window(
    In(mode): In<Option<PositionMode>>,
    placement: LayoutPlacement,
    strips: Query<(Entity, &LayoutStrip, &StripOffset, &ChildOf)>,
    displays: Query<(&Display, Option<&DockPosition>)>,
    config: Res<Config>,
    mut commands: Commands,
) -> crate::errors::Result<()> {
    let Some((_, entity)) = placement.windows.focused() else {
        return Err(crate::errors::Error::rejected("no_focused_window"));
    };
    let Some((strip_entity, strip, strip_offset, child_of)) = strips
        .iter()
        .find(|(_, strip, _, _)| strip.contains(entity))
    else {
        return Ok(());
    };
    let Some(viewport) = strip_viewport(child_of.parent(), &displays, &config) else {
        return Err(crate::errors::Error::rejected("display_not_found"));
    };
    let selected_mode = mode.unwrap_or_else(|| config.position_mode());
    apply_reveal(
        RevealRequest {
            target: ScrollTarget {
                entity: strip_entity,
                strip,
                mode: selected_mode,
                viewport,
                current: strip_offset.0,
            },
            entity,
            reason: RevealReason::Command,
            mode: RevealMode::Position(selected_mode),
            target_y: strip_offset.0.y,
        },
        &placement.windows,
        &placement.participants,
        &mut commands,
    );
    scroll_column_into_view(
        strip_entity,
        strip,
        entity,
        viewport.height(),
        selected_mode,
        &|candidate| placement.height_eligible(candidate),
        &mut commands,
    );
    Ok(())
}

/// The one clamped write: clamp `desired.x` into the strip's range and write the
/// resulting offset when it differs from the one the strip holds.
///
/// Every path that moves a strip's resting place — a gesture, a reveal, and a
/// structural clamp — comes through here, which is why no caller can park the
/// strip out of range and why there is no second writer to keep in step. The
/// range is read from the anchored projection: a bound may use the
/// observed-width fallback, because it only limits where the strip may rest and
/// never chooses where it rests.
pub(super) fn set_strip_offset_clamped(
    target: ScrollTarget<'_>,
    desired: Origin,
    windows: &Windows,
    participants: &LayoutParticipants,
    commands: &mut Commands,
) {
    let ScrollTarget {
        entity,
        strip,
        mode,
        viewport,
        current,
    } = target;
    let (columns, _) = column_slots(strip, windows, None, participants, viewport.height());
    let (low, high) = scroll_range(mode, &columns, viewport);
    let offset = desired.x.clamp(low, high);
    if offset != current.x || desired.y != current.y {
        commands.set_strip_offset(entity, Origin::new(offset, desired.y));
    }
}

/// Clamp an existing offset into the strip's range, writing only when it moved.
/// A structural change with no focused window does nothing else.
pub(super) fn clamp_strip_offset(
    target: ScrollTarget<'_>,
    windows: &Windows,
    participants: &LayoutParticipants,
    commands: &mut Commands,
) {
    let desired = target.current;
    set_strip_offset_clamped(target, desired, windows, participants, commands);
}

/// What one frame's input events amount to, before any displacement is applied.
#[derive(Default)]
struct GestureInput {
    horizontal_delta: f64,
    vertical_delta: f64,
    gesture_delta: f64,
    touchpad_down: bool,
    has_scroll_event: bool,
    has_gesture_event: bool,
    /// The route a scroll chord stated, when one did (ADR 0058). A strip route
    /// already folded its vertical component into the horizontal displacement; a
    /// column route must not fall through to the strip.
    routed: Option<ScrollRoute>,
}

/// Reads this frame's scroll and swipe events into one [`GestureInput`].
fn read_gesture_input(
    messages: &mut MessageReader<InputEvent>,
    config: &Config,
    scroll_scale: f64,
) -> GestureInput {
    let mut input = GestureInput::default();
    for InputEvent(event) in messages.read() {
        match event {
            Event::TouchpadDown => {
                input.touchpad_down = true;
                input.horizontal_delta = 0.0;
                input.vertical_delta = 0.0;
            }
            Event::Scroll { delta, axis, route } => {
                let delta = *delta * scroll_scale;
                match route {
                    ScrollRoute::Auto => match axis {
                        crate::events::ScrollAxis::Horizontal => input.horizontal_delta += delta,
                        crate::events::ScrollAxis::Vertical => input.vertical_delta += delta,
                    },
                    // A binding stated where this input belongs, so the axis no
                    // longer decides. Vertical input routed to the strip is the
                    // strip's own displacement, never the column's.
                    ScrollRoute::Strip => {
                        input.horizontal_delta += delta;
                        input.routed = Some(ScrollRoute::Strip);
                    }
                    ScrollRoute::Column => {
                        input.vertical_delta += delta;
                        input.routed = Some(ScrollRoute::Column);
                    }
                }
                input.has_scroll_event = true;
            }
            Event::Swipe { delta, fingers }
                if config
                    .swipe_gesture_fingers()
                    .is_some_and(|fingers_configured| fingers_configured == *fingers) =>
            {
                input.horizontal_delta += delta;
                input.gesture_delta += delta;
                input.has_scroll_event = true;
                input.has_gesture_event = true;
            }
            _ => (),
        }
    }
    input
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ColumnScroll {
    consumed: bool,
    update: Option<(usize, i32)>,
    focus_target: Option<Entity>,
}

/// The ownership of a vertical wheel gesture at the pointer.
///
/// Chrome consumes the gesture before the strip sees it. A missing platform
/// target consumes nothing and must not fall through to a different surface.
/// Only a foreign window retains the old vertical-to-horizontal fallback when
/// its column has no vertical overflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColumnScrollOutcome {
    ConsumedByChrome,
    NoTarget,
    ForeignWindow(ColumnScroll),
}

/// Scroll the column immediately under the pointer when it has vertical
/// overflow.
#[allow(clippy::too_many_arguments)]
fn scroll_column_under_cursor(
    strip: &LayoutStrip,
    placement: &LayoutPlacement,
    window_manager: &WindowManager,
    viewport: IRect,
    delta: f64,
    direction_modifier: f64,
    sensitivity: f64,
    focused: Option<Entity>,
) -> ColumnScrollOutcome {
    let Some(point) = window_manager.cursor_position() else {
        return ColumnScrollOutcome::NoTarget;
    };
    let Ok(hit) = window_manager.find_window_at_point(&point) else {
        return ColumnScrollOutcome::NoTarget;
    };
    let window_id = match hit {
        HitSurface::SpoolChrome(_) => return ColumnScrollOutcome::ConsumedByChrome,
        HitSurface::NoTarget => return ColumnScrollOutcome::NoTarget,
        HitSurface::ForeignWindow(window_id) => window_id,
    };
    let Some((_, entity)) = placement.windows.find_any(window_id) else {
        return ColumnScrollOutcome::ForeignWindow(ColumnScroll::default());
    };
    let Ok(index) = strip.index_of(entity) else {
        return ColumnScrollOutcome::ForeignWindow(ColumnScroll::default());
    };
    let projection =
        strip.effective_stack_heights_for(index, Some(viewport.height()), &|candidate| {
            placement.height_eligible(candidate)
        });
    let Ok(projection) = projection else {
        return ColumnScrollOutcome::ForeignWindow(ColumnScroll::default());
    };
    if projection.content_height <= viewport.height() {
        return ColumnScrollOutcome::ForeignWindow(ColumnScroll::default());
    }
    let max_scroll = projection.content_height - viewport.height();
    let current = strip
        .scroll_offset_y(index)
        .unwrap_or(0)
        .clamp(0, max_scroll);
    let displacement =
        round_px(delta * f64::from(viewport.height()) * direction_modifier * sensitivity);
    let target = current.saturating_add(displacement).clamp(0, max_scroll);
    let focus_target = focused.filter(|_| target != current).and_then(|focused| {
        focus_after_column_scroll(
            strip,
            index,
            &projection,
            focused,
            target > current,
            target,
            viewport,
            placement,
        )
    });
    ColumnScrollOutcome::ForeignWindow(ColumnScroll {
        consumed: true,
        update: (target != current).then_some((index, target)),
        focus_target,
    })
}

#[allow(clippy::too_many_arguments)]
fn focus_after_column_scroll(
    strip: &LayoutStrip,
    index: usize,
    projection: &crate::ecs::layout::ColumnHeightProjection,
    focused: Entity,
    scroll_down: bool,
    target: i32,
    viewport: IRect,
    placement: &LayoutPlacement,
) -> Option<Entity> {
    let items = strip.column_height_items(index)?;
    let focused_item = items
        .iter()
        .find(|item| item.members().contains(&focused))?;
    let focused_index = projection
        .iter()
        .position(|(id, _)| *id == focused_item.id())?;
    let mut top = 0_i32;
    let mut spans = Vec::with_capacity(projection.heights.len());
    for &(id, height) in projection.iter() {
        spans.push((id, top, height.slot));
        top = top.saturating_add(height.slot);
    }
    let &(_, focused_top, focused_height) = spans.get(focused_index)?;
    let viewport_top = target;
    let viewport_bottom = target.saturating_add(viewport.height());
    let focused_above = focused_top.saturating_add(focused_height) <= viewport_top;
    let focused_below = focused_top >= viewport_bottom;
    let candidate = if scroll_down && focused_above {
        spans
            .iter()
            .skip(focused_index + 1)
            .find(|(_, top, height)| {
                top.saturating_add(*height) > viewport_top && *top < viewport_bottom
            })
    } else if !scroll_down && focused_below {
        spans[..focused_index]
            .iter()
            .rev()
            .find(|(_, top, height)| {
                top.saturating_add(*height) > viewport_top && *top < viewport_bottom
            })
    } else {
        None
    }?;
    let item = items.iter().find(|item| item.id() == candidate.0)?;
    item.members()
        .iter()
        .copied()
        .find(|candidate| placement.height_eligible(*candidate))
}

/// Applies scroll wheel and swipe events to the strip's offset, and carries the
/// gesture's momentum after the fingers stop.
///
/// A gesture is an edit to the offset, not an overlay: the strip rests where the
/// gesture left it, and only a structural change or a focus change may overwrite
/// it. The displacement is clamped into the strip's [`scroll_range`], so the
/// gesture cannot park it out of range either.
#[instrument(level = Level::TRACE, skip_all)]
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "one input frame resolves horizontal strip and vertical column scrolling against the same gesture state"
)]
fn scroll_strip(
    mut messages: MessageReader<InputEvent>,
    active_display: ActiveDisplay,
    mut active_workspace: ActiveStrip,
    placement: LayoutPlacement,
    time: Res<Time>,
    config: Res<Config>,
    window_manager: Res<WindowManager>,
    focus: Res<FocusCoordinator>,
    mut commands: Commands,
) {
    let swipe_sensitivity = config.swipe_sensitivity();

    // Normalization: Touchpad deltas are typically small fractions.
    // Scroll wheel deltas can be larger. We scale it down slightly
    // to match the "feel" of a finger swipe.
    const SCROLL_SCALE_UPPER: f64 = 0.15;
    const SCROLL_SCALE_LOWER: f64 = 0.005;
    const SCROLL_FULL_RANGE: f64 = 2.0;
    let scroll_scale = SCROLL_SCALE_LOWER
        + ((SCROLL_SCALE_UPPER - SCROLL_SCALE_LOWER) / SCROLL_FULL_RANGE) * swipe_sensitivity;
    let GestureInput {
        mut horizontal_delta,
        vertical_delta,
        gesture_delta,
        touchpad_down,
        has_scroll_event,
        has_gesture_event,
        routed,
    } = read_gesture_input(&mut messages, &config, scroll_scale);

    let (entity, strip, strip_offset, scrolling) = &mut *active_workspace;
    if scrolling.is_none() && !touchpad_down && !has_scroll_event {
        return;
    }

    let viewport = active_display.viewport(&config);
    let direction_modifier = match config.swipe_gesture_direction() {
        SwipeGestureDirection::Natural => -1.0,
        SwipeGestureDirection::Reversed => 1.0,
    };
    let column_scroll = (vertical_delta.abs() > f64::EPSILON).then(|| {
        scroll_column_under_cursor(
            strip,
            &placement,
            &window_manager,
            viewport,
            vertical_delta,
            direction_modifier,
            swipe_sensitivity,
            focus.snapshot().confirmed_entity(),
        )
    });
    let (column_scroll_owned, vertical_update, focus_target, vertical_falls_through) =
        match column_scroll {
            Some(ColumnScrollOutcome::ConsumedByChrome) => {
                // The Bar receives its own wheel event. Keep the gesture away
                // from the outer strip, including when no column overflows.
                (false, None, None, false)
            }
            Some(ColumnScrollOutcome::NoTarget) => {
                // No surface owns this wheel. It is not consumed by Spool, but
                // it must not be reinterpreted as horizontal navigation either.
                (false, None, None, false)
            }
            Some(ColumnScrollOutcome::ForeignWindow(scroll)) => (
                scroll.consumed,
                scroll.update,
                scroll.focus_target,
                !scroll.consumed,
            ),
            None => (false, None, None, true),
        };
    if column_scroll_owned && let Ok(mut entity_commands) = commands.get_entity(*entity) {
        entity_commands.insert(ColumnScrolling {
            last_event: time.elapsed(),
        });
    }
    if let Some((index, target)) = vertical_update {
        let strip_entity = *entity;
        commands.queue(move |world: &mut bevy::prelude::World| {
            let Some(mut strip) = world.get_mut::<LayoutStrip>(strip_entity) else {
                return;
            };
            if strip.set_scroll_offset_y(index, target).unwrap_or(false) {
                strip.set_changed();
            }
        });
    }
    if let Some(target) = focus_target {
        // Scroll inheritance is derived from the gesture, not a new explicit
        // focus intent. Keep manual column ownership until the gesture settles.
        commands.restore_focus_entity(target, true);
    }
    if vertical_falls_through && routed != Some(ScrollRoute::Column) {
        horizontal_delta += vertical_delta;
    }
    let has_horizontal_input = horizontal_delta.abs() > f64::EPSILON || has_gesture_event;
    if scrolling.is_none() && !touchpad_down && !has_horizontal_input {
        return;
    }
    let viewport_width = f64::from(viewport.width());
    let dt = time.delta_secs_f64();
    let new_velocity = if has_gesture_event && dt > 0.0 {
        gesture_delta * swipe_sensitivity / dt
    } else {
        0.0
    };

    let mut velocity = 0.0;
    if let Some(scrolling) = scrolling.as_mut() {
        if touchpad_down {
            scrolling.velocity = 0.0;
            scrolling.is_user_swiping = true;
            scrolling.last_event = time.elapsed();
        }
        if has_scroll_event {
            // Native modifier-scroll events already include macOS momentum.
            // Add synthetic inertia only for raw multi-finger gestures.
            scrolling.velocity = if has_gesture_event {
                // Smoothen gesture velocity changes using EMA.
                0.3 * new_velocity + 0.7 * scrolling.velocity
            } else {
                0.0
            };
            scrolling.is_user_swiping = true;
            scrolling.last_event = time.elapsed();
        }
        if !scrolling.is_user_swiping {
            if scrolling.velocity.abs() > 0.001 {
                scrolling.velocity *= (-config.swipe_deceleration() * dt).exp();
            } else {
                scrolling.velocity = 0.0;
            }
        }
        velocity = scrolling.velocity;
    } else if let Ok(mut entity_commands) = commands.get_entity(*entity) {
        entity_commands.try_insert(Scrolling {
            velocity: new_velocity,
            is_user_swiping: true,
            last_event: time.elapsed(),
        });
    }

    let event_points = if has_scroll_event && horizontal_delta.abs() > f64::EPSILON {
        round_px(horizontal_delta * viewport_width * direction_modifier * swipe_sensitivity)
    } else {
        0
    };
    let inertia_points = round_px(velocity * dt * viewport_width * direction_modifier);
    let displacement = event_points.saturating_add(inertia_points);
    if displacement == 0 {
        return;
    }

    let target_x = strip_offset.x.saturating_add(displacement);
    set_strip_offset_clamped(
        ScrollTarget {
            entity: *entity,
            strip,
            mode: config.position_mode(),
            viewport,
            current: strip_offset.0,
        },
        Origin::new(target_x, strip_offset.y),
        &placement.windows,
        &placement.participants,
        &mut commands,
    );
}

#[instrument(level = Level::TRACE, skip_all)]
pub(super) fn swiping_timeout(
    strips: Populated<(Entity, &mut Scrolling), With<LayoutStrip>>,
    active_display: ActiveDisplay,
    time: Res<Time>,
    window_manager: Res<WindowManager>,
    mut commands: Commands,
) {
    const FINGER_LIFT_THRESHOLD: Duration = Duration::from_millis(50);
    const MIN_VELOCITY_PX: f64 = 5.0;
    let dt = time.delta_secs_f64();
    let viewport_width = f64::from(active_display.screen_area().width());

    for (entity, mut scroll) in strips {
        if time.elapsed().abs_diff(scroll.last_event) > FINGER_LIFT_THRESHOLD {
            scroll.is_user_swiping = false;

            if scroll.velocity.abs() * dt * viewport_width < MIN_VELOCITY_PX
                && let Ok(mut entity_commands) = commands.get_entity(entity)
            {
                entity_commands.try_remove::<Scrolling>();
            }
            if let Some(point) = window_manager.cursor_position() {
                commands.trigger(SendMessageTrigger(Event::MouseMoved {
                    point,
                    modifiers: Modifiers::empty(),
                }));
            }
        }
    }
}

#[instrument(level = Level::TRACE, skip_all)]
pub(super) fn column_scrolling_timeout(
    strips: Populated<(Entity, &mut ColumnScrolling, &LayoutStrip)>,
    placement: LayoutPlacement,
    focus: Res<FocusCoordinator>,
    config: Res<Config>,
    time: Res<Time>,
    mut commands: Commands,
) {
    const COLUMN_GESTURE_HOLD: Duration = Duration::from_millis(250);
    for (entity, scrolling, strip) in strips {
        if time.elapsed().abs_diff(scrolling.last_event) <= COLUMN_GESTURE_HOLD {
            continue;
        }
        if let Ok(mut entity_commands) = commands.get_entity(entity) {
            entity_commands.try_remove::<ColumnScrolling>();
        }
        // Focus inheritance during the gesture can have changed the focused
        // item while reveal was suppressed. Prefer an in-flight inherited
        // request over an older confirmed marker, so a slow native activation
        // cannot make timeout pull the old item back into view.
        let snapshot = focus.snapshot();
        let focused = snapshot
            .requested_entity()
            .filter(|focused| strip.contains(*focused))
            .or_else(|| {
                snapshot
                    .confirmed_entity()
                    .filter(|focused| strip.contains(*focused))
            })
            .or_else(|| {
                placement
                    .windows
                    .focused()
                    .map(|(_, focused)| focused)
                    .filter(|focused| strip.contains(*focused))
            });
        if let Some(focused) = focused
            && let Some(viewport_height) = strip.height_viewport()
        {
            scroll_column_into_view(
                entity,
                strip,
                focused,
                viewport_height,
                config.position_mode(),
                &|candidate| placement.height_eligible(candidate),
                &mut commands,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{MainOptions, WindowParams};
    use crate::ecs::{Bounds, DesiredWindowFrame, FocusedMarker};
    use crate::tests::{TEST_DISPLAY_HEIGHT, TEST_WORKSPACE_ID, TestHarness, find_window_entity};
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::math::IVec2;
    use bevy::prelude::Query;

    /// Reads the placement's column widths and the frame each window reports.
    fn widths(
        windows: Windows,
        participants: LayoutParticipants,
        strips: Query<&LayoutStrip>,
        viewport_height: i32,
    ) -> (Vec<i32>, Vec<i32>) {
        let mut slots = Vec::new();
        let mut frames = Vec::new();
        for strip in &strips {
            let (columns, _) = column_slots(strip, &windows, None, &participants, viewport_height);
            slots.extend(columns.iter().map(|column| column.width));
            for entity in strip.all_windows() {
                frames.push(
                    windows
                        .target_frame(entity)
                        .map_or(0, |frame| frame.width()),
                );
            }
        }
        (slots, frames)
    }

    /// A column is measured by its **slot** width, padding included, not by the
    /// frame its window currently reports.
    ///
    /// The two agree while a window sits at its rendered target, so padding
    /// alone cannot tell them apart here. The divergence is a window whose
    /// reported frame is its own (padding-shrunk) frame while the slot is the
    /// padded one; the strip is then several points short and the focused
    /// window can sit off screen. Withdrawing the desired frame is the fallback
    /// that reports the window frame.
    #[test]
    fn a_column_is_measured_by_its_slot_not_by_the_window_frame() {
        let mut params = WindowParams::new(".*", None);
        params.horizontal_padding = Some(4);
        let config: crate::config::Config = (MainOptions::default(), vec![params]).into();
        let mut harness = TestHarness::new().with_config(config).with_windows(2);
        harness.pump_frames(20);

        let strip = {
            let world = harness.world();
            world
                .query::<&LayoutStrip>()
                .iter(world)
                .find(|strip| strip.id() == TEST_WORKSPACE_ID)
                .expect("the Space's strip")
                .clone()
        };
        let slots = (0..strip.len())
            .map(|index| strip.effective_column_width(index).unwrap().slot)
            .collect::<Vec<_>>();
        assert_eq!(slots, vec![408, 408], "2 x 4 points of padding on 400");
        let reported = slots.iter().map(|slot| slot - 8).collect::<Vec<_>>();

        // Put every window at the frame it reports: no desired target, and a
        // bounds narrower than its slot by the padding.
        for (index, reported) in reported.iter().enumerate() {
            let id = crate::platform::WinID::try_from(index).expect("window id");
            let entity = find_window_entity(id, harness.world());
            let mut world = harness.world().entity_mut(entity);
            world.remove::<DesiredWindowFrame>();
            let mut bounds = world.get_mut::<Bounds>().expect("window bounds");
            bounds.bypass_change_detection().0.x = *reported;
        }

        let (measured, frames) = harness
            .world()
            .run_system_once(
                |windows: Windows,
                 participants: LayoutParticipants,
                 strips: Query<&LayoutStrip>| {
                    widths(windows, participants, strips, TEST_DISPLAY_HEIGHT)
                },
            )
            .expect("placement widths");
        assert_eq!(
            frames, reported,
            "precondition: the window frames are narrower"
        );
        assert_eq!(
            measured, slots,
            "the placement must measure each column by its slot width"
        );
    }

    /// A `visible` reveal of a column slot that cannot fit the viewport keeps an
    /// offset that already presses one of its edges against the viewport: both
    /// are as visible as that column can be, so a second pass finds the strip
    /// where the first put it instead of writing a second target.
    #[test]
    fn a_visible_reveal_keeps_an_oversized_column_edge_flush() {
        let columns = [ColumnSlot::new(0, 1600)];
        let viewport = IRect::new(0, 20, 1024, 768);
        let right_flush = 1024 - 1600;
        let left_flush = 0;
        assert_eq!(
            settled_visible_offset(&columns, 0, viewport, right_flush),
            Some(right_flush)
        );
        assert_eq!(
            settled_visible_offset(&columns, 0, viewport, left_flush),
            Some(left_flush)
        );
        // From an offset that presses neither edge, the mode's own answer stands.
        assert_eq!(
            settled_visible_offset(&columns, 0, viewport, -100),
            Some(left_flush)
        );
    }

    /// A column that fits keeps the mode's own shortfall answer, which is already
    /// stable once the column is fully visible.
    #[test]
    fn a_visible_reveal_of_a_fitting_column_closes_the_shortfall_once() {
        let columns = [ColumnSlot::new(0, 400), ColumnSlot::new(400, 400)];
        let viewport = IRect::new(0, 20, 1024, 768);
        let closed = settled_visible_offset(&columns, 1, viewport, 400);
        assert_eq!(closed, Some(224));
        assert_eq!(settled_visible_offset(&columns, 1, viewport, 224), closed);
    }

    /// With nothing focused there is no window to reveal, so the command is
    /// refused with the shared `no_focused_window` code rather than guessing.
    #[test]
    fn reveal_refuses_a_missing_focus() {
        let mut harness = TestHarness::new().with_windows(1).without_focused_window();
        harness.pump_frames(20);
        let outcome = harness
            .world()
            .run_system_once_with(reveal_focused_window, None::<PositionMode>)
            .expect("the system runs");
        let error = outcome.expect_err("a missing focus must be refused");
        assert_eq!(error.admission_code(), "no_focused_window");
    }

    /// A floating window is a member of no strip, so there is nothing to scroll:
    /// the command succeeds having moved the strip nothing.
    #[test]
    fn reveal_ignores_a_floating_focus() {
        let mut harness = TestHarness::new().with_windows(2);
        harness.pump_frames(20);
        let focused = find_window_entity(0, harness.world());
        harness
            .world()
            .entity_mut(focused)
            .insert(crate::ecs::Floating);
        harness.pump_frames(20);

        let strip = {
            let world = harness.world();
            assert!(
                world.get::<crate::ecs::FocusedMarker>(focused).is_some(),
                "precondition: the floating window kept focus"
            );
            let strip = world
                .query_filtered::<Entity, With<LayoutStrip>>()
                .single(world)
                .expect("the Space's strip");
            assert!(
                !world
                    .get::<LayoutStrip>(strip)
                    .expect("strip")
                    .contains(focused),
                "precondition: a floating window leaves its strip"
            );
            strip
        };
        let before = harness.world().get::<StripOffset>(strip).expect("offset").0;
        let outcome = harness
            .world()
            .run_system_once_with(reveal_focused_window, None::<PositionMode>)
            .expect("the system runs");
        assert!(outcome.is_ok(), "a floating focus has no strip to scroll");
        let after = harness.world().get::<StripOffset>(strip).expect("offset").0;
        assert_eq!(
            before, after,
            "the strip must not move for a floating focus"
        );
    }

    /// An explicit reveal is one transaction over both content surfaces. The
    /// focused item starts fully outside the column viewport while the strip is
    /// displaced horizontally; `Visible` brings both axes back with the smallest
    /// move and a second identical reveal writes nothing.
    #[test]
    fn reveal_brings_both_axes_into_view_and_is_idempotent() {
        let mut harness = TestHarness::new().with_windows(7);
        harness.pump_frames(15);
        let entities = (0..7)
            .map(|id| find_window_entity(id, harness.world()))
            .collect::<Vec<_>>();
        let strip_entity = {
            let world = harness.world();
            let mut strips = world.query::<(Entity, &mut LayoutStrip)>();
            let (entity, mut strip) = strips
                .iter_mut(world)
                .find(|(_, strip)| strip.contains(entities[0]))
                .unwrap();
            for entity in &entities[1..=5] {
                strip.stack(*entity).unwrap();
            }
            entity
        };
        harness.pump_frames(20);

        harness.mock_state.focus_window(5);
        harness.pump_frames(20);
        harness
            .world()
            .get_mut::<LayoutStrip>(strip_entity)
            .unwrap()
            .set_scroll_offset_y(0, 0)
            .unwrap();
        let displaced = Origin::new(-crate::tests::TEST_DISPLAY_WIDTH, 0);
        harness
            .world()
            .entity_mut(strip_entity)
            .insert((crate::ecs::Position(displaced), StripOffset(displaced)));

        let reveal = |harness: &mut TestHarness| {
            harness
                .world()
                .run_system_once_with(reveal_focused_window, Some(PositionMode::Visible))
                .expect("the system runs")
                .expect("the focused tile is revealable");
        };
        reveal(&mut harness);

        let offset = harness.world().get::<StripOffset>(strip_entity).unwrap().0;
        assert_eq!(
            offset.x, 0,
            "Visible must put the first focused column at the viewport edge"
        );
        let vertical = harness
            .world()
            .get::<LayoutStrip>(strip_entity)
            .unwrap()
            .scroll_offset_y(0)
            .unwrap();
        assert!(
            vertical > 0,
            "the final stacked item must be brought into the column viewport"
        );

        reveal(&mut harness);
        let repeated = harness.world().get::<StripOffset>(strip_entity).unwrap().0;
        assert_eq!(repeated, offset, "an already-visible strip must not move");
        assert_eq!(
            harness
                .world()
                .get::<LayoutStrip>(strip_entity)
                .unwrap()
                .scroll_offset_y(0),
            Some(vertical),
            "an already-visible item must not move its column"
        );
    }

    /// `Center` is the one position mode with a vertical analogue; the other
    /// modes intentionally collapse to minimal visibility on a column.
    #[test]
    fn reveal_center_centers_the_focused_item_vertically() {
        let mut harness = TestHarness::new().with_windows(6);
        harness.pump_frames(15);
        let entities = (0..6)
            .map(|id| find_window_entity(id, harness.world()))
            .collect::<Vec<_>>();
        let strip_entity = {
            let world = harness.world();
            let mut strips = world.query::<(Entity, &mut LayoutStrip)>();
            let (entity, mut strip) = strips
                .iter_mut(world)
                .find(|(_, strip)| strip.contains(entities[0]))
                .unwrap();
            for entity in &entities[1..] {
                strip.stack(*entity).unwrap();
            }
            entity
        };
        harness.pump_frames(20);
        harness.mock_state.focus_window(3);
        harness.pump_frames(20);
        harness
            .world()
            .get_mut::<LayoutStrip>(strip_entity)
            .unwrap()
            .set_scroll_offset_y(0, 0)
            .unwrap();

        let expected = {
            let strip = harness.world().get::<LayoutStrip>(strip_entity).unwrap();
            strip
                .column_scroll_target(entities[3], strip.height_viewport(), &|_| true, true)
                .unwrap()
                .expect("center must move the selected item")
        };
        harness
            .world()
            .run_system_once_with(reveal_focused_window, Some(PositionMode::Center))
            .expect("the system runs")
            .expect("the focused tile is revealable");
        assert_eq!(
            harness
                .world()
                .get::<LayoutStrip>(strip_entity)
                .unwrap()
                .scroll_offset_y(0),
            Some(expected)
        );
    }

    #[test]
    fn horizontal_and_vertical_wheel_inputs_do_not_cross_axes() {
        let mut harness = TestHarness::new().with_windows(4);
        harness.pump_frames(15);
        let entities = (0..4)
            .map(|id| find_window_entity(id, harness.world()))
            .collect::<Vec<_>>();
        for entity in &entities[1..] {
            let world = harness.world();
            let mut strips = world.query::<&mut LayoutStrip>();
            strips
                .iter_mut(world)
                .find(|strip| strip.contains(entities[0]))
                .unwrap()
                .stack(*entity)
                .unwrap();
        }
        harness.pump_frames(20);

        let frame = harness.mock_state.actual_window_frame(0).unwrap();
        harness.mock_state.set_cursor_position(frame.center());
        let strip_entity = {
            let world = harness.world();
            world
                .query::<(Entity, &LayoutStrip)>()
                .iter(world)
                .find(|(_, strip)| strip.contains(entities[0]))
                .unwrap()
                .0
        };
        let x_before = harness
            .world()
            .get::<StripOffset>(strip_entity)
            .unwrap()
            .0
            .x;
        harness.world().write_message(InputEvent(Event::Scroll {
            delta: -5.0,
            axis: crate::events::ScrollAxis::Vertical,
            route: crate::events::ScrollRoute::Auto,
        }));
        harness.pump_frames(2);

        let offset = harness
            .world()
            .get::<LayoutStrip>(strip_entity)
            .unwrap()
            .scroll_offset_y(0)
            .unwrap();
        assert!(offset > 0, "vertical overflow must consume the wheel event");
        assert_eq!(
            harness
                .world()
                .get::<StripOffset>(strip_entity)
                .unwrap()
                .0
                .x,
            x_before,
            "a consumed vertical gesture must not move the horizontal strip"
        );

        let y_before_horizontal = offset;
        harness.world().write_message(InputEvent(Event::Scroll {
            delta: 5.0,
            axis: crate::events::ScrollAxis::Horizontal,
            route: crate::events::ScrollRoute::Auto,
        }));
        harness.pump_frames(1);
        assert_eq!(
            harness
                .world()
                .get::<LayoutStrip>(strip_entity)
                .unwrap()
                .scroll_offset_y(0),
            Some(y_before_horizontal),
            "horizontal strip input must not move the manual column offset"
        );
    }

    #[test]
    fn vertical_wheel_over_chrome_is_consumed_without_moving_the_strip() {
        let mut harness = TestHarness::new().with_windows(2);
        harness.pump_frames(15);
        let frame = harness.mock_state.actual_window_frame(0).unwrap();
        let point = frame.center();
        harness.mock_state.set_cursor_position(point);
        harness
            .mock_state
            .set_spool_chrome_hit_region(IRect::from_center_size(point, IVec2::splat(16)));
        let strip_entity = {
            let world = harness.world();
            world
                .query::<(Entity, &LayoutStrip)>()
                .single(world)
                .expect("the fixture strip")
                .0
        };
        let before = harness
            .world()
            .get::<StripOffset>(strip_entity)
            .expect("the fixture offset")
            .0;

        harness.world().write_message(InputEvent(Event::Scroll {
            delta: -10.0,
            axis: crate::events::ScrollAxis::Vertical,
            route: crate::events::ScrollRoute::Auto,
        }));
        harness.pump_frames(3);

        assert_eq!(
            harness
                .world()
                .get::<StripOffset>(strip_entity)
                .expect("the fixture offset")
                .0,
            before,
            "chrome owns its vertical wheel event, so the outer strip must not move"
        );
        assert!(
            harness
                .world()
                .get::<ColumnScrolling>(strip_entity)
                .is_none(),
            "chrome must not acquire column-scroll ownership"
        );
    }

    #[test]
    fn vertical_wheel_over_a_foreign_non_overflowing_column_still_moves_the_strip() {
        let mut harness = TestHarness::new().with_windows(4);
        harness.pump_frames(15);
        let strip_entity = {
            let world = harness.world();
            world
                .query::<(Entity, &LayoutStrip)>()
                .single(world)
                .expect("the fixture strip")
                .0
        };
        let frame = harness.mock_state.actual_window_frame(0).unwrap();
        harness.mock_state.set_cursor_position(frame.center());
        let before = harness
            .world()
            .get::<StripOffset>(strip_entity)
            .expect("the fixture offset")
            .0;

        harness.world().write_message(InputEvent(Event::Scroll {
            delta: -10.0,
            axis: crate::events::ScrollAxis::Vertical,
            route: crate::events::ScrollRoute::Auto,
        }));
        harness.pump_frames(3);

        assert_ne!(
            harness
                .world()
                .get::<StripOffset>(strip_entity)
                .expect("the fixture offset")
                .0,
            before,
            "a foreign column without vertical overflow keeps the existing horizontal fallback"
        );
    }

    #[test]
    fn vertical_wheel_without_a_target_is_not_consumed_by_the_strip() {
        let mut harness = TestHarness::new().with_windows(2);
        harness.pump_frames(15);
        let frame = harness.mock_state.actual_window_frame(0).unwrap();
        let point = frame.center();
        harness.mock_state.set_cursor_position(point);
        harness
            .mock_state
            .set_no_target_hit_region(IRect::from_center_size(point, IVec2::splat(16)));
        let strip_entity = {
            let world = harness.world();
            world
                .query::<(Entity, &LayoutStrip)>()
                .single(world)
                .expect("the fixture strip")
                .0
        };
        let before = harness
            .world()
            .get::<StripOffset>(strip_entity)
            .expect("the fixture offset")
            .0;

        harness.world().write_message(InputEvent(Event::Scroll {
            delta: -10.0,
            axis: crate::events::ScrollAxis::Vertical,
            route: crate::events::ScrollRoute::Auto,
        }));
        harness.pump_frames(3);

        assert_eq!(
            harness
                .world()
                .get::<StripOffset>(strip_entity)
                .expect("the fixture offset")
                .0,
            before,
            "a wheel with no target must neither move the strip nor invent a target"
        );
    }

    #[test]
    fn chrome_and_missing_targets_have_distinct_scroll_ownership() {
        assert_eq!(
            ColumnScrollOutcome::ConsumedByChrome,
            ColumnScrollOutcome::ConsumedByChrome
        );
        assert_ne!(
            ColumnScrollOutcome::ConsumedByChrome,
            ColumnScrollOutcome::NoTarget
        );
        assert_ne!(
            ColumnScrollOutcome::NoTarget,
            ColumnScrollOutcome::ForeignWindow(ColumnScroll::default())
        );
    }

    #[test]
    fn vertical_scroll_inherits_focus_and_timeout_reveals_it() {
        let config: Config = (
            MainOptions {
                position_mode: Some(PositionMode::Center),
                ..Default::default()
            },
            vec![],
        )
            .into();
        let mut harness = TestHarness::new().with_config(config).with_windows(6);
        harness.pump_frames(15);
        let entities = (0..6)
            .map(|id| find_window_entity(id, harness.world()))
            .collect::<Vec<_>>();
        for entity in &entities[1..] {
            let world = harness.world();
            let mut strips = world.query::<&mut LayoutStrip>();
            strips
                .iter_mut(world)
                .find(|strip| strip.contains(entities[0]))
                .unwrap()
                .stack(*entity)
                .unwrap();
        }
        harness.pump_frames(20);
        harness.mock_state.take_focus_requests();

        let frame = harness.mock_state.actual_window_frame(0).unwrap();
        harness.mock_state.set_cursor_position(frame.center());
        harness.world().write_message(InputEvent(Event::Scroll {
            delta: -100.0,
            axis: crate::events::ScrollAxis::Vertical,
            route: crate::events::ScrollRoute::Auto,
        }));
        harness.pump_frames(4);

        let focus_requests = harness.mock_state.take_focus_requests();
        assert!(
            focus_requests.contains(&2),
            "scrolling down past item 0 must focus the nearest visible item, got {focus_requests:?}"
        );
        let strip = harness
            .world()
            .query::<&LayoutStrip>()
            .single(harness.world())
            .unwrap();
        let viewport = strip.height_viewport().unwrap();
        let projection = strip.effective_stack_heights(0, Some(viewport)).unwrap();
        let max_scroll = projection.content_height - viewport;
        let target_index = strip
            .columns()
            .next()
            .unwrap()
            .position_of(entities[2])
            .unwrap();
        let item_top = projection
            .iter()
            .take(target_index)
            .map(|height| height.slot)
            .sum::<i32>();
        let item_height = projection[target_index].slot;
        let expected = (item_top - (viewport - item_height) / 2).clamp(0, max_scroll);
        assert_eq!(
            strip.scroll_offset_y(0),
            Some(expected),
            "timeout must reveal the inherited focus rather than reclaim the old maximum offset"
        );
    }

    #[test]
    fn vertical_scroll_back_moves_focus_to_the_next_visible_item_above() {
        let mut harness = TestHarness::new().with_windows(6);
        harness.pump_frames(15);
        let entities = (0..6)
            .map(|id| find_window_entity(id, harness.world()))
            .collect::<Vec<_>>();
        let strip_entity = {
            let world = harness.world();
            let mut strips = world.query::<(Entity, &mut LayoutStrip)>();
            let (entity, mut strip) = strips
                .iter_mut(world)
                .find(|(_, strip)| strip.contains(entities[0]))
                .unwrap();
            for entity in &entities[1..] {
                strip.stack(*entity).unwrap();
            }
            entity
        };
        harness.pump_frames(20);
        let max_scroll = {
            let strip = harness.world().get::<LayoutStrip>(strip_entity).unwrap();
            let viewport = strip.height_viewport().unwrap();
            strip
                .effective_stack_heights(0, Some(viewport))
                .unwrap()
                .content_height
                - viewport
        };
        harness
            .world()
            .get_mut::<LayoutStrip>(strip_entity)
            .unwrap()
            .set_scroll_offset_y(0, max_scroll)
            .unwrap();
        harness.mock_state.focus_window(5);
        harness.pump_frames(20);
        harness.mock_state.take_focus_requests();

        let frame = harness.mock_state.actual_window_frame(5).unwrap();
        harness.mock_state.set_cursor_position(frame.center());
        harness.world().write_message(InputEvent(Event::Scroll {
            delta: 100.0,
            axis: crate::events::ScrollAxis::Vertical,
            route: crate::events::ScrollRoute::Auto,
        }));
        harness.pump_frames(4);

        let focus_requests = harness.mock_state.take_focus_requests();
        assert!(
            focus_requests.contains(&3),
            "scrolling up past item 5 must focus the nearest visible item, got {focus_requests:?}"
        );
    }
    fn stacked_floor_harness(count: i32) -> (TestHarness, Vec<Entity>, Entity) {
        let floor = crate::manager::WindowSizeRange {
            min: crate::manager::Size::new(300, 700),
            max: crate::manager::Size::new(i32::MAX, i32::MAX),
        };
        let mut harness = TestHarness::new();
        for id in 0..count {
            harness = harness.with_window(id, |window| {
                window.native_size_range =
                    Some(crate::manager::WindowSizeRangeObservation::Bounded(floor));
            });
        }
        harness = harness.with_focused_window(0);
        harness.pump_frames(20);
        let entities = (0..count)
            .map(|id| find_window_entity(id, harness.world()))
            .collect::<Vec<_>>();
        let strip_entity = {
            let world = harness.world();
            let mut strips = world.query::<(Entity, &mut LayoutStrip)>();
            let (entity, mut strip) = strips
                .iter_mut(world)
                .find(|(_, strip)| strip.contains(entities[0]))
                .expect("the stacked column's strip");
            for entity in &entities[1..] {
                strip.stack(*entity).expect("stack the next item");
            }
            entity
        };
        harness.pump_frames(30);
        (harness, entities, strip_entity)
    }

    #[test]
    fn column_timeout_reveals_inherited_focus_not_the_item_scrolled_away() {
        let (mut harness, entities, strip_entity) = stacked_floor_harness(3);
        let first_frame = harness
            .mock_state
            .actual_window_frame(0)
            .expect("the initial focused frame");
        harness.mock_state.set_cursor_position(first_frame.center());
        harness.mock_state.take_focus_requests();

        harness.world().write_message(InputEvent(Event::Scroll {
            delta: -100.0,
            axis: crate::events::ScrollAxis::Vertical,
            route: crate::events::ScrollRoute::Auto,
        }));
        harness.pump_frames(2);
        assert!(
            harness.world().get::<FocusedMarker>(entities[1]).is_some(),
            "scrolling the first item fully out must inherit focus to the next visible item"
        );
        assert!(
            harness
                .world()
                .get::<ColumnScrolling>(strip_entity)
                .is_some(),
            "precondition: the gesture still owns the column"
        );

        // Force expiry without changing the current focus. The timeout must
        // reveal that inherited focus, not re-read the item that left view.
        harness
            .world()
            .entity_mut(strip_entity)
            .insert(ColumnScrolling {
                last_event: Duration::ZERO,
            });
        let expected = {
            let strip = harness.world().get::<LayoutStrip>(strip_entity).unwrap();
            strip
                .column_scroll_target(entities[1], strip.height_viewport(), &|_| true, false)
                .expect("the column target is derivable")
                .expect("the inherited item is partially visible but not fully exposed")
        };
        harness
            .world()
            .run_system_once(column_scrolling_timeout)
            .expect("the timeout system runs");

        assert!(
            harness
                .world()
                .get::<ColumnScrolling>(strip_entity)
                .is_none(),
            "the expired marker must be removed"
        );
        assert!(
            harness.world().get::<FocusedMarker>(entities[1]).is_some(),
            "timeout must preserve the inherited focus"
        );
        assert_eq!(
            harness
                .world()
                .get::<LayoutStrip>(strip_entity)
                .unwrap()
                .scroll_offset_y(0),
            Some(expected),
            "timeout reveal must use the inherited item's offset, not reset to the old item"
        );
        assert_ne!(
            expected, 0,
            "resetting to the first item would violate inherited-focus continuity"
        );
    }

    #[test]
    fn column_timeout_reveals_a_partially_visible_focus_without_inheritance() {
        let (mut harness, entities, strip_entity) = stacked_floor_harness(3);
        harness
            .world()
            .get_mut::<LayoutStrip>(strip_entity)
            .unwrap()
            .set_scroll_offset_y(0, 300)
            .unwrap();
        harness
            .world()
            .entity_mut(strip_entity)
            .insert(ColumnScrolling {
                last_event: Duration::ZERO,
            });
        let expected = {
            let strip = harness.world().get::<LayoutStrip>(strip_entity).unwrap();
            strip
                .column_scroll_target(entities[0], strip.height_viewport(), &|_| true, false)
                .expect("the column target is derivable")
                .expect("the partially visible item must be fully revealed")
        };

        harness
            .world()
            .run_system_once(column_scrolling_timeout)
            .expect("the timeout system runs");

        assert!(
            harness.world().get::<FocusedMarker>(entities[0]).is_some(),
            "a partially visible item keeps focus through timeout"
        );
        assert_eq!(
            harness
                .world()
                .get::<LayoutStrip>(strip_entity)
                .unwrap()
                .scroll_offset_y(0),
            Some(expected),
            "timeout must finish exposing the partially visible focused item"
        );
        assert_eq!(expected, 0, "the smallest visible offset exposes item zero");
    }

    #[test]
    fn column_timeout_reveals_the_latest_requested_focus() {
        let (mut harness, entities, strip_entity) = stacked_floor_harness(3);
        harness
            .world()
            .get_mut::<LayoutStrip>(strip_entity)
            .unwrap()
            .set_scroll_offset_y(0, 0)
            .unwrap();
        harness
            .world()
            .entity_mut(strip_entity)
            .insert(ColumnScrolling {
                last_event: Duration::ZERO,
            });

        {
            let mut focus = harness.world().resource_mut::<FocusCoordinator>();
            focus.request(entities[1]);
            focus.request(entities[2]);
        }
        let expected = {
            let strip = harness.world().get::<LayoutStrip>(strip_entity).unwrap();
            strip
                .column_scroll_target(entities[2], strip.height_viewport(), &|_| true, false)
                .expect("the requested item's target is derivable")
                .expect("the requested item must be fully revealed")
        };

        harness
            .world()
            .run_system_once(column_scrolling_timeout)
            .expect("the timeout system runs");

        assert!(
            harness
                .world()
                .get::<ColumnScrolling>(strip_entity)
                .is_none(),
            "timeout must release the expired gesture"
        );
        assert!(
            harness.world().get::<FocusedMarker>(entities[0]).is_some(),
            "the request is in flight, so it must not forge a confirmed focus marker"
        );
        assert_eq!(
            harness
                .world()
                .get::<LayoutStrip>(strip_entity)
                .unwrap()
                .scroll_offset_y(0),
            Some(expected),
            "timeout must reveal the newest request rather than the older confirmed marker"
        );
    }
}
