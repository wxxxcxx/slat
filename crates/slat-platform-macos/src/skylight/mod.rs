mod api;
mod dispatch;
pub(crate) mod gesture;
mod handover_notify;
mod iohid;
mod readback;
mod readback_wait;
pub(crate) mod space_lifecycle;
mod switch;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub(crate) use api::{
    ManagedDisplaySpaces, active_space, constraints, managed_display_spaces, move_window_to_space,
    spaces_for_window,
};
pub(crate) use handover_notify::{HandoverNotify, subscribe as subscribe_handover_notifications};
pub(crate) use switch::switch_space;
