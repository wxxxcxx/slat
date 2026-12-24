//! Stand-in presentation helpers owned by `EngineHost`: controls cluster
//! (buttons + title band + press dispatch + capability reads), backdrop, and
//! session polling. Stand-in lifecycle & Space reconciliation live in
//! `crate::standin_host::StandInHost`.

use super::*;

mod control_grace;
mod controls;
mod controls_actions;
mod controls_dispatch;
mod controls_press;
mod controls_visibility;
mod floating;
mod session_poll;

pub(crate) use control_grace::ControlGrace;
#[cfg(test)]
#[allow(unused_imports)]
pub(in crate::engine_host) use control_grace::PendingControlAction;
pub(super) use controls::{ControlGraceWriter, StandInControlsState};
pub(in crate::engine_host) use controls_dispatch::centered_reveal;
pub(in crate::engine_host) use session_poll::SessionPoll;
