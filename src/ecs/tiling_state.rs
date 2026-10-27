//! The sticky tiling policy of one logical item, and the one writer of it.
//!
//! Tiling qualification is one state machine — [`TilingState`] — and the ECS
//! side used to carry it in two shapes at once: the sticky marker
//! `TilingIneligibleFloat` (strip, item, reason, axes, diagnostic phase) and the
//! placement marker `Floating`. `column_tabs_presentation::marker_for_state` turned the enum
//! into the marker and `column_tabs_presentation::state_for_marker` turned the marker back
//! into the enum. A conversion that runs in both directions is the definition of
//! two representations of one fact, and the round trip was lossy in one
//! direction: `NewWindow`, `PendingSize` and `Tiled` existed only on the enum
//! side, and the diagnostic phase existed only on the marker side, so the enum
//! had to be reconstructed from the marker's `diagnostic` field.
//!
//! [`Tiling`] is now the single owner of that state. It stores the whole
//! [`TilingState`], so the reason (`TooLarge(axes)` / `ConstraintConflict`), the
//! oversized axes and the diagnostic phase are all read from the state itself
//! instead of being re-derived or converted. Presence of the component means
//! "tabs policy holds a sticky decision for this item"; a tiled item has no
//! record, which is why [`Tiling::sticky`] refuses a non-floating state.
//!
//! One thing deliberately stays outside this module: the placement write itself.
//! [`write_decision`] is the only writer of a sticky record, and it delegates the
//! [`crate::ecs::Floating`] half of every decision to
//! [`crate::ecs::placement::apply_placement`] — the one writer of the placement
//! fact and of the strip membership that follows from it
//! ([ADR 0041](../../docs/adr/0041-placement-is-one-fact-and-one-writer.md)). A
//! record therefore cannot exist without the placement that goes with it, and
//! neither module has to know how the other one decides.

use bevy::ecs::entity::Entity;
use bevy::ecs::system::Commands;
use bevy::prelude::Component;

use crate::ecs::layout::StackItemId;
use crate::ecs::placement::{PlacementDecision, apply_placement};
use crate::tiling_core::{FloatingReason, TilingState, TooLargeAxes};

/// The sticky tiling policy record of one logical layout item.
///
/// One record per demoted item, present on every member of that item (a Native
/// Tab group is one item with several backing windows, and it is demoted as a
/// whole). It is not a placement marker: [`crate::ecs::Floating`] is the
/// placement fact, and [`write_decision`] keeps the two in step.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tiling {
    /// The whole sticky lifecycle state, including the reason and the phase.
    state: TilingState,
    /// The strip that owned the item when the decision was recorded.
    strip: Entity,
    /// The stable item identity: it survives the demotion (ADR 0024).
    item: StackItemId,
}

impl Tiling {
    /// The sticky record for `item` in `state`, or `None` for a state that is
    /// not sticky floating.
    ///
    /// `NewWindow`, `PendingSize` and `Tiled` describe an item that is still in
    /// the strip; they are diagnosed in the Tabs runtime's item snapshot and are
    /// not sticky policy, so the component cannot hold them.
    pub(crate) const fn sticky(
        strip: Entity,
        item: StackItemId,
        state: TilingState,
    ) -> Option<Self> {
        if is_sticky_floating(state) {
            Some(Self { state, strip, item })
        } else {
            None
        }
    }

    /// The recorded lifecycle state.
    pub(crate) const fn state(self) -> TilingState {
        self.state
    }

    /// The strip that owned the item when it was demoted.
    pub(crate) const fn strip(self) -> Entity {
        self.strip
    }

    /// The stable item identity that was demoted.
    pub(crate) const fn item(self) -> StackItemId {
        self.item
    }

    /// The recorded Floating Reason, read from the state rather than stored twice.
    pub(crate) const fn reason(self) -> Option<FloatingReason> {
        reason_of(self.state)
    }

    /// The diagnostic phase, derived from the state and never stored beside it.
    ///
    /// The old marker carried this as a field next to the reason, which is why
    /// `state_for_marker` had to read it back to rebuild the enum. It is a
    /// question asked of the state, not a second fact.
    pub(crate) const fn diagnostic(self) -> Option<TilingDiagnostic> {
        diagnostic_of(self.state)
    }
}

/// The oversized axes a sticky state records, if its reason is `TooLarge`.
///
/// The one derivation: the Tabs diagnostic names the blocked axes from it, and
/// the reason and phase below are read the same way instead of from stored
/// copies beside the state.
pub(crate) const fn axes_of(state: TilingState) -> Option<TooLargeAxes> {
    match state {
        TilingState::FloatingTooLarge(axes)
        | TilingState::FloatingFitRecovered(FloatingReason::TooLarge(axes)) => Some(axes),
        TilingState::NewWindow
        | TilingState::PendingSize
        | TilingState::Tiled
        | TilingState::FloatingConstraintConflict
        | TilingState::FloatingFitRecovered(FloatingReason::ConstraintConflict) => None,
    }
}

