use bevy::{
    ecs::{
        entity::Entity,
        hierarchy::ChildOf,
        query::{Has, Or, With, Without},
        system::{Commands, NonSend, Query, Res, Single, SystemParam},
    },
    math::IRect,
};
use tracing::warn;

use super::ActiveDisplayMarker;
use crate::{
    config::Config,
    ecs::{
        ActiveWorkspaceMarker, Bounds, ColumnScrolling, DesiredWindowFrame, DockPosition,
        FlashMessage, Floating, FocusedMarker, FullWidthMarker, Initializing, LayoutPosition,
        NativeFullscreen, NativeWindowSizeRange, ObservedWindowFrame, Position,
        PresentedWindowFrame, RepositionMarker, ResizeMarker, RetilePending, Scrolling, Tiling,
        WindowFrameMotion, WindowVisibility,
        layout::LayoutStrip,
        participation::{Participation, ParticipationFacts, SizeEvidence},
        reconcile::WindowUnavailable,
    },
    manager::{Display, Origin, Window},
    platform::{WinID, WindowIncarnation},
};

/// A Bevy `SystemParam` that answers the one startup question a system needs
/// besides its own config: whether Spool is still gathering its initial state.
///
/// It is deliberately small. The two focused-window flags that used to live here
/// were one fact — "the pointer produced this focus change" — with two names and
/// two lifetimes; that fact is now the `FocusRequestSource` the focus request
/// carries ([ADR 0039](../../docs/adr/0039-one-focus-source.md)).
#[derive(SystemParam)]
pub struct GlobalState<'w> {
    initializing: Option<Res<'w, Initializing>>,
}

impl GlobalState<'_> {
    pub fn initializing(&self) -> bool {
        self.initializing.is_some()
    }
}

/// A Bevy `SystemParam` that provides immutable access to the currently active `Display`.
/// It ensures that only one display is marked as active at any given time.
#[derive(SystemParam)]
pub struct ActiveDisplay<'w, 's> {
    strip: Single<'w, 's, (&'static LayoutStrip, Entity), With<ActiveWorkspaceMarker>>,
    /// The single active `Display` component, marked with `ActiveDisplayMarker`.
    display: Single<
        'w,
        's,
        (&'static Display, Entity, Option<&'static DockPosition>),
        With<ActiveDisplayMarker>,
    >,
}

impl ActiveDisplay<'_, '_> {
    /// Returns an immutable reference to the active `Display`.
    pub fn display(&self) -> &Display {
        self.display.0
    }

    pub fn active_strip(&self) -> &LayoutStrip {
        self.strip.0
    }

    pub fn active_strip_entity(&self) -> Entity {
        self.strip.1
    }

    /// Returns the `IRect` representing the full area of the active display.
    pub fn screen_area(&self) -> IRect {
        self.display.0.screen_area()
    }

    pub fn dock(&self) -> Option<&DockPosition> {
        self.display.2
    }

