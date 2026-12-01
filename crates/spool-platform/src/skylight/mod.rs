mod api;
mod dispatch;
mod gesture;
mod iohid;
mod readback;
mod switch;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub(crate) use api::{
    ManagedDisplaySpaces, active_space, constraints, managed_display_spaces, spaces_for_window,
};
pub(crate) use switch::switch_space;
