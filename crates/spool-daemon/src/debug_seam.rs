//! Debug-only deterministic desktop seams shared by startup and engine code.

use std::time::Duration;

#[cfg(debug_assertions)]
const ENGINE_LOOP_STALL_ENV: &str = "SPOOL_SYSTEM_PROBE_ENGINE_LOOP_STALL_MS";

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

pub(crate) fn pointer_debug_enabled() -> bool {
    #[cfg(debug_assertions)]
    {
        std::env::var_os("SPOOL_DEBUG_POINTER").is_some()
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
