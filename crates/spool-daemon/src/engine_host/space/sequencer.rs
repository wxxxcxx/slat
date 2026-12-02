use super::*;

/// The daemon's Space Switch sequencer (ADR-0039): the configured transport,
/// the daemon's override slot shared with the tap callback and the engine
/// loop, and this process's own still-unconfirmed in-flight transition.
#[derive(Debug, Clone)]
pub(in crate::engine_host) struct SpaceSwitchSequencer {
    /// The configured Space Switch transition mode, passed to the platform at
    /// every switch entry point.
    pub(in crate::engine_host) animation: SpaceSwitchAnimation,
    /// The configured stretch duration in milliseconds, passed alongside the
    /// mode for the `stretch` transport.
    pub(in crate::engine_host) stretch_duration_ms: u32,
    /// The daemon's override slot for Space-switch hotkeys (latest target
    /// wins, ADR-0039 third revision), shared with the tap callback and the
    /// engine loop. Read-only from the host: the switch tail consults it to
    /// decide whether a newer, different target is waiting, and skips the
    /// layout/activation tail for a Space the user is already leaving. The
    /// engine loop owns taking and clearing the slot.
    pub(in crate::engine_host) pending_switch_slot: Option<Rc<RefCell<Option<KeyBinding>>>>,
    /// The target of this process's own still-unconfirmed in-flight Space
    /// transition, set when a switch's readback is cut short by a newer
    /// request (ADR-0039 third revision). The next switch chains its gesture
    /// steps from this target — the gesture transport is step-relative and
    /// the live current Space still reads as the pre-transition value until
    /// the transition lands. Consumed by the next `switch_space` call;
    /// cleared when a switch confirms, fails after its full budget, or the
    /// display is already confirmed at the target.
    pub(in crate::engine_host) in_flight_switch_target: Option<SpaceId>,
}

impl SpaceSwitchSequencer {
    pub(in crate::engine_host) fn new(
        animation: SpaceSwitchAnimation,
        stretch_duration_ms: u32,
    ) -> Self {
        Self {
            animation,
            stretch_duration_ms,
            pending_switch_slot: None,
            in_flight_switch_target: None,
        }
    }
}