    /// Returns the `IRect` representing the usable viewport of the active
    /// display: its area below the menu bar, inset by edge padding and the Dock.
    pub fn viewport(&self, config: &Config) -> IRect {
        self.display().viewport(self.dock(), config)
    }
}

/// Work that needs prompt ticks; used by the event pump to bound its sleep.
#[derive(SystemParam)]
pub struct FrameActivity<'w, 's> {
    initializing: Option<Res<'w, Initializing>>,
    repositioning: Query<'w, 's, (), With<RepositionMarker>>,
    resizing: Query<'w, 's, (), With<ResizeMarker>>,
    window_motion: Query<'w, 's, (), With<WindowFrameMotion>>,
    scrolling: Query<'w, 's, (), With<Scrolling>>,
    column_scrolling: Query<'w, 's, (), With<ColumnScrolling>>,
    flash_messages: Query<'w, 's, (), With<FlashMessage>>,
    bar_manager: Option<NonSend<'w, crate::bar::BarManager>>,
}

impl FrameActivity<'_, '_> {
    /// Startup retains `Initializing` until incremental discovery settles. Its
    /// cursor must progress even when no window is animating and no event arrives.
    pub fn mid_frame(&self) -> bool {
        self.initializing.is_some()
            || !self.repositioning.is_empty()
            || !self.resizing.is_empty()
            || !self.window_motion.is_empty()
            || !self.scrolling.is_empty()
            || !self.column_scrolling.is_empty()
            || !self.flash_messages.is_empty()
            || self
                .bar_manager
                .as_ref()
                .is_some_and(|manager| manager.is_animating())
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::SystemState;
    use bevy::prelude::World;
    use std::time::Duration;

    use super::{ColumnScrolling, FrameActivity};

    #[test]
    fn active_column_gesture_keeps_the_frame_pump_active() {
        let mut world = World::new();
        let strip = world
            .spawn(ColumnScrolling {
                last_event: Duration::ZERO,
            })
            .id();
        let mut activity = SystemState::<FrameActivity>::new(&mut world);

        assert!(
            activity.get(&world).unwrap().mid_frame(),
            "a live column gesture must keep timeout processing on schedule"
        );

        world.despawn(strip);
        assert!(
            !activity.get(&world).unwrap().mid_frame(),
            "ending the gesture must not force continuous frame activity"
        );
    }
}

/// Bundles the window queries, config, and a command buffer that most
/// window-handling systems need. Only add this to a system that already used
/// all three: granting extra world access can cause a query-conflict panic.
#[derive(SystemParam)]
pub struct WindowCtx<'w, 's> {
    pub windows: Windows<'w, 's>,
    pub config: Res<'w, Config>,
    pub commands: Commands<'w, 's>,
    pub follows: Res<'w, super::native_space::NativeSpaceTransactions>,
}

/// A window's layout inputs, declarative frame projections, width ratio, and
/// any command requests not yet consumed by the frame pipeline.
type WindowPlacements<'w, 's> = Query<
    'w,
    's,
    (
        &'static LayoutPosition,
        &'static Position,
        &'static Bounds,
        Option<&'static ObservedWindowFrame>,
        Option<&'static PresentedWindowFrame>,
        Option<&'static DesiredWindowFrame>,
        Option<&'static RepositionMarker>,
        Option<&'static ResizeMarker>,
    ),
    With<Window>,
>;

type AvailableWindows<'w, 's> = Query<
    'w,
    's,
    (
        &'static Window,
        Entity,
        &'static ChildOf,
        Has<Floating>,
        Option<&'static WindowVisibility>,
    ),
    Without<WindowUnavailable>,
>;

type AllWindows<'w, 's> = Query<
    'w,
    's,
    (
        &'static Window,
        Entity,
        &'static ChildOf,
        Has<Floating>,
        Option<&'static WindowVisibility>,
    ),
>;

type FocusedWindows<'w, 's> =
    Query<'w, 's, (&'static Window, Entity), (With<FocusedMarker>, Without<WindowUnavailable>)>;

/// The one window macOS confirms as focused, excluding a window whose native
/// surface is unavailable — the same read as [`Windows::focused`], for systems
/// that already hold a `&'static mut Window` (and so cannot also carry the full
/// `Windows` query).
///
/// Only use this where composing `Windows` is impossible. A system that holds
/// `Windows` must read `windows.focused()` instead; never use this parameter to
/// take a member set. Its filter is kept byte-for-byte equal to `FocusedWindows`
/// above; a drift between the two silently splits the focus read.
#[derive(SystemParam)]
pub(crate) struct ConfirmedFocus<'w, 's> {
    focus: Query<'w, 's, Entity, (With<FocusedMarker>, Without<WindowUnavailable>)>,
}

impl ConfirmedFocus<'_, '_> {
    /// The confirmed, available focus, or `None` — `single()` semantics, so two
    /// holders read as no focus just as `Windows::focused()` does.
    pub(crate) fn focused(&self) -> Option<Entity> {
        self.focus.single().ok()
    }
}

type ReassignedWindows<'w, 's> = Query<
    'w,
    's,
    (),
    Or<(
        With<super::native_space::NativeMoveOwner>,
        With<super::workspace::WindowSpaceReassignmentPending>,
    )>,
>;

#[derive(SystemParam)]
pub struct Windows<'w, 's> {
    all: AllWindows<'w, 's>,
    available: AvailableWindows<'w, 's>,
    focus: FocusedWindows<'w, 's>,
    previous_size:
        Query<'w, 's, (&'static Window, Entity, &'static FullWidthMarker), With<FullWidthMarker>>,
    positions: WindowPlacements<'w, 's>,
    reassigned: ReassignedWindows<'w, 's>,
    parked: Query<'w, 's, (), With<super::tiled_visibility::ParkedTile>>,
    native_fullscreen: Query<'w, 's, (), With<NativeFullscreen>>,
    tiling: Query<'w, 's, &'static Tiling>,
    size_range: Query<'w, 's, &'static NativeWindowSizeRange>,
    retile_pending: Query<'w, 's, (), With<RetilePending>>,
    defaults_pending: Query<'w, 's, (), With<super::WindowDefaultsPending>>,
}

/// One tracked window's participation, as [`Windows::participation`] reads it.
///
/// Every accessor is a definition over [`Participation`]: this type never
/// combines facts itself, so the retired `!floating` / `visibility.is_none() &&
/// !parked` answers live in exactly one place.
#[derive(Clone, Copy, Debug)]
pub struct TrackedWindowState<'a> {
    participation: Participation<'a>,
}

impl<'a> TrackedWindowState<'a> {
    pub fn is_floating(self) -> bool {
        self.participation.is_floating()
    }

