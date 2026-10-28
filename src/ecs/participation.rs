//! What a tracked window is participating in right now, read once.
//!
//! Tiling qualification used to be answered by four readers that each assembled
//! their own booleans from the same components: the render snapshot's
//! `tiling_eligible` flag, `render::item_is_eligible` over that flag, the Tabs
//! runtime's participant gate, and `params::TrackedWindowState`'s
//! `is_tiled`/`is_visible`. A new dimension therefore had to be added in three
//! places, and the three could disagree (ADR 0023's `Unknown` size answer was
//! one flag away from being read as "unbounded").
//!
//! This module is the one read. The orthogonal components stay orthogonal — a
//! window can be floating *and* minimized, parked *and* hidden — but every
//! question asked of them is now derived here by name, from one classification
//! of one fact set:
//!
//! | question | answer |
//! | --- | --- |
//! | is it in tiled placement | [`Participation::is_tiled`] |
//! | is it visible to the tiling view | [`Participation::is_visible`] |
//! | may render project it | [`Participation::tiling_eligible`] |
//! | may it be a Tabs participant | [`Participation::is_tabs_participant`] |
//! | what kind of participation is that | [`Participation::class`] |
//!
//! This is a read projection, not the C3 end state. Since C3-B the sticky
//! diagnosis is the [`crate::ecs::tiling_state::Tiling`] component; this module
//! reads it and never writes it. `Floating` stays the placement fact and a
//! compatibility query bit that [`crate::ecs::placement::apply_placement`] states
//! for every entry point, together with the strip membership it implies
//! (ADR 0041). Entering a strip stays with `layout::enter_layout`, the one
//! structural entry; converging the remaining structural writers is A14, not this
//! module. Nothing here decides, writes, or reconciles state.
//!
//! The two query owners fill [`ParticipationFacts`] from the components they
//! already read — [`super::params::Windows::participation`] for the whole
//! tracked set, and the Tabs command read for the participant gate — and never
//! combine the facts themselves.

use crate::ecs::WindowVisibility;
use crate::ecs::tiling_state::TilingDiagnostic;
use crate::ecs::{NativeWindowSizeRange, Tiling};
use crate::tiling_core::FloatingReason;

/// The native size answer one read observed, kept as evidence.
///
/// A missing or `Unknown` answer is its own variant and is never collapsed into
/// `Unbounded`: no projection may assume an unbounded window from a read it does
/// not have (ADR 0023). `Undeclared` is separate again: the platform answered,
/// but the answer states no bound, so it is reported and never promoted to
/// `Unbounded` (ADR 0032).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SizeEvidence {
    /// No [`NativeWindowSizeRange`] component has been recorded yet.
    Unrecorded,
    /// The recorded answer is `Unknown`: no usable read has been accepted yet.
    Unknown,
    /// macOS declared no maximum (`KnownUnbounded`).
    Unbounded,
    /// macOS stated a bounded interval; the interval itself belongs to the axis
    /// projections, not to participation.
    Bounded,
    /// macOS reported that the window declares no constraint package at all
    /// (`Undeclared`). It is an answer, so it is not `Unknown`, but it states no
    /// bound, so it is not usable evidence either (ADR 0032).
    Undeclared,
}

impl SizeEvidence {
    /// The evidence one read carries. `None` means the component is absent.
    pub(crate) const fn read(range: Option<&NativeWindowSizeRange>) -> Self {
        match range {
            None => Self::Unrecorded,
            Some(NativeWindowSizeRange::Unknown) => Self::Unknown,
            Some(NativeWindowSizeRange::KnownUnbounded) => Self::Unbounded,
            Some(NativeWindowSizeRange::Known(_)) => Self::Bounded,
            Some(NativeWindowSizeRange::Undeclared) => Self::Undeclared,
        }
    }

