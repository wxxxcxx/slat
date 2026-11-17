//! Debug-only deterministic desktop seams shared by startup and engine code.

pub(crate) fn e2e_empty_desktop() -> bool {
    #[cfg(debug_assertions)]
    {
        std::env::var_os("SPOOL_E2E_EMPTY_DESKTOP").is_some_and(|value| value == "1")
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

pub(crate) fn focus_display_probe() -> bool {
    #[cfg(debug_assertions)]
    {
        std::env::var_os("SPOOL_FOCUS_DISPLAY_PROBE").is_some_and(|value| value == "1")
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}
