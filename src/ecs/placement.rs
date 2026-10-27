//! The one writer of the placement fact, and of the membership it implies.
//!
//! [`Floating`] answers exactly one question — does this tracked window occupy a
//! position in its Space's layout strip — and this module is the only production
//! code that answers it by writing. It is a placement fact, not a mode: the
//! dimensions beside it stay separate components with their own owners
//! ([ADR 0041](../../docs/adr/0041-placement-is-one-fact-and-one-writer.md)):
//!
//! | Fact | Component | Owner |
//! | --- | --- | --- |
//! | placement | [`Floating`] | [`apply_placement`] |
//! | sticky tiling policy | [`crate::ecs::Tiling`] | [`crate::ecs::tiling_state::write_decision`] |
//! | platform visibility | [`crate::ecs::WindowVisibility`] | `tiled_visibility`, `reconcile` |
//! | action parking | [`crate::ecs::ParkedTile`] | `tiled_visibility` |
//!
//! A floating window can also be minimized, parked, hidden, demoted, and waiting
//! for a retile at the same time. Merging those into one state enum would
//! enumerate the cross product; keeping them orthogonal while converging their
//! *write paths* is what this module does.
//!
//! # Why one writer
//!
//! `Floating` had eight production write sites: the sticky policy writer, the
//! targeted command, the Lua layout operation, spawn-time defaults, two branches
//! of `apply_window_defaults`, two branches of `apply_window_positions`, and two
//! branches of the retile transaction. Each decided on its own whether to also
//! edit the strip, so "floating but still reserving a column" was a combination
//! any new entry point could reintroduce (audit A12). Every one of them now
//! states a [`PlacementDecision`] instead, and this module performs the writes:
//!
//! - the [`Floating`] component, so the property is never half-stated;
//! - the strip membership that follows from it, so the two cannot disagree;
//! - the [`RetilePending`] latch, so "outside the layout" and "waiting to enter"
//!   are stated together instead of by two callers.
//!
//! Focus, reveal, and cosmetic frames stay with the callers: this module decides
//! placement, not presentation. The frame a window gets when it starts floating
//! is [`crate::ecs::triggers::window_floating_trigger`], which reads the fact
//! this module writes.

use std::time::Duration;

use bevy::ecs::entity::Entity;
use bevy::ecs::system::Commands;
use bevy::prelude::World;

use crate::ecs::layout::LayoutStrip;
use crate::ecs::{Floating, RetilePending};

/// One change to a window's placement, as [`apply_placement`] applies it.
///
/// The three variants differ only in what the caller knows about *this* moment:
/// whether the window belongs outside the layout, whether a retile is expected
/// to bring it back, or whether it belongs inside. None of them names a reason,
/// because the reason is already stated by the owner that decided — a rule or
/// capability (`LayoutDecision::Float`), the user (a command), or tabs policy
/// (the [`crate::ecs::Tiling`] record). A reason is never a second fact here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlacementDecision {
    /// The window is outside the layout: `Floating` present, no strip membership.
    ///
    /// A queued retile is void: the caller has just decided the placement, and a
    /// retry that contradicts it would only fight the decision. `Deferred` is the
    /// one variant that arms a retry instead.
    Float,
    /// The window is outside the layout and another attempt is expected:
    /// `Floating` present, no strip membership, `RetilePending` armed until
    /// `retry_at` (a [`Duration`] measured from app start, as the component is).
    Deferred { retry_at: Duration },
    /// The window is a layout member: `Floating` and `RetilePending` are both
    /// cleared.
    ///
    /// The strip entry itself stays with `layout::enter_layout`, because where a
    /// window enters is a structural decision (ADR 0033) that reads the focus
    /// coordinator and the strip — not a placement write. This variant is the one
    /// statement that the window is not outside the layout; the caller then
    /// inserts it.
    Tile,
}

/// The one writer of a window's placement and of the strip membership it implies.
///
/// `members` is the whole logical item: a Native Tab group is one item with
/// several backing windows and it floats or tiles as a whole, so the writer takes
/// every member rather than one window at a time.
///
/// The strip edit is queued, not immediate. That is deliberate: the `Floating`
/// component is a deferred write too, so queueing the membership edit keeps both
/// halves of one decision visible to readers in the same flush. An immediate
/// strip edit would leave a window that is briefly "not floating, not a member" —
/// a tiled window missing from its strip — for every system between this call and
/// the flush.
pub(crate) fn apply_placement(
    commands: &mut Commands,
    members: &[Entity],
    decision: PlacementDecision,
) {
    match decision {
        PlacementDecision::Float => {
            leave_every_strip(commands, members);
            for &member in members {
                let Ok(mut entity) = commands.get_entity(member) else {
                    continue;
                };
                // The retile latch goes first: `window_floating_trigger` reads it
                // to decide whether the transition already owns the frame, so a
                // removal queued after the marker would suppress the cosmetic
                // placement this float did not itself decide.
                entity.try_remove::<RetilePending>().try_insert(Floating);
            }
        }
        PlacementDecision::Deferred { retry_at } => {
            leave_every_strip(commands, members);
            for &member in members {
                let Ok(mut entity) = commands.get_entity(member) else {
                    continue;
                };
                entity.try_insert((Floating, RetilePending(retry_at)));
            }
        }
        PlacementDecision::Tile => {
            for &member in members {
                let Ok(mut entity) = commands.get_entity(member) else {
                    continue;
                };
                entity.try_remove::<(Floating, RetilePending)>();
            }
        }
    }
}

