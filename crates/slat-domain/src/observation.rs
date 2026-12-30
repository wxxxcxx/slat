//! Compatibility re-exports: observation ports live in `slat-platform-api`.

pub use slat_platform_api::{
    FOCUS_CHANGE_DEBOUNCE, PointerEventObserving, StageManagerObservation, StageManagerObserving,
    SystemEvent, SystemEventObserving, WindowFactChange, WindowObservationFailure, WindowObserving,
};
