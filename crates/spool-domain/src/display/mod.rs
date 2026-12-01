//! Display, Space, pointer, and Space-switching read values.

mod ownership;
#[cfg(test)]
mod tests;
mod types;

pub use ownership::{
    current_space_is_fullscreen, geometry_hint_display, owned_current_space, owner_display,
    owner_display_for_any, owner_display_for_any_with_rule, owner_display_with_rule,
    space_is_fullscreen, visible_space_for_window,
};
pub use types::{
    DisplayInfo, OwnedDisplay, OwnerRule, SpaceInfo, SpaceSwitchCommandOutcome, SpaceSwitchOutcome,
};
