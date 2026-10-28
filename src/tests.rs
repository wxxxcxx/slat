mod active_display_owner;
mod active_workspace_owner;
mod click_reveal;
mod column_intent;
mod column_mode;
mod column_tabs_click;
mod column_tabs_sidebar;
mod command_admission;
mod command_dispatch;
mod command_execution;
mod cross_display_focus;
mod display;
mod display_commands;
mod exit_restore;
mod floating_windows;
mod focus_read_path;
mod focus_source;
mod harness;
mod height_intent;
mod height_membership;
mod hidden_space_layout;
mod independent_windows;
mod interaction;
#[cfg(feature = "lua")]
mod layout_ops;
mod layout_strip;
mod logical_window_items;
mod membership;
mod mocks;
mod native_focus;
mod native_move;
mod native_range_bootstrap;
mod native_space_projection;
mod native_tabs;
mod navigation;
mod participation;
mod pending_navigation;
mod placement;
mod presentation_hold;
mod reveal_target;
mod screen_id_mapping;
mod selected_tab;
mod space_handover_intake;
mod space_pairing;
mod stacking;
mod state;
mod tiled_visibility;
mod tiling;
mod unknown_member_layout;
mod window_frame_architecture;
mod window_insertion;
mod window_policy;
mod window_state_sync;

pub(crate) use harness::*;
pub(crate) use mocks::*;
pub(crate) use selected_tab::divergent_harness;

pub(crate) const TEST_PROCESS_ID: i32 = 1;
pub(crate) const TEST_DISPLAY_ID: u32 = 1;
pub(crate) const TEST_WORKSPACE_ID: u64 = 2;
pub(crate) const TEST_DISPLAY_WIDTH: i32 = 1024;
pub(crate) const TEST_DISPLAY_HEIGHT: i32 = 768;

pub(crate) const EXT_DISPLAY_ID: u32 = 2;
pub(crate) const EXT_WORKSPACE_ID: u64 = 20;
pub(crate) const EXT_DISPLAY_WIDTH: i32 = 1920;
pub(crate) const EXT_DISPLAY_HEIGHT: i32 = 1200;

pub(crate) const TEST_MENUBAR_HEIGHT: i32 = 20;
pub(crate) const TEST_WINDOW_WIDTH: i32 = 400;
pub(crate) const TEST_WINDOW_HEIGHT: i32 = 1000;
/// Padding the harness gives a window whose rules ask for the default gap. The
/// window's reported frame is the native one grown by this on every edge, so
/// tests that build window geometry by hand need it to state what they mean.
pub(crate) const TEST_WINDOW_HORIZONTAL_PADDING: i32 = 2;

#[allow(unused_imports)]
use crate::events::Event;
#[allow(unused_imports)]
use crate::manager::Window;
#[allow(unused_imports)]
use crate::platform::WorkspaceId;
