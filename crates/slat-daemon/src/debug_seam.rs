//! Debug-only deterministic desktop seams shared by startup and engine code.

use std::time::Duration;

#[cfg(debug_assertions)]
const ENGINE_LOOP_STALL_ENV: &str = "SLAT_SYSTEM_PROBE_ENGINE_LOOP_STALL_MS";

pub(crate) fn e2e_empty_desktop() -> bool {
    #[cfg(debug_assertions)]
    {
        std::env::var_os("SLAT_E2E_EMPTY_DESKTOP").is_some_and(|value| value == "1")
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

#[cfg(debug_assertions)]
pub(crate) fn focus_display_probe() -> bool {
    std::env::var_os("SLAT_FOCUS_DISPLAY_PROBE").is_some_and(|value| value == "1")
}

pub(crate) fn pointer_debug_enabled() -> bool {
    #[cfg(debug_assertions)]
    {
        std::env::var_os("SLAT_DEBUG_POINTER").is_some()
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

pub(crate) fn system_probe_window_ids()
-> Option<std::collections::BTreeSet<slat_platform_api::legacy::WindowId>> {
    #[cfg(debug_assertions)]
    {
        let raw = std::env::var("SLAT_SYSTEM_PROBE_WINDOW_IDS").ok()?;
        let window_ids = raw
            .split(',')
            .filter_map(|value| value.trim().parse::<u32>().ok())
            .map(slat_platform_api::legacy::WindowId)
            .collect::<std::collections::BTreeSet<_>>();
        (!window_ids.is_empty()).then_some(window_ids)
    }
    #[cfg(not(debug_assertions))]
    {
        None
    }
}

/// The probe helper application whose newly created windows a probe case wants
/// the daemon to manage. A window-rule probe has to create its fixture *after*
/// the daemon starts, so its CGWindowID cannot be in the startup id set; the
/// helper pid is the stable thing that can be named up front.
pub(crate) fn system_probe_helper_pid() -> Option<slat_platform_api::legacy::ProcessId> {
    #[cfg(debug_assertions)]
    {
        std::env::var("SLAT_SYSTEM_PROBE_HELPER_PID")
            .ok()?
            .trim()
            .parse::<i32>()
            .ok()
            .map(slat_platform_api::legacy::ProcessId)
    }
    #[cfg(not(debug_assertions))]
    {
        None
    }
}

/// Whether this window belongs to the probe fixture.
///
/// No configured id set means no filter (production and ordinary probes).
/// With one, a window is in scope when its id was named or its pid is the
/// probe helper's.
pub(crate) fn system_probe_allows_window(window: &slat_platform_api::legacy::Window) -> bool {
    let Some(ids) = system_probe_window_ids() else {
        return true;
    };
    ids.contains(&window.id) || system_probe_helper_pid() == Some(window.pid)
}

/// Explicit system-probe injection for exercising overrun accounting against a
/// real debug daemon. Release builds always return `None`.
pub(crate) fn system_probe_engine_loop_stall() -> Option<Duration> {
    #[cfg(debug_assertions)]
    {
        parse_engine_loop_stall(std::env::var(ENGINE_LOOP_STALL_ENV).ok().as_deref())
    }
    #[cfg(not(debug_assertions))]
    {
        None
    }
}

#[cfg(debug_assertions)]
fn parse_engine_loop_stall(raw: Option<&str>) -> Option<Duration> {
    let milliseconds = raw?.trim().parse::<u64>().ok()?;
    (1..=250)
        .contains(&milliseconds)
        .then(|| Duration::from_millis(milliseconds))
}

#[cfg(test)]
mod tests {
    use super::parse_engine_loop_stall;
    use std::time::Duration;

    #[test]
    fn system_probe_engine_loop_stall_is_bounded_and_explicit() {
        assert_eq!(
            parse_engine_loop_stall(Some("40")),
            Some(Duration::from_millis(40))
        );
        assert_eq!(
            parse_engine_loop_stall(Some(" 250 ")),
            Some(Duration::from_millis(250))
        );
        for invalid in [
            None,
            Some(""),
            Some("0"),
            Some("251"),
            Some("-1"),
            Some("4.5"),
        ] {
            assert_eq!(parse_engine_loop_stall(invalid), None, "{invalid:?}");
        }
    }
}
