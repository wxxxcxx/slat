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

pub(crate) fn system_probe_window_ids() -> Option<std::collections::BTreeSet<spool_domain::WindowId>>
{
    #[cfg(debug_assertions)]
    {
        let raw = std::env::var("SPOOL_SYSTEM_PROBE_WINDOW_IDS").ok()?;
        let window_ids = raw
            .split(',')
            .filter_map(|value| value.trim().parse::<u32>().ok())
            .map(spool_domain::WindowId)
            .collect::<std::collections::BTreeSet<_>>();
        (!window_ids.is_empty()).then_some(window_ids)
    }
    #[cfg(not(debug_assertions))]
    {
        None
    }
}
