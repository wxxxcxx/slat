mod attributes;
mod controls;
mod element;
mod enhanced_ui_guard;
pub(crate) mod enhanced_ui_report;
mod limits;
mod remote;
#[cfg(test)]
mod tests;
mod window;

pub(crate) use attributes::{
    copy_attribute, frame as element_frame, perform_action, string_attribute, window_id_of,
    window_id_within,
};
#[allow(unused_imports)]
pub(crate) use controls::{
    control_capabilities, control_state, press_control_result, press_window_button, set_boolean,
    set_position, set_size, write_exit_fullscreen, write_fullscreen, write_minimize,
};
pub(crate) use element::{
    AXWindowFacts, WindowElement, accessibility_granted, application_element,
    application_is_hidden_within, default_messaging_timeout, set_application_hidden,
    window_elements, window_elements_within,
};
pub(crate) use enhanced_ui_guard::with_write_suppression as with_enhanced_ui_suppressed;
pub(crate) use enhanced_ui_report::install as install_enhanced_ui_diagnostics;
pub(crate) use limits::{apply_attribute_limits, window_limits_availability};
pub(crate) use remote::{locate_window_remotely, read_off_space_window_facts};
pub(crate) use window::{
    focused_live_window, focused_window_within, is_standard_window, live_window, locate_window,
    read_facts, read_facts_within,
};