    pub fn is_tiled(self) -> bool {
        self.participation.is_tiled()
    }

    pub fn is_visible(self) -> bool {
        self.participation.is_visible()
    }

    pub fn visibility(self) -> Option<&'a WindowVisibility> {
        self.participation.visibility()
    }
}

impl Windows<'_, '_> {
    /// Whether the retained native answer and current bounds are stable enough
    /// to create a first column. A confirmed tiled window can keep its column
    /// when a later read is unknown; this question is therefore only a
    /// first-entry gate. `Undeclared` additionally requires a current positive
    /// frame because that frame is the only size its column may pin (ADR 0032).
    pub(crate) fn has_first_entry_size_evidence(&self, entity: Entity) -> bool {
        let Ok(range) = self.size_range.get(entity) else {
            return false;
        };
        range.confirms_layout_entry(self.input_frame(entity).map(|frame| frame.size()))
    }

    /// Navigation is a projection of retained layout, not raw membership.
    /// Removing ineligible members from a copy preserves stacks and tab order.
    ///
    /// A window still in its first defaults transaction has no confirmed size
    /// evidence yet, so it must not become a navigable pseudo-column even if a
    /// structural writer left it in the strip. Removing the member also removes
    /// an emptied column, so navigation never keeps a positional hole.
    pub(crate) fn navigable_strip(&self, strip: &LayoutStrip) -> LayoutStrip {
        let mut projected = strip.clone();
        for entity in strip.all_windows() {
            let navigable = self.get_tracked(entity).is_some_and(|(_, _, state)| {
                let unresolved_first_entry = !self.has_first_entry_size_evidence(entity)
                    && (self.defaults_pending.contains(entity)
                        || self.retile_pending.contains(entity));
                state.is_tiled() && state.is_visible() && !unresolved_first_entry
            });
            if !navigable {
                projected.remove(entity);
            }
        }
        projected
    }

    /// Retained source membership is not permission to mutate a layout while
    /// native reassignment owns its geometry and captured column structure.
    /// State-domain admission and the Lua layout operations share this gate.
    pub(crate) fn layout_transition_pending(&self, entity: Entity) -> bool {
        self.reassigned.contains(entity)
    }

    pub(crate) fn layout_is_writable(&self, entity: Entity) -> bool {
        self.available.contains(entity) && !self.reassigned.contains(entity)
    }

    pub(crate) fn layout_column_is_writable(&self, strip: &LayoutStrip, entity: Entity) -> bool {
        strip
            .index_of(entity)
            .and_then(|index| strip.get(index))
            .is_ok_and(|column| {
                column
                    .window_iter()
                    .all(|member| self.layout_is_writable(member))
            })
    }

