mod backdrop_contract;
mod overlay_contract;
mod overlay_hit;
mod panel_hit;
mod pass_through;
mod pointer;
mod profile_lifecycle;
mod real_daemon;
mod slot_drag;
mod slot_state;
mod split_divider_contract;
mod tree_and_profiles;
mod underlay_contract;

pub(crate) use overlay_contract::verify_overlay_slot_contract;
#[cfg(test)]
pub(crate) use overlay_hit::daemon_overlays_at;
pub(crate) use panel_hit::retry_settled;
pub(crate) use pass_through::probe_native_input_pass_through;
pub(crate) use pointer::{
    center, fact_kind, post_mouse_drag_hold_async, post_mouse_pair_async,
    probe_interactive_latency, probe_mouse_monitors, pump_main_loop, titlebar_point,
};
pub(crate) use real_daemon::probe_split_handle_profile_lifecycle;
pub(crate) use slot_drag::probe_slot_drag_swap;
pub(crate) use split_divider_contract::verify_split_divider_contract;
pub(crate) use tree_and_profiles::{stop_probe_daemon, wait_for_daemon_responsive};
pub(crate) use underlay_contract::verify_underlay_contract;

#[cfg(test)]
mod tests;
