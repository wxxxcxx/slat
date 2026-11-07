//! One command surface for `LayoutStrip` structural membership.
//!
//! Adding a window to a strip, or removing it, is a structural edit. It used to
//! be a direct `LayoutStrip` call at nineteen production sites (audit A14,
//! `docs/reviews/rule-redundancy-audit-2026-10-27.md`). Each site decided on its
//! own whether a window was entering, leaving, coming back to a remembered slot,
//! or being carried across a Space boundary, and the document that described the
//! arrangement ("structural membership still has two owners") could not be
//! checked against the code at all.
//!
//! This module is that check. Production code states one [`MembershipEdit`] and
//! [`apply`] performs it, so the *reason* for a membership change is part of the
//! call and `rg 'MembershipEdit::'` enumerates every writer. Whole-layout moves
//! are named [`batch`] commands instead of a loop of single-window edits, because
//! a handover carries column identity, column order and item weights that a
//! sequence of `remove`/`append` would discard (ADR 0028).
//!
//! The dimensions beside membership stay separate (ADR 0041, ADR 0042):
//! placement ([`super::Floating`]) owns *whether* a window is a member, the
//! sticky [`super::Tiling`] record owns the policy, [`super::WindowVisibility`]
//! owns platform visibility, and [`super::tiled_visibility::ParkedTile`] owns
//! action parking. Parking writes no membership at all — a parked tile keeps its
//! column and only its target changes (ADR 0025).
//!
//! | Question | Answer |
//! | --- | --- |
//! | does this window belong in the strip? | `Floating` (single writer: `placement`) |
//! | what does it join or leave? | [`MembershipEdit`], this module |
//! | where did it sit before it left? | [`super::PreviousTiledStrip`], written by the caller of [`MembershipEdit::Leave`] |
//! | which column order / identity survives a move? | [`batch`], this module |

use bevy::ecs::change_detection::Mut;
use bevy::ecs::entity::Entity;
use tracing::trace;

use super::layout::{ColumnId, EntryPlacement, LayoutStrip};

/// Why a window stopped being a structural member of a strip.
///
/// The reason is the audit trail, not control flow: [`apply`] behaves the same
/// way for every variant. It exists so "who changed the membership" can be
/// answered by reading the call site instead of reconstructing the transaction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Departure {
    /// The placement fact says the window is outside the layout. This covers a
    /// float command, a capability refusal, and a sticky-policy demotion, because
    /// all three reach the strip through `placement::apply_placement` (ADR 0041).
    Placement,
    /// The platform minimized or hid the window. Its column slot is remembered in
    /// [`super::PreviousTiledStrip`] so a restore can return to it.
    Hidden,
    /// Native fullscreen took the window out of the tiled view, in either
    /// direction of the transition.
    Fullscreen,
    /// Native Space membership no longer lists this strip for the window.
    SpaceChange,
    /// The window entity is going away; there is nothing to remember.
    Retire,
    /// A retile transaction is about to re-enter the same window.
    Retile,
    /// A carried layout for a Space move did not include this member.
    Handover,
}

impl Departure {
    /// The name used in traces when the edit is applied.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Placement => "placement",
            Self::Hidden => "hidden",
            Self::Fullscreen => "fullscreen",
            Self::SpaceChange => "space-change",
            Self::Retire => "retire",
            Self::Retile => "retile",
            Self::Handover => "handover",
        }
    }
}

/// One single-window structural edit of one strip.
///
/// [`apply`] is idempotent for every variant: entering a strip that already holds
/// the window changes nothing, restoring it to the slot it already occupies
/// changes nothing, and leaving a strip that does not hold it changes nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MembershipEdit {
    /// A window joins the layout as a fresh single-window column at an explicit
    /// anchor (ADR 0033). An anchor that no longer resolves degrades to the last
    /// column, which is also the placement for "no anchor".
    Enter {
        entity: Entity,
        placement: EntryPlacement,
    },
    /// A window re-joins the layout at the column index it left
    /// ([`super::PreviousTiledStrip`]). This is the continuity route, not the new
    /// arrival route: the remembered slot decides, never the focus coordinator.
    Restore { entity: Entity, index: usize },
    /// A window stops being a member. `reason` names who decided.
    Leave { entity: Entity, reason: Departure },
}

/// [`MembershipEdit::Enter`] as a value, so naming the reason stays one line at
/// the call site.
pub(crate) const fn enter(entity: Entity, placement: EntryPlacement) -> MembershipEdit {
    MembershipEdit::Enter { entity, placement }
}

/// [`MembershipEdit::Restore`] as a value.
pub(crate) const fn restore(entity: Entity, index: usize) -> MembershipEdit {
    MembershipEdit::Restore { entity, index }
}

/// [`MembershipEdit::Leave`] as a value.
pub(crate) const fn leave(entity: Entity, reason: Departure) -> MembershipEdit {
    MembershipEdit::Leave { entity, reason }
}

/// What one edit did, so a caller can queue a marker without re-reading the
/// strip: `column` for an entering edit, `previous_index` for a leaving one.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct MembershipChange {
    /// Whether the strip's structure actually changed.
    pub(crate) changed: bool,
    /// The column the window is in after an entering edit.
    pub(crate) column: Option<ColumnId>,
    /// The column index the window held before a leaving edit.
    pub(crate) previous_index: Option<usize>,
}

impl MembershipChange {
    const UNCHANGED: Self = Self {
        changed: false,
        column: None,
        previous_index: None,
    };
}