    /// What this tracked window is participating in right now — the one read.
    ///
    /// Answers for every window Spool tracks, available or not: availability is
    /// one of the facts ([`Participation::is_tabs_participant`] and
    /// [`Participation::class`] report it), not a precondition. Callers that must
    /// not see an unavailable window — every current caller — read
    /// [`Self::get_tracked`], which keeps that filter.
    pub(crate) fn participation(&self, entity: Entity) -> Option<Participation<'_>> {
        let (_, _, _, floating, visibility) = self.all.get(entity).ok()?;
        Some(Participation::from_facts(ParticipationFacts {
            floating,
            tiling: self.tiling.get(entity).ok(),
            visibility,
            parked: self.parked.contains(entity),
            native_fullscreen: self.native_fullscreen.contains(entity),
            unavailable: !self.available.contains(entity),
            size_evidence: SizeEvidence::read(self.size_range.get(entity).ok()),
            retile_pending: self.retile_pending.contains(entity),
        }))
    }

    pub fn get_tracked(&self, entity: Entity) -> Option<(&Window, Entity, TrackedWindowState<'_>)> {
        let (window, entity, _, _, _) = self
            .available
            .get(entity)
            .inspect_err(|error| {
                if self.all.get(entity).is_err() {
                    warn!("unable to find window: {error}");
                }
            })
            .ok()?;
        Some((
            window,
            entity,
            TrackedWindowState {
                participation: self.participation(entity)?,
            },
        ))
    }

    /// Native outer-frame bounds in padded slot coordinates for a floating
    /// window. Only a bounded declaration supplies limits; unknown, undeclared,
    /// and explicitly unbounded records leave the caller's viewport bound.
    pub(crate) fn floating_size_limits(&self, entity: Entity) -> Option<(i32, i32, i32, i32)> {
        let NativeWindowSizeRange::Known(range) = *self.size_range.get(entity).ok()? else {
            return None;
        };
        let padding = self.get(entity)?.padding();
        let horizontal = padding.horizontal.checked_mul(2)?;
        let vertical = padding.vertical.checked_mul(2)?;
        Some((
            range.min.x.checked_add(horizontal)?.max(1),
            range.max.x.checked_add(horizontal)?,
            range.min.y.checked_add(vertical)?.max(1),
            range.max.y.checked_add(vertical)?,
        ))
    }

    pub(crate) fn is_native_fullscreen(&self, entity: Entity) -> bool {
        self.native_fullscreen.contains(entity)
    }

    pub(crate) fn get_any(&self, entity: Entity) -> Option<&Window> {
        self.all.get(entity).ok().map(|(window, _, _, _, _)| window)
    }

    pub(crate) fn iter_any(&self) -> impl Iterator<Item = (&Window, Entity)> {
        self.all
            .iter()
            .map(|(window, entity, _, _, _)| (window, entity))
    }

    pub fn get(&self, entity: Entity) -> Option<&Window> {
        self.available
            .get(entity)
            .ok()
            .map(|(window, _, _, _, _)| window)
    }

    pub fn find(&self, window_id: WinID) -> Option<(&Window, Entity)> {
        self.available
            .into_iter()
            .find(|(window, _, _, _, _)| window.id() == window_id)
            .map(|(window, entity, _, _, _)| (window, entity))
    }

    /// Identity lookup only: the returned window may be unavailable for AX operations.
    pub(crate) fn find_any(&self, window_id: WinID) -> Option<(&Window, Entity)> {
        self.all
            .iter()
            .find(|(window, _, _, _, _)| window.id() == window_id)
            .map(|(window, entity, _, _, _)| (window, entity))
    }

    pub fn find_incarnation(
        &self,
        window_id: WinID,
        incarnation: WindowIncarnation,
    ) -> Option<(&Window, Entity)> {
        self.available
            .iter()
            .find(|(window, _, _, _, _)| {
                window.id() == window_id && window.incarnation() == incarnation
            })
            .map(|(window, entity, _, _, _)| (window, entity))
    }

    pub fn get_parent(&self, entity: Entity) -> Option<(&Window, Entity, Entity)> {
        self.available
            .get(entity)
            .ok()
            .map(|(window, entity, childof, _, _)| (window, entity, childof.parent()))
    }

    pub fn get_parent_any(&self, entity: Entity) -> Option<(&Window, Entity, Entity)> {
        self.all
            .get(entity)
            .ok()
            .map(|(window, entity, childof, _, _)| (window, entity, childof.parent()))
    }

    pub fn is_available(&self, entity: Entity) -> bool {
        self.available.contains(entity)
    }

