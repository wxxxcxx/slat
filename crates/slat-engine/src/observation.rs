//! Observation payloads map to the engine's reconcile dirty reasons.

use crate::reconcile::DirtyReason;
use slat_platform_api::{SystemEvent, WindowFactChange};

/// Maps an observation payload to the reconcile reason it marks dirty.
pub trait ObservationDirtyReason {
    fn dirty_reason(self) -> DirtyReason;
}

impl ObservationDirtyReason for WindowFactChange {
    fn dirty_reason(self) -> DirtyReason {
        match self {
            Self::Appeared(_) => DirtyReason::WindowAppeared,
            Self::Moved(_) => DirtyReason::WindowMoved,
            Self::Resized(_) => DirtyReason::WindowResized,
            Self::Minimized(_) => DirtyReason::WindowMinimized,
            Self::Restored(_) => DirtyReason::WindowRestored,
            Self::Vanished(_) => DirtyReason::WindowVanished,
        }
    }
}

impl ObservationDirtyReason for SystemEvent {
    fn dirty_reason(self) -> DirtyReason {
        match self {
            Self::ApplicationActivated(_) => DirtyReason::ApplicationActivated,
            Self::ApplicationLaunched(_) => DirtyReason::ApplicationLaunched,
            Self::ApplicationTerminated(_) => DirtyReason::ApplicationTerminated,
            Self::ApplicationHidden => DirtyReason::ApplicationHidden,
            Self::ApplicationUnhidden => DirtyReason::ApplicationUnhidden,
            Self::SpaceChanged => DirtyReason::SpaceChanged,
            Self::DisplaysChanged => DirtyReason::DisplaysChanged,
            Self::FocusChanged(_) => DirtyReason::FocusChanged,
            // The engine intercepts these before marking dirty: an unpaired
            // half must not schedule a reflow. The mapping is only the
            // trait-total fallback.
            Self::SpaceSurfaceJoined { .. } | Self::SpaceSurfaceLeft { .. } => {
                DirtyReason::SpaceChanged
            }
        }
    }
}