/// Whether `state` is one of the sticky floating states.
///
/// The one definition behind [`Tiling::sticky`], the Tabs diagnostic's
/// `floating_items` report, and the demotion filter.
pub(crate) const fn is_sticky_floating(state: TilingState) -> bool {
    matches!(
        state,
        TilingState::FloatingTooLarge(_)
            | TilingState::FloatingConstraintConflict
            | TilingState::FloatingFitRecovered(_)
    )
}

/// The Floating Reason a sticky state records, if any.
pub(crate) const fn reason_of(state: TilingState) -> Option<FloatingReason> {
    match state {
        TilingState::FloatingTooLarge(axes) => Some(FloatingReason::TooLarge(axes)),
        TilingState::FloatingConstraintConflict => Some(FloatingReason::ConstraintConflict),
        TilingState::FloatingFitRecovered(reason) => Some(reason),
        TilingState::NewWindow | TilingState::PendingSize | TilingState::Tiled => None,
    }
}

/// Whether the recorded evidence still blocks tiling or has recovered.
///
/// `FitRecovered` is a diagnostic answer, not a placement change: the item stays
/// floating until an explicit retile (ADR 0024).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TilingDiagnostic {
    /// Current evidence still confirms that the item cannot be tiled.
    Unfit,
    /// Current evidence fits, but the item remains sticky floating.
    FitRecovered,
}

/// The diagnostic phase a sticky state reports, if it is sticky at all.
pub(crate) const fn diagnostic_of(state: TilingState) -> Option<TilingDiagnostic> {
    match state {
        TilingState::FloatingTooLarge(_) | TilingState::FloatingConstraintConflict => {
            Some(TilingDiagnostic::Unfit)
        }
        TilingState::FloatingFitRecovered(_) => Some(TilingDiagnostic::FitRecovered),
        TilingState::NewWindow | TilingState::PendingSize | TilingState::Tiled => None,
    }
}

/// One change to a demoted item's sticky policy, as [`write_decision`] applies it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TilingDecision {
    /// The item cannot tile: record the sticky state and float every member.
    Demote(Tiling),
    /// Placement is unchanged; only the recorded diagnostic phase moved.
    Diagnose(Tiling),
    /// An explicit retile was accepted: no sticky record and no floating
    /// placement remain.
    Retile,
    /// An explicit retile was refused while the sticky reason still blocks
    /// tiling: the record is kept and the window stays floating.
    Refuse,
}

/// The one writer of sticky tiling policy.
///
/// Every caller hands it the item's member entities and one decision; nobody
/// else inserts or removes [`Tiling`]. The placement half of each decision is
/// delegated to [`crate::ecs::placement::apply_placement`], so the sticky record
/// and the [`Floating`] placement cannot disagree: the record is written first
/// (the placement observer reads it to know whether the demotion already owns the
/// effect) and the placement writer states the marker that goes with it.
pub(crate) fn write_decision(
    commands: &mut Commands,
    members: &[Entity],
    decision: TilingDecision,
) {
    match decision {
        TilingDecision::Demote(tiling) => {
            insert_record(commands, members, tiling);
            apply_placement(commands, members, PlacementDecision::Float);
        }
        TilingDecision::Diagnose(tiling) => {
            // The placement is already floating; stating it again is how the
            // writer owns the compatibility bit instead of trusting it.
            insert_record(commands, members, tiling);
            apply_placement(commands, members, PlacementDecision::Float);
        }
        TilingDecision::Retile => {
            for &member in members {
                let Ok(mut entity) = commands.get_entity(member) else {
                    continue;
                };
                entity.remove::<Tiling>();
            }
            apply_placement(commands, members, PlacementDecision::Tile);
        }
        TilingDecision::Refuse => {
            // The record stays: this decision only withdraws the retile request.
            apply_placement(commands, members, PlacementDecision::Float);
        }
    }
}

