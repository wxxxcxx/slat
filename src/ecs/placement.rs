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
//!
//! # One landing for a layout decision
//!
//! [`crate::window_policy::LayoutDecision`] answers *how* a managed window
//! belongs: `Tile`, `Float(reason)`, or `Defer`. Two transactions apply that
//! answer, and they are the same transaction seen twice.
//! `triggers::apply_window_defaults` prepares the window's frame and can still
//! retry; `triggers::apply_window_positions` finally enters the window into its
//! strip or leaves it outside. Both used to re-implement what each decision
//! meant — which marker to write, which latch to clear — so every new side
//! effect had to be added twice, and the two copies had already drifted (audit
//! A13).
//!
//! [`apply_layout_decision`] is now the one statement of that landing. The
//! three decisions are read once; [`LandingStage`] only says which side effects
//! the current moment allows. The defaults stage may not state a membership it
//! cannot enter and keeps a rule float transactional; the final stage states
//! the placement and retires the defaults latch. Placement itself still goes
//! through [`apply_placement`], so this entry adds no second writer of
//! `Floating` (ADR 0041), and tabs policy still owns a demoted item's placement
//! (ADR 0024, ADR 0031).

use std::time::Duration;

use bevy::ecs::entity::Entity;
use bevy::ecs::system::Commands;
use bevy::prelude::World;

use tracing::debug;

use crate::ecs::layout::LayoutStrip;
use crate::ecs::membership;
use crate::ecs::{
    Floating, FullscreenDefaultsDeferred, FullscreenReturn, InitialWindowMarker, RetilePending,
    WindowDefaultsApplied, WindowDefaultsPending, WindowOwnershipChanged,
};
use crate::window_policy::{FloatReason, LayoutDecision};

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

/// Which transaction is landing a [`LayoutDecision`], and therefore which side
/// effects that moment allows.
///
/// The two stages are one landing seen twice, not two rules: the defaults
/// transaction prepares the window and can still retry, and the positions
/// transaction lands the window for good. Only the second is final, so only the
/// second may retire the defaults latch, and only the first may stay
/// transactional after a rule says the window floats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LandingStage {
    /// `apply_window_defaults`, the retryable transaction. `frame_settled` is
    /// whether that transaction's own frame work finished, so
    /// [`WindowDefaultsApplied`] may be written now. A decision whose frame work
    /// is still pending leaves the window pending for the retry instead.
    Defaults { frame_settled: bool },
    /// `apply_window_positions`, the final placement. `policy_owns_placement` is
    /// tabs policy holding the item outside the layout (ADR 0024, ADR 0031):
    /// that fact, not the rule or capability decision, then decides placement.
    Positions {
        policy_owns_placement: bool,
        /// A first tiled entry whose native size answer is still unresolved.
        /// It lands outside the strip with the retile latch at `retry_at`; the
        /// first-arrival transaction itself is complete, so the defaults latch
        /// retires exactly as it does for every other final placement.
        awaiting_size_retry_at: Option<Duration>,
    },
}

/// What one landing decided, so a caller knows which stage-specific work is
/// still its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LandingOutcome {
    /// The decision is not settled. The defaults transaction stays pending and
    /// retries; in the final stage the window stays outside the layout.
    Deferred,
    /// The window is outside the layout — or, in the defaults stage, it floats
    /// by rule and stays transactional until its frame work completes.
    Floating,
    /// The window is a layout member. The caller performs the structural entry;
    /// this module never chooses a column (ADR 0033).
    Member,
}