    /// Whether the answer can support a tiling decision at all. Both `Unknown`
    /// and a missing record keep the item pending; neither is a bound. An
    /// undeclared record is an answer but still states no bound, so it stays
    /// unusable as evidence.
    #[allow(
        dead_code,
        reason = "the only reader is Participation::class, whose caller is the participation fixture suite; no production gate asks whether the evidence is usable yet"
    )]
    pub(crate) const fn is_usable(self) -> bool {
        matches!(self, Self::Unbounded | Self::Bounded)
    }

    /// Whether native evidence is a stable answer instead of an unresolved read.
    /// `Undeclared` is stable even though it supplies no interval: a column can
    /// pin to the window's current frame without guessing (ADR 0032).
    pub(crate) const fn confirms_layout_entry(self) -> bool {
        matches!(self, Self::Unbounded | Self::Bounded | Self::Undeclared)
    }
}

/// Why a tracked window is outside the current tiling view for a platform or
/// lifecycle reason. These are facts, not the floating placement: a parked tile
/// retains its strip membership, and a minimized tiled window is still tiled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(
    dead_code,
    reason = "reported classification has no production consumer yet; src/tests/participation.rs pins every variant so a drift fails a test instead of passing silently"
)]
pub(crate) enum ParticipationExclusion {
    /// [`WindowVisibility`] recorded the window as minimized or hidden.
    NotVisible,
    /// `ParkedTile` parked the tile at a screen edge.
    Parked,
    /// macOS owns the window in a native fullscreen Space.
    NativeFullscreen,
    /// `WindowUnavailable` withdrew the window's native surface.
    Unavailable,
}

/// The coarse classification of one read, for diagnostics and for the tests that
/// pin the retired readers' answers.
///
/// Gates read the boolean predicates on [`Participation`], never this: the class
/// reports the strongest obstruction, so a minimized floating window is reported
/// as `Excluded` even though it is also floating.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(
    dead_code,
    reason = "reported classification has no production consumer yet; src/tests/participation.rs pins every variant so a drift fails a test instead of passing silently"
)]
pub(crate) enum ParticipationClass {
    /// Occupies a strip slot, is visible, carries no demotion, and has usable
    /// native size evidence.
    Tiled,
    /// Outside the tiling layout. `reason` is the sticky diagnosis when tabs
    /// policy recorded one; `diagnostic` says whether it still blocks tiling
    /// (`Unfit`) or has recovered and stays floating until an explicit retile
    /// (ADR 0024).
    Floating {
        /// The recorded sticky reason, absent for a plain floating choice.
        reason: Option<FloatingReason>,
        /// The recorded diagnostic phase, absent for a plain floating choice.
        diagnostic: Option<TilingDiagnostic>,
    },
    /// Placement is not settled: its native size answer is not usable yet, or a
    /// retile is waiting for trustworthy reads.
    Pending {
        /// Whether a `RetilePending` request is waiting.
        retile: bool,
    },
    /// In tiled placement, but outside the current tiling view for a platform
    /// reason.
    Excluded(ParticipationExclusion),
}

/// The facts one read of a tracked window yields.
///
/// Every field is a single observation, never a derived boolean, so a caller
/// cannot accidentally answer a question here that belongs to the classifier.
#[derive(Clone, Copy, Debug)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "five independent observations, not a mode: a window can be floating, parked, unavailable, and waiting for a retile at once"
)]
pub(crate) struct ParticipationFacts<'a> {
    /// The `Floating` placement fact (the CONTEXT "Floating Window").
    pub(crate) floating: bool,
    /// The sticky tiling policy record, with the reason and phase it carries.
    pub(crate) tiling: Option<&'a Tiling>,
    /// Minimized or hidden; independent of tiled/floating placement.
    pub(crate) visibility: Option<&'a WindowVisibility>,
    /// Action-owned parking at a screen edge.
    pub(crate) parked: bool,
    /// macOS has the window in a native fullscreen Space.
    pub(crate) native_fullscreen: bool,
    /// The native surface is unavailable (withdrawn or held provisionally).
    pub(crate) unavailable: bool,
    /// The native size answer, kept as evidence.
    #[allow(
        dead_code,
        reason = "only Participation::class and Participation::size_evidence read this fact; the production gates ask the tiling/Tabs questions and never the size evidence itself"
    )]
    pub(crate) size_evidence: SizeEvidence,
    /// A retile request is waiting for trustworthy reads.
    #[allow(
        dead_code,
        reason = "only Participation::class reads this fact; the Tabs participant gate deliberately ignores a queued retile"
    )]
    pub(crate) retile_pending: bool,
}