/// Records the sticky decision on every member, before the placement is written.
fn insert_record(commands: &mut Commands, members: &[Entity], tiling: Tiling) {
    for &member in members {
        let Ok(mut entity) = commands.get_entity(member) else {
            continue;
        };
        entity.insert(tiling);
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::World;

    use super::*;
    use crate::ecs::{Floating, RetilePending};

    fn too_large_horizontal() -> TooLargeAxes {
        TooLargeAxes {
            horizontal: true,
            vertical: false,
        }
    }

    fn strip() -> Entity {
        Entity::PLACEHOLDER
    }

    fn item() -> StackItemId {
        StackItemId(7)
    }

    fn apply(world: &mut World, members: &[Entity], decision: TilingDecision) {
        let members = members.to_vec();
        world
            .run_system_once(move |mut commands: Commands| {
                write_decision(&mut commands, &members, decision);
            })
            .expect("the tiling writer runs");
        world.flush();
    }

    #[test]
    fn a_sticky_record_reports_its_reason_axes_and_phase_from_the_state() {
        let demoted = Tiling::sticky(
            strip(),
            item(),
            TilingState::FloatingTooLarge(too_large_horizontal()),
        )
        .expect("a too-large state is sticky");
        assert_eq!(
            demoted.reason(),
            Some(FloatingReason::TooLarge(too_large_horizontal()))
        );
        assert_eq!(axes_of(demoted.state()), Some(too_large_horizontal()));
        assert_eq!(demoted.diagnostic(), Some(TilingDiagnostic::Unfit));
        assert_eq!(demoted.strip(), strip());
        assert_eq!(demoted.item(), item());

        let recovered = Tiling::sticky(
            strip(),
            item(),
            TilingState::FloatingFitRecovered(FloatingReason::ConstraintConflict),
        )
        .expect("a recovered state is still sticky");
        assert_eq!(recovered.reason(), Some(FloatingReason::ConstraintConflict));
        assert_eq!(axes_of(recovered.state()), None);
        assert_eq!(recovered.diagnostic(), Some(TilingDiagnostic::FitRecovered));
    }

    #[test]
    fn a_tiled_or_pending_state_has_no_sticky_record() {
        for state in [
            TilingState::NewWindow,
            TilingState::PendingSize,
            TilingState::Tiled,
        ] {
            assert_eq!(Tiling::sticky(strip(), item(), state), None);
            assert!(!is_sticky_floating(state));
            assert_eq!(reason_of(state), None);
            assert_eq!(diagnostic_of(state), None);
            assert_eq!(axes_of(state), None);
        }
    }

    #[test]
    fn demotion_writes_the_record_and_the_compatibility_placement_together() {
        let mut world = World::new();
        let member = world.spawn(()).id();
        let tiling = Tiling::sticky(
            strip(),
            item(),
            TilingState::FloatingTooLarge(too_large_horizontal()),
        )
        .expect("sticky");

        apply(&mut world, &[member], TilingDecision::Demote(tiling));

        assert_eq!(world.get::<Tiling>(member), Some(&tiling));
        assert!(world.get::<Floating>(member).is_some());
        assert!(world.get::<RetilePending>(member).is_none());
    }

    #[test]
    fn a_diagnosis_updates_the_record_and_leaves_the_placement_floating() {
        let mut world = World::new();
        let member = world.spawn(()).id();
        let demoted = Tiling::sticky(
            strip(),
            item(),
            TilingState::FloatingTooLarge(too_large_horizontal()),
        )
        .expect("sticky");
        apply(&mut world, &[member], TilingDecision::Demote(demoted));

        let recovered = Tiling::sticky(
            strip(),
            item(),
            TilingState::FloatingFitRecovered(FloatingReason::TooLarge(too_large_horizontal())),
        )
        .expect("sticky");
        apply(&mut world, &[member], TilingDecision::Diagnose(recovered));

        assert_eq!(world.get::<Tiling>(member), Some(&recovered));
        assert_eq!(
            world
                .get::<Tiling>(member)
                .and_then(|tiling| tiling.diagnostic()),
            Some(TilingDiagnostic::FitRecovered)
        );
        assert!(
            world.get::<Floating>(member).is_some(),
            "recovery alone must not re-tile the item (ADR 0024)"
        );
    }

    #[test]
    fn an_accepted_retile_clears_both_the_record_and_the_placement() {
        let mut world = World::new();
        let member = world.spawn(()).id();
        let tiling = Tiling::sticky(
            strip(),
            item(),
            TilingState::FloatingTooLarge(too_large_horizontal()),
        )
        .expect("sticky");
        apply(&mut world, &[member], TilingDecision::Demote(tiling));

        apply(&mut world, &[member], TilingDecision::Retile);

        assert!(world.get::<Tiling>(member).is_none());
        assert!(world.get::<Floating>(member).is_none());
    }

    #[test]
    fn a_refused_retile_keeps_the_record_and_the_floating_placement() {
        let mut world = World::new();
        let member = world.spawn(()).id();
        let tiling = Tiling::sticky(
            strip(),
            item(),
            TilingState::FloatingTooLarge(too_large_horizontal()),
        )
        .expect("sticky");
        apply(&mut world, &[member], TilingDecision::Demote(tiling));
        world
            .entity_mut(member)
            .insert(RetilePending(std::time::Duration::from_secs(5)));

        apply(&mut world, &[member], TilingDecision::Refuse);

        assert_eq!(world.get::<Tiling>(member), Some(&tiling));
        assert!(world.get::<Floating>(member).is_some());
        assert!(world.get::<RetilePending>(member).is_none());
    }
}