/// Drops `members` out of every strip that still holds them.
///
/// One implementation for the consequence of the placement fact. It is queued
/// because the strips are edited from systems whose `Floating` write is queued as
/// well (see [`apply_placement`]), and it is a no-op for a window that is already
/// outside the layout — which is the common case, since the placement observer
/// performs the same edit when it sees the marker appear.
fn leave_every_strip(commands: &mut Commands, members: &[Entity]) {
    let members = members.to_vec();
    commands.queue(move |world: &mut World| {
        let mut strips = world.query::<&mut LayoutStrip>();
        for mut strip in strips.iter_mut(world) {
            for member in &members {
                if strip.contains(*member) {
                    strip.remove(*member);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::World;

    use super::*;
    use crate::ecs::Tiling;
    use crate::ecs::layout::LayoutStrip;
    use crate::tiling_core::{FloatingReason, TilingState};

    fn strip_with(entity: Entity) -> LayoutStrip {
        let mut strip = LayoutStrip::default();
        strip.append(entity);
        strip
    }

    fn apply(world: &mut World, members: &[Entity], decision: PlacementDecision) {
        let members = members.to_vec();
        world
            .run_system_once(move |mut commands: Commands| {
                apply_placement(&mut commands, &members, decision);
            })
            .expect("the placement writer runs");
        world.flush();
    }

    #[test]
    fn a_float_write_states_the_placement_and_drops_the_membership() {
        let mut world = World::new();
        let window = world.spawn(()).id();
        let strip = world.spawn(strip_with(window)).id();
        world
            .entity_mut(window)
            .insert(RetilePending(Duration::from_secs(5)));

        apply(&mut world, &[window], PlacementDecision::Float);

        assert!(world.get::<Floating>(window).is_some());
        assert!(
            world.get::<RetilePending>(window).is_none(),
            "a settled float cancels the retile it contradicts"
        );
        let strip = world.get::<LayoutStrip>(strip).expect("the strip exists");
        assert!(!strip.contains(window), "a floating window holds no column");
    }

    #[test]
    fn a_deferred_write_keeps_the_placement_and_arms_the_retile() {
        let mut world = World::new();
        let window = world.spawn(()).id();
        let strip = world.spawn(strip_with(window)).id();

        apply(
            &mut world,
            &[window],
            PlacementDecision::Deferred {
                retry_at: Duration::from_secs(7),
            },
        );

        assert!(world.get::<Floating>(window).is_some());
        assert_eq!(
            world.get::<RetilePending>(window).map(|retry| retry.0),
            Some(Duration::from_secs(7))
        );
        let strip = world.get::<LayoutStrip>(strip).expect("the strip exists");
        assert!(!strip.contains(window));
    }

    #[test]
    fn a_tile_write_clears_the_placement_and_touches_no_structure() {
        let mut world = World::new();
        let window = world.spawn(()).id();
        let strip = world.spawn(strip_with(window)).id();
        world.entity_mut(window).insert((
            Floating,
            RetilePending(Duration::from_secs(5)),
            Tiling::sticky(
                strip,
                crate::ecs::layout::StackItemId(1),
                TilingState::FloatingFitRecovered(FloatingReason::ConstraintConflict),
            )
            .expect("a recovered state is sticky"),
        ));

        apply(&mut world, &[window], PlacementDecision::Tile);

        assert!(world.get::<Floating>(window).is_none());
        assert!(world.get::<RetilePending>(window).is_none());
        let strip_state = world.get::<LayoutStrip>(strip).expect("the strip exists");
        assert!(
            strip_state.contains(window),
            "the membership write is the caller's structural edit"
        );
        assert!(
            world.get::<Tiling>(window).is_some(),
            "sticky policy is not the placement writer's fact"
        );
    }

    #[test]
    fn every_member_of_one_item_is_written_together() {
        let mut world = World::new();
        let leader = world.spawn(()).id();
        let follower = world.spawn(()).id();
        let strip = world.spawn(strip_with(leader)).id();

        apply(&mut world, &[leader, follower], PlacementDecision::Float);

        for member in [leader, follower] {
            assert!(world.get::<Floating>(member).is_some(), "{member} floats");
        }
        let strips = world
            .query::<&LayoutStrip>()
            .iter(&world)
            .filter(|strip| strip.contains(leader) || strip.contains(follower))
            .count();
        assert_eq!(strips, 0, "every member left every strip");
        assert!(world.get::<LayoutStrip>(strip).is_some());
    }

    #[test]
    fn a_despawned_member_does_not_stop_the_rest_of_the_item() {
        let mut world = World::new();
        let live = world.spawn(()).id();
        let dead = world.spawn(()).id();
        world.despawn(dead);

        apply(&mut world, &[dead, live], PlacementDecision::Float);

        assert!(world.get::<Floating>(live).is_some());
    }
}