/// The one read of what a tracked window is participating in.
///
/// Built from [`ParticipationFacts`] and nothing else; every predicate below is
/// derived from that one classification, so the old readers are now definitions
/// rather than copies.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Participation<'a> {
    facts: ParticipationFacts<'a>,
}

impl<'a> Participation<'a> {
    /// Classifies one fact set. The only constructor.
    pub(crate) const fn from_facts(facts: ParticipationFacts<'a>) -> Self {
        Self { facts }
    }

    /// The `Floating` placement fact, unmodified.
    pub(crate) const fn is_floating(&self) -> bool {
        self.facts.floating
    }

    /// Tiled placement: the window is not marked `Floating`.
    ///
    /// This is exactly the read `TrackedWindowState::is_tiled` used to make. It
    /// is a placement answer, not a permission: a parked or minimized tiled
    /// window is still tiled, and callers that gate work ask [`Self::is_visible`]
    /// or [`Self::class`] as well.
    pub(crate) const fn is_tiled(&self) -> bool {
        !self.facts.floating
    }

    /// Visible to the tiling view: neither minimized/hidden nor parked.
    pub(crate) const fn is_visible(&self) -> bool {
        self.facts.visibility.is_none() && !self.facts.parked
    }

    /// The recorded [`WindowVisibility`], for callers that need the kind.
    pub(crate) const fn visibility(&self) -> Option<&'a WindowVisibility> {
        self.facts.visibility
    }

    /// The native size answer as evidence, never as an assumed bound.
    #[allow(
        dead_code,
        reason = "src/tests/participation.rs pins the evidence each fixture reports; no production caller needs the value itself yet"
    )]
    pub(crate) const fn size_evidence(&self) -> SizeEvidence {
        self.facts.size_evidence
    }

    /// Whether render may project this member inside its item.
    ///
    /// The fact is the sticky record alone: a parked, hidden, or native
    /// fullscreen window keeps its slot and is handled by the projection rules
    /// for those dimensions, not by this flag.
    #[allow(
        dead_code,
        reason = "the render snapshot is a pure stage without world access, so it calls the shared tiling_eligible_of flag instead; src/tests/participation.rs pins that the two answers are equal"
    )]
    pub(crate) const fn tiling_eligible(&self) -> bool {
        tiling_eligible_of(self.facts.tiling.is_some())
    }

    /// Whether this member may be a Stack / Column Tabs participant.
    ///
    /// Tiled placement, visible, not parked, not native fullscreen, and carrying
    /// no sticky demotion. Axis fit against the column viewport is a separate
    /// question the Tabs runtime still asks with the native axis evidence.
    ///
    /// Both current callers (`Windows::participation` for tracked windows and
    /// the Tabs command read) exclude `WindowUnavailable` windows upstream, so
    /// including it here changes no answer; it keeps the projection honest for a
    /// caller that does not.
    pub(crate) const fn is_tabs_participant(&self) -> bool {
        !self.facts.floating
            && !self.facts.native_fullscreen
            && !self.facts.parked
            && self.facts.visibility.is_none()
            && self.facts.tiling.is_none()
            && !self.facts.unavailable
    }

    /// The coarse classification of this read.
    #[allow(
        dead_code,
        reason = "reported classification for diagnostics: src/tests/participation.rs pins every class, and no production gate reads the coarse answer yet"
    )]
    pub(crate) fn class(&self) -> ParticipationClass {
        if self.facts.unavailable {
            return ParticipationClass::Excluded(ParticipationExclusion::Unavailable);
        }
        if self.facts.native_fullscreen {
            return ParticipationClass::Excluded(ParticipationExclusion::NativeFullscreen);
        }
        if self.facts.visibility.is_some() {
            return ParticipationClass::Excluded(ParticipationExclusion::NotVisible);
        }
        if self.facts.parked {
            return ParticipationClass::Excluded(ParticipationExclusion::Parked);
        }
        if self.facts.floating {
            let tiling = self.facts.tiling;
            return ParticipationClass::Floating {
                reason: tiling.and_then(|tiling| tiling.reason()),
                diagnostic: tiling.and_then(|tiling| tiling.diagnostic()),
            };
        }
        if self.facts.retile_pending || !self.facts.size_evidence.is_usable() {
            return ParticipationClass::Pending {
                retile: self.facts.retile_pending,
            };
        }
        ParticipationClass::Tiled
    }
}