/// The one landing of a [`LayoutDecision`]: what each decision means, stated
/// once, for whichever transaction is applying it now.
///
/// Placement and the strip departure go through [`apply_placement`], so this
/// entry adds no second writer of [`Floating`] (ADR 0041). The defaults latch is
/// the other half of a landing: a settled landing is what says the defaults
/// transaction is over, and this function is the only place that answers it.
pub(crate) fn apply_layout_decision(
    commands: &mut Commands,
    members: &[Entity],
    decision: LayoutDecision,
    stage: LandingStage,
) -> LandingOutcome {
    // One reading of the three decisions. The stage decides only *what may be
    // written now*, never how a decision reads.
    let (placement, outcome) = match decision {
        // Neither stage lands a defer as a final placement: the retry owns the
        // rest, so the window is stated outside the layout and stays pending.
        LayoutDecision::Defer => (Some(PlacementDecision::Float), LandingOutcome::Deferred),
        LayoutDecision::Float(reason) => (stage.float_placement(reason), LandingOutcome::Floating),
        LayoutDecision::Tile => match stage.tile_placement() {
            // Tabs policy owns a demoted item's placement, and unresolved size
            // evidence owns a first entry until its retry: both land outside.
            Some(placement @ (PlacementDecision::Float | PlacementDecision::Deferred { .. })) => {
                (Some(placement), LandingOutcome::Floating)
            }
            Some(_) => (Some(PlacementDecision::Tile), LandingOutcome::Member),
            // The defaults stage cannot enter a strip, so it states no
            // membership; the entry itself is the positions stage's structural
            // edit (ADR 0033).
            None => (None, LandingOutcome::Member),
        },
    };
    // The placement lands before the latch, so the `Floating` observer still
    // reads the window as pending — a window whose defaults are not finished has
    // no cosmetic placement of its own to make.
    if let Some(placement) = placement {
        apply_placement(commands, members, placement);
    }
    stage.settle_defaults(commands, members, outcome);
    if outcome != LandingOutcome::Deferred
        && matches!(
            stage,
            LandingStage::Positions {
                policy_owns_placement: true,
                ..
            }
        )
    {
        debug!(
            ?members,
            "tabs policy keeps a demoted item outside the layout"
        );
    }
    outcome
}

/// Whether the caller must perform its structural entry before the landing
/// states the member placement. Where a window enters is a structural decision
/// (ADR 0033), so only the caller that can enter a strip asks this.
pub(crate) fn lands_in_layout(decision: LayoutDecision, stage: LandingStage) -> bool {
    decision == LayoutDecision::Tile && stage.tile_placement() == Some(PlacementDecision::Tile)
}

impl LandingStage {
    /// The placement this stage may state now for a floating decision, if any.
    fn float_placement(self, reason: FloatReason) -> Option<PlacementDecision> {
        match self {
            // A rule float stays transactional: the defaults transaction still
            // owns the frame the rule asks for, so the placement waits for it.
            LandingStage::Defaults { .. } if reason == FloatReason::Rule => None,
            _ => Some(PlacementDecision::Float),
        }
    }

    /// The placement this stage may state now for a tiling decision, if any.
    fn tile_placement(self) -> Option<PlacementDecision> {
        match self {
            // The defaults stage cannot enter a strip, so it states nothing. A
            // retile latch that a later attempt owns must survive this stage.
            LandingStage::Defaults { .. } => None,
            // Tabs policy owns the placement of a demoted item: the decision
            // does not re-enter the layout (ADR 0024, ADR 0041).
            LandingStage::Positions {
                awaiting_size_retry_at: Some(retry_at),
                ..
            } => Some(PlacementDecision::Deferred { retry_at }),
            LandingStage::Positions {
                policy_owns_placement: true,
                ..
            } => Some(PlacementDecision::Float),
            LandingStage::Positions { .. } => Some(PlacementDecision::Tile),
        }
    }

    /// What this stage writes on the defaults latch once the placement is
    /// stated. A defer is not a landing: nothing is marked applied, and only the
    /// final stage drops the applied half so the retry runs again.
    fn settle_defaults(self, commands: &mut Commands, members: &[Entity], outcome: LandingOutcome) {
        if outcome == LandingOutcome::Deferred {
            if matches!(self, LandingStage::Positions { .. }) {
                remove_defaults_applied(commands, members);
            }
            return;
        }
        match self {
            LandingStage::Defaults { frame_settled } => {
                if frame_settled {
                    mark_defaults_applied(commands, members);
                }
            }
            LandingStage::Positions { .. } => finish_pending_window_defaults(commands, members),
        }
    }
}

fn mark_defaults_applied(commands: &mut Commands, members: &[Entity]) {
    for &member in members {
        if let Ok(mut entity) = commands.get_entity(member) {
            entity.try_insert(WindowDefaultsApplied);
        }
    }
}

fn remove_defaults_applied(commands: &mut Commands, members: &[Entity]) {
    for &member in members {
        if let Ok(mut entity) = commands.get_entity(member) {
            entity.remove::<WindowDefaultsApplied>();
        }
    }
}