    pub fn find_parent_matching(
        &self,
        window_id: WinID,
        mut eligible: impl FnMut(&Window, Entity) -> bool,
    ) -> Option<(&Window, Entity, Entity)> {
        self.available
            .iter()
            .find_map(|(window, entity, childof, _, _)| {
                (window.id() == window_id && eligible(window, childof.parent())).then_some((
                    window,
                    entity,
                    childof.parent(),
                ))
            })
    }

    pub fn find_parent_incarnation_any(
        &self,
        window_id: WinID,
        incarnation: WindowIncarnation,
    ) -> Option<(&Window, Entity, Entity)> {
        self.all.iter().find_map(|(window, entity, childof, _, _)| {
            (window.id() == window_id && window.incarnation() == incarnation).then_some((
                window,
                entity,
                childof.parent(),
            ))
        })
    }

    pub fn find_tiled(&self, window_id: WinID) -> Option<(&Window, Entity)> {
        self.available
            .iter()
            .find_map(|(window, entity, _, floating, visibility)| {
                (!floating
                    && visibility.is_none()
                    && !self.parked.contains(entity)
                    && window.id() == window_id)
                    .then_some((window, entity))
            })
    }

    /// The one window macOS confirms as focused, excluding a window whose native
    /// surface is unavailable.
    ///
    /// Window, layout and presentation code reads focus here, never from
    /// `FocusedMarker` directly. `Without<WindowUnavailable>` is the one
    /// deliberate difference from the raw marker: `project_confirmed_focus`
    /// keeps the marker on a window the coordinator still confirms through a
    /// transient AX failure, while a focus *reader* must not treat a gone
    /// surface as the current focus. Do not remove the filter to "match" the
    /// marker.
    pub fn focused(&self) -> Option<(&Window, Entity)> {
        self.focus.single().ok()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Window, Entity)> {
        self.available
            .iter()
            .map(|(window, entity, _, _, _)| (window, entity))
    }

    pub fn full_width(&self, entity: Entity) -> Option<&FullWidthMarker> {
        self.previous_size
            .get(entity)
            .map(|(_, _, marker)| marker)
            .ok()
    }

    pub fn origin(&self, entity: Entity) -> Option<Origin> {
        self.positions
            .get(entity)
            .ok()
            .map(|(_, origin, _, _, _, _, _, _)| origin.0)
    }

    /// Physical facts never fall back to an animation sample or layout intent.
    pub(crate) fn observed_frame(&self, entity: Entity) -> Option<IRect> {
        let (_, _, _, observed, _, _, _, _) = self.positions.get(entity).ok()?;
        observed.map(|frame| frame.0)
    }

    /// The frame the layout target implies, including commands queued earlier in
    /// this frame. Prefers the derived `DesiredWindowFrame`; when there is none,
    /// falls back to the layout inputs. A target with no positive extent has no
    /// frame and yields `None`.
    pub fn target_frame(&self, entity: Entity) -> Option<IRect> {
        self.frame_with(entity, true)
    }

    /// The frame the authored layout inputs imply — `Position` and `Bounds` —
    /// including commands queued earlier in this frame. Unlike
    /// [`Self::target_frame`] this never consults the derived target, so it
    /// answers from the inputs alone.
    pub fn input_frame(&self, entity: Entity) -> Option<IRect> {
        self.frame_with(entity, false)
    }

    /// The one implementation behind [`Self::target_frame`] and
    /// [`Self::input_frame`]; whether the derived target is preferred is the
    /// only thing that differs.
    fn frame_with(&self, entity: Entity, prefer_target: bool) -> Option<IRect> {
        let (_, origin, size, _, _, desired, reposition, resize) =
            self.positions.get(entity).ok()?;
        let (min, size) = if prefer_target {
            let target = match desired {
                Some(desired) => desired.0,
                None => super::window_frame::checked_window_frame(origin.0, size.0)?,
            };
            (target.min, super::window_frame::checked_frame_size(target)?)
        } else {
            (origin.0, size.0)
        };
        super::window_frame::checked_window_frame(
            reposition.map_or(min, |request| request.0),
            resize.map_or(size, |request| request.0),
        )
    }
}

