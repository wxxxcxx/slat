//! Compatibility re-exports: window facts live in `slat-platform-api`.

pub use slat_platform_api::{
    LiveWindow, Window, WindowFilterOptions, WindowLimits, WindowLimitsAvailability,
    WindowSnapshot, contains_point, fill_missing_sizes,
};
