//! Pure Space and display target resolution shared by daemon commands.

mod resolve;
#[cfg(test)]
mod tests;
mod types;

pub use resolve::{
    active_display, adjacent_display, adjacent_space, adjacent_space_with_wrap, focus_display,
    resolve_display_target, resolve_space_target, resolve_space_target_from, space_at_index,
    space_strip_ordinal,
};
pub use types::{
    ContainerMoveOutcome, DisplayFocusOutcome, DisplayTarget, ResolvedSpaceTarget, SpaceStep,
    SpaceTarget,
};