/// Retained frame items participating in layout projection. Temporary AX
/// uncertainty can retain a slot; confirmed ordered-out windows do not.
#[derive(SystemParam)]
pub(crate) struct LayoutParticipants<'w, 's> {
    windows: Query<
        'w,
        's,
        Option<&'static WindowUnavailable>,
        (
            With<Window>,
            Without<super::workspace::WindowSpaceReassignmentPending>,
        ),
    >,
}
impl LayoutParticipants<'_, '_> {
    pub(crate) fn contains(&self, entity: Entity) -> bool {
        self.windows
            .get(entity)
            .is_ok_and(|state| state.is_none_or(|state| !state.excludes_from_layout_projection()))
    }
    pub(crate) fn height_blocked_for_column(&self, strip: &LayoutStrip, index: usize) -> bool {
        strip.height_projection_is_blocked_for_column(index, &|entity| self.contains(entity))
    }
}

/// The window queries a strip placement reads: live geometry and the layout
/// projection's eligibility. One parameter because they are always read
/// together — a slot derived from geometry the projection excludes is the
/// stale-column defect this pairing prevents.
#[derive(SystemParam)]
pub(crate) struct LayoutPlacement<'w, 's> {
    pub windows: Windows<'w, 's>,
    pub participants: LayoutParticipants<'w, 's>,
}

/// Which membership question a column's height projection asks.
///
/// Both variants answer the same question — "does this member contribute a
/// slot to the column's content height?" — over the same two facts (the
/// retained `LayoutStrip` slot and the window row). They differ in what they do
/// with a fact that is missing right now, and the difference is a decision
/// about *aiming* versus *bounding* (ADR 0040):
///
/// * a target may only be aimed at a member that is projected *now*;
/// * a bound must not shrink because evidence is temporarily missing, or the
///   state it bounds would be destroyed and could not be re-derived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeightMembership {
    /// The published projection: a layout participant with a locatable target
    /// frame. Every path that derives a vertical *target* — focus reveal,
    /// command reveal, structural reveal, wheel gesture — asks this.
    Published,
    /// The retained bound: every member Spool still tracks in the column,
    /// including one whose native Space membership is frozen
    /// (`WindowSpaceReassignmentPending`) and one whose frame is not locatable
    /// yet. Only a confirmed ordered-out member is excluded. The clamp of a
    /// stored offset asks this, because an offset that the published set would
    /// clamp to zero is never restored afterwards.
    Retained,
}

impl LayoutPlacement<'_, '_> {
    /// Whether this member reserves projected height — the one entry for "is
    /// this entity part of the column's height projection?", asked in the
    /// [`HeightMembership::Published`] sense.
    ///
    /// Two facts, both required, and neither implies the other:
    ///
    /// * `participants.contains` — a retained `LayoutStrip` slot is not
    ///   membership in the projection. A `WindowSpaceReassignmentPending`
    ///   window keeps its slot while native Space membership is frozen, and an
    ///   ordered-out (`WindowUnavailable` reports the absent phase) window
    ///   keeps its slot for a later reappearance; neither reserves height.
    /// * `windows.target_frame` — a participant without a locatable frame (no
    ///   positive extent, or no frame inputs at all) has no slot to contribute,
    ///   so it may not take room from its siblings.
    ///
    /// Availability alone — `Windows::get(entity).is_some()` — is not this
    /// question: it stays true for a member pending Space reassignment and for
    /// one whose frame is not locatable yet. Reading it here is what made one
    /// column report two content heights, two `max_scroll` bounds, and two
    /// vertical reveal targets depending on which caller asked. The one caller
    /// that needs that wider set says so by name:
    /// [`HeightMembership::Retained`], read through
    /// [`Self::height_member`].
    pub(crate) fn height_eligible(&self, entity: Entity) -> bool {
        self.height_member(entity, HeightMembership::Published)
    }

    /// The one implementation behind both memberships. Callers name the
    /// membership they mean; there is no anonymous closure left to copy.
    pub(crate) fn height_member(&self, entity: Entity, membership: HeightMembership) -> bool {
        match membership {
            HeightMembership::Published => {
                self.participants.contains(entity) && self.windows.target_frame(entity).is_some()
            }
            HeightMembership::Retained => {
                self.participants.contains(entity) || self.windows.get(entity).is_some()
            }
        }
    }
}