/// Applies one structural edit to one strip.
pub(crate) fn apply(strip: &mut LayoutStrip, edit: MembershipEdit) -> MembershipChange {
    match edit {
        MembershipEdit::Enter { entity, placement } => apply_enter(strip, entity, placement),
        MembershipEdit::Restore { entity, index } => apply_restore(strip, entity, index),
        MembershipEdit::Leave { entity, reason } => apply_leave(strip, entity, reason),
    }
}

fn apply_enter(
    strip: &mut LayoutStrip,
    entity: Entity,
    placement: EntryPlacement,
) -> MembershipChange {
    if let Some(column) = strip.column_id(entity) {
        trace!(%entity, "membership enter: already a member");
        return MembershipChange {
            changed: false,
            column: Some(column),
            previous_index: None,
        };
    }
    let column = match placement {
        EntryPlacement::AfterColumn(anchor) => strip.insert_after(anchor, entity).or_else(|| {
            strip.append(entity);
            strip.column_id(entity)
        }),
        EntryPlacement::LastColumn => {
            strip.append(entity);
            strip.column_id(entity)
        }
    };
    trace!(%entity, ?placement, ?column, "membership enter");
    MembershipChange {
        changed: true,
        column,
        previous_index: None,
    }
}

fn apply_restore(strip: &mut LayoutStrip, entity: Entity, index: usize) -> MembershipChange {
    if let Some(column) = strip.column_id(entity) {
        trace!(%entity, "membership restore: already a member");
        return MembershipChange {
            changed: false,
            column: Some(column),
            previous_index: None,
        };
    }
    strip.insert_at(index, entity);
    trace!(%entity, index, "membership restore");
    MembershipChange {
        changed: true,
        column: strip.column_id(entity),
        previous_index: None,
    }
}

fn apply_leave(strip: &mut LayoutStrip, entity: Entity, reason: Departure) -> MembershipChange {
    let Ok(previous_index) = strip.index_of(entity) else {
        return MembershipChange::UNCHANGED;
    };
    strip.remove(entity);
    trace!(
        %entity,
        previous_index,
        reason = reason.as_str(),
        "membership leave"
    );
    MembershipChange {
        changed: true,
        column: None,
        previous_index: Some(previous_index),
    }
}

/// Removes every `member` from every strip in `strips`.
///
/// One implementation for the "no strip may still reserve a column for this
/// window" consequence, used by the placement writer and by the triggers that
/// see the same fact appear. Returns how many strips changed.
pub(crate) fn leave_everywhere<'a>(
    strips: impl IntoIterator<Item = Mut<'a, LayoutStrip>>,
    members: &[Entity],
    reason: Departure,
) -> usize {
    let mut changed = 0usize;
    for mut strip in strips {
        for member in members {
            changed += usize::from(apply(&mut strip, leave(*member, reason)).changed);
        }
    }
    changed
}

/// Whole-strip structural commands.
///
/// These are not single-window edits and must not be written as a loop of them:
/// each one carries or rebuilds a *layout* (columns, column identity, item
/// weights), which [`MembershipEdit`] deliberately cannot express. Naming them
/// separately keeps the count honest — a Space handover is one command, not an
/// unbounded number of membership writes.
pub(crate) mod batch {
    use std::collections::HashSet;

    use bevy::ecs::entity::Entity;

    use crate::ecs::layout::{Column, ColumnId, LayoutStrip};

    /// A carried column joins the strip with its identity and intent intact
    /// (ADR 0028). `append_column` also drops any existing occurrence of the
    /// column's members first, so adopting the same column twice is idempotent.
    pub(crate) fn adopt_column(strip: &mut LayoutStrip, column: Column) -> ColumnId {
        let id = column.state().id;
        strip.append_column(column);
        id
    }

    /// A carried layout joins the target strip: its columns land in order, and any
    /// member the target already held leaves first so no window is backed twice.
    pub(crate) fn handover(target: &mut LayoutStrip, carried: &mut LayoutStrip) {
        for entity in carried.all_windows() {
            target.remove(entity);
        }
        target.append_strip(carried);
    }

    /// Splits `selected` out of `source`, preserving stacks, native tab groups and
    /// column identity on both sides. The returned strip is the carried layout for
    /// a Space move, a Space destruction, or a transfer between Spaces.
    pub(crate) fn extract(source: &mut LayoutStrip, selected: &HashSet<Entity>) -> LayoutStrip {
        source.take_windows_preserving_layout(selected)
    }

    /// A whole logical item lands as one column: one window is a single-window
    /// item, several are one native tab group (ADR 0026, ADR 0027). Re-grouping
    /// members that are already in the strip keeps their lowest index; a foreign
    /// group lands at the end. Returns the column it landed in.
    pub(crate) fn admit_group(strip: &mut LayoutStrip, group: &[Entity]) -> Option<ColumnId> {
        strip.append_tab_group(group);
        group.iter().find_map(|entity| strip.column_id(*entity))
    }

    /// Reconciles the strip to the windows the platform reports for its Space,
    /// keeping the order of the windows that stay. This is the one command that
    /// may add *and* remove members in one pass, because a native window list is
    /// the authority for the whole strip at that moment.
    pub(crate) fn rebuild(strip: &mut LayoutStrip, present: &[Entity]) -> Rebuild {
        let mut removed = 0usize;
        let mut appended = 0usize;
        for entity in strip.all_windows() {
            if !present.contains(&entity) {
                strip.remove(entity);
                removed += 1;
            }
        }
        for entity in present {
            if !strip.contains(*entity) {
                strip.append(*entity);
                appended += 1;
            }
        }
        Rebuild { removed, appended }
    }

    /// What [`rebuild`] changed.
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    pub(crate) struct Rebuild {
        pub(crate) removed: usize,
        pub(crate) appended: usize,
    }
}