/// Retires the defaults transaction of an already-landed window: the pending and
/// applied halves, the startup-fullscreen hold, and the arrival and ownership
/// markers all describe that one phase.
pub(crate) fn finish_pending_window_defaults(commands: &mut Commands, members: &[Entity]) {
    for &member in members {
        if let Ok(mut entity) = commands.get_entity(member) {
            entity.try_remove::<(
                WindowDefaultsPending,
                WindowDefaultsApplied,
                FullscreenDefaultsDeferred,
                InitialWindowMarker,
                WindowOwnershipChanged,
                FullscreenReturn,
            )>();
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
        membership::leave_everywhere(
            strips.iter_mut(world),
            &members,
            membership::Departure::Placement,
        );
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

    fn land(
        world: &mut World,
        members: &[Entity],
        decision: LayoutDecision,
        stage: LandingStage,
    ) -> LandingOutcome {
        let members = members.to_vec();
        let outcome = world
            .run_system_once(move |mut commands: Commands| {
                apply_layout_decision(&mut commands, &members, decision, stage)
            })
            .expect("the landing runs");
        world.flush();
        outcome
    }

    /// The markers a window in the middle of its defaults transaction carries.
    fn in_defaults(world: &mut World, entity: Entity) {
        world.entity_mut(entity).insert((
            WindowDefaultsPending,
            WindowDefaultsApplied,
            FullscreenDefaultsDeferred,
            InitialWindowMarker,
            WindowOwnershipChanged,
            FullscreenReturn,
        ));
    }

    /// One window's whole landing state, read in one pass so no write can land
    /// between two answers.
    #[derive(Debug, PartialEq, Eq)]
    #[allow(
        clippy::struct_excessive_bools,
        reason = "each bool is one independent component, which is the point"
    )]
    struct Landing {
        floating: bool,
        retile_pending: bool,
        pending: bool,
        applied: bool,
        arrival: bool,
        members: usize,
    }

    fn landing_of(world: &mut World, entity: Entity) -> Landing {
        let members = world
            .query::<&LayoutStrip>()
            .iter(world)
            .filter(|strip| strip.contains(entity))
            .count();
        Landing {
            floating: world.get::<Floating>(entity).is_some(),
            retile_pending: world.get::<RetilePending>(entity).is_some(),
            pending: world.get::<WindowDefaultsPending>(entity).is_some(),
            applied: world.get::<WindowDefaultsApplied>(entity).is_some(),
            arrival: world.get::<InitialWindowMarker>(entity).is_some(),
            members,
        }
    }

    #[test]
    fn the_defaults_stage_states_a_capability_float_and_waits_for_its_frame() {
        let mut world = World::new();
        let window = world.spawn(WindowDefaultsPending).id();
        let strip = world.spawn(strip_with(window)).id();

        let decision = LayoutDecision::Float(FloatReason::NotStandard);
        let outcome = land(
            &mut world,
            &[window],
            decision,
            LandingStage::Defaults {
                frame_settled: false,
            },
        );

        assert_eq!(outcome, LandingOutcome::Floating);
        let state = landing_of(&mut world, window);
        assert!(state.floating, "a capability float is outside the layout");
        assert_eq!(state.members, 0, "and holds no column");
        assert!(state.pending, "the positions stage still owns the arrival");
        assert!(
            !state.applied,
            "an unsettled frame work leaves the defaults pending"
        );

        land(
            &mut world,
            &[window],
            decision,
            LandingStage::Defaults {
                frame_settled: true,
            },
        );
        assert!(
            landing_of(&mut world, window).applied,
            "a settled frame work marks the defaults applied"
        );
        assert!(
            world.get::<LayoutStrip>(strip).is_some(),
            "the strip stays; only its membership changed"
        );
    }

    #[test]
    fn a_rule_float_stays_transactional_until_the_defaults_settle() {
        let mut world = World::new();
        let window = world.spawn(WindowDefaultsPending).id();
        world.spawn(strip_with(window));

        let decision = LayoutDecision::Float(FloatReason::Rule);
        let outcome = land(
            &mut world,
            &[window],
            decision,
            LandingStage::Defaults {
                frame_settled: false,
            },
        );

        assert_eq!(outcome, LandingOutcome::Floating);
        let state = landing_of(&mut world, window);
        assert!(
            !state.floating,
            "the rule's own frame work still owns the placement"
        );
        assert_eq!(state.members, 1, "nothing has pulled it out of its column");
        assert!(!state.applied);
    }

    #[test]
    fn the_defaults_stage_states_no_membership_and_keeps_a_queued_retile() {
        let mut world = World::new();
        let window = world
            .spawn((WindowDefaultsPending, RetilePending(Duration::from_secs(3))))
            .id();
        world.spawn(strip_with(window));

        let outcome = land(
            &mut world,
            &[window],
            LayoutDecision::Tile,
            LandingStage::Defaults {
                frame_settled: true,
            },
        );

        assert_eq!(outcome, LandingOutcome::Member);
        let state = landing_of(&mut world, window);
        assert!(!state.floating);
        assert_eq!(state.members, 1);
        assert!(state.applied);
        assert!(
            state.retile_pending,
            "the defaults stage states no membership, so a latch a later attempt owns survives"
        );
    }

    #[test]
    fn a_defer_stays_pending_in_both_stages() {
        let mut world = World::new();
        let window = world
            .spawn((WindowDefaultsPending, InitialWindowMarker))
            .id();
        world.spawn(strip_with(window));

        assert_eq!(
            land(
                &mut world,
                &[window],
                LayoutDecision::Defer,
                LandingStage::Defaults {
                    frame_settled: true,
                },
            ),
            LandingOutcome::Deferred
        );
        let state = landing_of(&mut world, window);
        assert!(state.floating, "a defer is stated outside the layout");
        assert_eq!(state.members, 0);
        assert!(state.pending, "the retry owns the arrival");
        assert!(!state.applied, "a defer is never a landing");

        let outcome = land(
            &mut world,
            &[window],
            LayoutDecision::Defer,
            LandingStage::Positions {
                policy_owns_placement: false,
                awaiting_size_retry_at: None,
            },
        );

        assert_eq!(outcome, LandingOutcome::Deferred);
        let state = landing_of(&mut world, window);
        assert!(state.floating);
        assert!(state.pending, "the retry still owns the arrival");
        assert!(
            !state.applied,
            "the retry runs the defaults transaction again"
        );
        assert!(
            state.arrival,
            "only the applied half of the latch is dropped"
        );
    }

    #[test]
    fn the_positions_stage_finishes_every_settled_decision() {
        for decision in [
            LayoutDecision::Tile,
            LayoutDecision::Float(FloatReason::Rule),
            LayoutDecision::Float(FloatReason::NotResizable),
        ] {
            let mut world = World::new();
            let window = world.spawn_empty().id();
            in_defaults(&mut world, window);
            world.spawn(strip_with(window));

            let outcome = land(
                &mut world,
                &[window],
                decision,
                LandingStage::Positions {
                    policy_owns_placement: false,
                    awaiting_size_retry_at: None,
                },
            );

            let state = landing_of(&mut world, window);
            assert!(
                !state.pending && !state.applied && !state.arrival,
                "{decision:?} did not finish the defaults transaction: {state:?}"
            );
            assert!(
                !state.floating || state.members == 0,
                "{decision:?} left a floating strip member: {state:?}"
            );
            if decision == LayoutDecision::Tile {
                assert_eq!(outcome, LandingOutcome::Member);
                assert!(!state.floating);
                assert_eq!(state.members, 1, "the caller's entry is the membership");
            } else {
                assert_eq!(outcome, LandingOutcome::Floating);
                assert!(state.floating);
                assert_eq!(state.members, 0);
            }
        }
    }

    #[test]
    fn an_unresolved_first_size_lands_deferred_and_finishes_defaults() {
        let mut world = World::new();
        let window = world.spawn_empty().id();
        in_defaults(&mut world, window);
        world.spawn(strip_with(window));
        let retry_at = Duration::from_secs(11);

        let outcome = land(
            &mut world,
            &[window],
            LayoutDecision::Tile,
            LandingStage::Positions {
                policy_owns_placement: false,
                awaiting_size_retry_at: Some(retry_at),
            },
        );

        assert_eq!(outcome, LandingOutcome::Floating);
        let state = landing_of(&mut world, window);
        assert!(state.floating, "pending size lands outside the layout");
        assert_eq!(state.members, 0, "it reserves no column");
        assert!(state.retile_pending, "the shared retry owns re-entry");
        assert!(
            !state.pending && !state.applied && !state.arrival,
            "the first-arrival transaction is complete: {state:?}"
        );
        assert_eq!(
            world.get::<RetilePending>(window).map(|retry| retry.0),
            Some(retry_at)
        );
    }

    #[test]
    fn a_policy_held_item_is_not_re_entered_by_its_decision() {
        let mut world = World::new();
        let window = world.spawn_empty().id();
        in_defaults(&mut world, window);
        let strip = world.spawn(strip_with(window)).id();

        let outcome = land(
            &mut world,
            &[window],
            LayoutDecision::Tile,
            LandingStage::Positions {
                policy_owns_placement: true,
                awaiting_size_retry_at: None,
            },
        );

        assert_eq!(outcome, LandingOutcome::Floating);
        let state = landing_of(&mut world, window);
        assert!(
            state.floating && state.members == 0,
            "tabs policy keeps a demoted item outside the layout: {state:?}"
        );
        assert!(!state.pending && !state.applied, "the arrival is finished");
        assert!(
            world.get::<LayoutStrip>(strip).is_some(),
            "the strip itself stays"
        );
    }

    /// Idempotence is a property of the entry, not of its callers: both stages
    /// may run again for one window — a retry, a second observation — and the
    /// second landing must state the same facts as the first.
    #[test]
    fn landing_the_same_decision_twice_changes_nothing() {
        for stage in [
            LandingStage::Defaults {
                frame_settled: false,
            },
            LandingStage::Defaults {
                frame_settled: true,
            },
            LandingStage::Positions {
                policy_owns_placement: false,
                awaiting_size_retry_at: None,
            },
            LandingStage::Positions {
                policy_owns_placement: true,
                awaiting_size_retry_at: None,
            },
        ] {
            for decision in [
                LayoutDecision::Tile,
                LayoutDecision::Float(FloatReason::Rule),
                LayoutDecision::Float(FloatReason::NotMovable),
                LayoutDecision::Defer,
            ] {
                let mut world = World::new();
                let window = world.spawn_empty().id();
                in_defaults(&mut world, window);
                world.spawn(strip_with(window));

                let first = land(&mut world, &[window], decision, stage);
                let once = landing_of(&mut world, window);
                let second = land(&mut world, &[window], decision, stage);
                let twice = landing_of(&mut world, window);

                assert_eq!(first, second, "{decision:?} in {stage:?}");
                assert_eq!(once, twice, "{decision:?} in {stage:?} is not idempotent");
                assert!(
                    !once.floating || once.members == 0,
                    "{decision:?} in {stage:?} left a floating member: {once:?}"
                );
            }
        }
    }

    #[test]
    fn the_stage_says_who_performs_the_structural_entry() {
        // Which stage enters the strip, and whether a tiling decision is
        // member-ward there. The defaults stage cannot enter a strip, so it
        // reports the decision as member-ward without asking its caller for an
        // edit; the entry belongs to the positions stage.
        for (stage, enters, member_ward) in [
            (
                LandingStage::Defaults {
                    frame_settled: true,
                },
                false,
                true,
            ),
            (
                LandingStage::Positions {
                    policy_owns_placement: false,
                    awaiting_size_retry_at: None,
                },
                true,
                true,
            ),
            (
                LandingStage::Positions {
                    policy_owns_placement: true,
                    awaiting_size_retry_at: None,
                },
                false,
                false,
            ),
        ] {
            assert_eq!(lands_in_layout(LayoutDecision::Tile, stage), enters);
            for decision in [
                LayoutDecision::Float(FloatReason::Rule),
                LayoutDecision::Defer,
            ] {
                assert!(
                    !lands_in_layout(decision, stage),
                    "{decision:?} never asks the caller to enter a strip"
                );
            }

            let mut world = World::new();
            let window = world.spawn(WindowDefaultsPending).id();
            world.spawn(strip_with(window));
            let outcome = land(&mut world, &[window], LayoutDecision::Tile, stage);
            assert_eq!(
                outcome == LandingOutcome::Member,
                member_ward,
                "the landing disagrees about a tiling decision in {stage:?}"
            );
        }
    }
}