/// The single-value decision behind [`Participation::tiling_eligible`] and the
/// render snapshot's `tiling_eligible` flag.
///
/// Render is a pure stage over a per-frame snapshot, so it cannot hold the
/// world read; it shares this decision instead of answering the question again.
pub(crate) const fn tiling_eligible_of(has_sticky_demotion: bool) -> bool {
    !has_sticky_demotion
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> ParticipationFacts<'static> {
        ParticipationFacts {
            floating: false,
            tiling: None,
            visibility: None,
            parked: false,
            native_fullscreen: false,
            unavailable: false,
            size_evidence: SizeEvidence::Unbounded,
            retile_pending: false,
        }
    }

    #[test]
    fn a_plain_tiled_read_is_the_only_tiled_class() {
        let participation = Participation::from_facts(facts());
        assert_eq!(participation.class(), ParticipationClass::Tiled);
        assert!(participation.is_tiled());
        assert!(participation.is_visible());
        assert!(participation.tiling_eligible());
        assert!(participation.is_tabs_participant());
    }

    #[test]
    fn unknown_size_evidence_is_pending_and_never_unbounded() {
        let participation = Participation::from_facts(ParticipationFacts {
            size_evidence: SizeEvidence::read(Some(&NativeWindowSizeRange::Unknown)),
            ..facts()
        });
        assert_eq!(
            participation.size_evidence(),
            SizeEvidence::Unknown,
            "an Unknown answer must stay Unknown"
        );
        assert!(!participation.size_evidence().is_usable());
        assert_eq!(
            participation.class(),
            ParticipationClass::Pending { retile: false }
        );
    }

    #[test]
    fn exclusion_outranks_floating_in_the_reported_class() {
        let visibility = WindowVisibility::Minimized;
        let participation = Participation::from_facts(ParticipationFacts {
            floating: true,
            visibility: Some(&visibility),
            ..facts()
        });
        assert_eq!(
            participation.class(),
            ParticipationClass::Excluded(ParticipationExclusion::NotVisible)
        );
        // The predicates stay orthogonal: the placement fact is unchanged.
        assert!(participation.is_floating());
        assert!(!participation.is_tiled());
        assert!(!participation.is_visible());
    }

    #[test]
    fn the_render_flag_and_the_projection_share_one_decision() {
        let tiling = Tiling::sticky(
            bevy::ecs::entity::Entity::PLACEHOLDER,
            crate::ecs::layout::StackItemId(1),
            crate::tiling_core::TilingState::FloatingConstraintConflict,
        )
        .expect("a constraint conflict is sticky floating");
        let demoted = Participation::from_facts(ParticipationFacts {
            tiling: Some(&tiling),
            ..facts()
        });
        assert_eq!(demoted.tiling_eligible(), tiling_eligible_of(true));
        assert!(!demoted.tiling_eligible());
        assert_eq!(
            Participation::from_facts(facts()).tiling_eligible(),
            tiling_eligible_of(false)
        );
    }
}
