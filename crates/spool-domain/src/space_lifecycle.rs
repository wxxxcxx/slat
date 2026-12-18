//! Space lifecycle outcomes, guards and target resolution.
//!
//! The platform adapters execute the calls; every guard and index question is
//! decided here from the live Space strip so the policy stays pure and
//! deterministic.

use crate::{SpaceId, SpaceInfo, SpaceType};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestroySpaceTarget {
    Current,
    /// A Space named by its system id anywhere on the display.
    SpaceId(SpaceId),
    /// A 1-based position in the display's Space strip.
    Index(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveSpaceTarget {
    Prev,
    Next,
    /// A 1-based destination position in the display's Space strip.
    Index(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateSpaceOutcome {
    Created(SpaceId),
    Unsupported,
    Failed,
}

impl CreateSpaceOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Created(_) => "created",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestroySpaceOutcome {
    Destroyed(SpaceId),
    Refused,
    NotFound,
    Unsupported,
    Failed,
}

impl DestroySpaceOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Destroyed(_) => "destroyed",
            Self::Refused => "refused",
            Self::NotFound => "notFound",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveSpaceOutcome {
    /// `index` is the 1-based destination reported in the RPC response.
    Moved {
        space_id: SpaceId,
        index: usize,
    },
    NoChange(SpaceId),
    Refused,
    OutOfRange,
    Unsupported,
    Failed,
}

impl MoveSpaceOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Moved { .. } => "moved",
            Self::NoChange(_) => "noChange",
            Self::Refused => "refused",
            Self::OutOfRange => "outOfRange",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
        }
    }
}

/// Resolve the destroy target and enforce the desktop guard.
///
/// Returns the target Space and its 0-based strip index. The guard refuses
/// either a non-desktop Space or the display's last desktop Space.
pub fn plan_destroy_space(
    spaces: &[SpaceInfo],
    current_space: Option<SpaceId>,
    target: DestroySpaceTarget,
) -> Result<(SpaceId, usize), DestroySpaceOutcome> {
    let (index, space) = match target {
        DestroySpaceTarget::Current => {
            let current = current_space.ok_or(DestroySpaceOutcome::NotFound)?;
            let (index, space) = locate(spaces, current).ok_or(DestroySpaceOutcome::NotFound)?;
            (index, space)
        }
        DestroySpaceTarget::SpaceId(space_id) => {
            locate(spaces, space_id).ok_or(DestroySpaceOutcome::NotFound)?
        }
        DestroySpaceTarget::Index(position) => {
            let index = position
                .checked_sub(1)
                .ok_or(DestroySpaceOutcome::NotFound)?;
            let space = spaces.get(index).ok_or(DestroySpaceOutcome::NotFound)?;
            (index, space)
        }
    };
    if space.kind != SpaceType::UserDesktop {
        return Err(DestroySpaceOutcome::Refused);
    }
    let desktops = spaces
        .iter()
        .filter(|space| space.kind == SpaceType::UserDesktop)
        .count();
    if desktops <= 1 {
        return Err(DestroySpaceOutcome::Refused);
    }
    Ok((space.id, index))
}

/// Resolve the move target and compute its 0-based destination index.
///
/// Returns the moving current Space and its destination index. Only a desktop
/// Space may move; a destination outside the strip is out of range and the
/// current position is a no-change.
pub fn plan_move_space(
    spaces: &[SpaceInfo],
    current_space: Option<SpaceId>,
    target: MoveSpaceTarget,
) -> Result<(SpaceId, usize), MoveSpaceOutcome> {
    let current = current_space.ok_or(MoveSpaceOutcome::Failed)?;
    let (from, space) = locate(spaces, current).ok_or(MoveSpaceOutcome::Failed)?;
    if space.kind != SpaceType::UserDesktop {
        return Err(MoveSpaceOutcome::Refused);
    }
    let destination = match target {
        MoveSpaceTarget::Prev => from.checked_sub(1).ok_or(MoveSpaceOutcome::OutOfRange)?,
        MoveSpaceTarget::Next => {
            let next = from + 1;
            if next >= spaces.len() {
                return Err(MoveSpaceOutcome::OutOfRange);
            }
            next
        }
        MoveSpaceTarget::Index(position) => {
            let index = position
                .checked_sub(1)
                .ok_or(MoveSpaceOutcome::OutOfRange)?;
            if index >= spaces.len() {
                return Err(MoveSpaceOutcome::OutOfRange);
            }
            index
        }
    };
    if destination == from {
        return Err(MoveSpaceOutcome::NoChange(space.id));
    }
    Ok((space.id, destination))
}

fn locate(spaces: &[SpaceInfo], space_id: SpaceId) -> Option<(usize, &SpaceInfo)> {
    spaces
        .iter()
        .enumerate()
        .find(|(_, space)| space.id == space_id)
}
