//! Stand-in presentation: the controls cluster (buttons + title band + press
//! dispatch + capability reads) and the stand-in space reconciler. Folder
//! split of the former `standin_controls.rs` / `standin_space.rs` modules.

use super::*;

mod control_grace;
mod controls;
mod controls_actions;
mod controls_dispatch;
mod controls_press;
mod controls_visibility;
mod floating;
mod session_poll;
mod space;
mod space_rebuild;
mod space_recover;

pub(crate) use control_grace::ControlGrace;
#[cfg(test)]
#[allow(unused_imports)]
pub(in crate::engine_host) use control_grace::PendingControlAction;
pub(super) use controls::{ControlGraceWriter, StandInControlsState};
pub(in crate::engine_host) use controls_dispatch::centered_reveal;
pub(in crate::engine_host) use session_poll::SessionPoll;
pub(crate) use space::StandInSpaceReconciler;
