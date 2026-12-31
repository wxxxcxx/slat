//! Timer-inventory guard for the implementation package.

#[test]
fn impl_timer_inventory_has_no_time_driven_core_animation_or_sleep_loops() {
    let watched = [
        (
            "system_standin/snapshot_buffer.rs",
            include_str!("system_standin/snapshot_buffer.rs"),
        ),
        (
            "system_standin/fade.rs",
            include_str!("system_standin/fade.rs"),
        ),
        ("toast/registry.rs", include_str!("toast/registry.rs")),
        ("toast/style.rs", include_str!("toast/style.rs")),
        ("underlay/panel.rs", include_str!("underlay/panel.rs")),
        ("underlay/animate.rs", include_str!("underlay/animate.rs")),
        (
            "system_focus_source.rs",
            include_str!("system_focus_source.rs"),
        ),
        ("tick.rs", include_str!("tick.rs")),
        ("skylight/switch.rs", include_str!("skylight/switch.rs")),
        ("skylight/gesture.rs", include_str!("skylight/gesture.rs")),
        (
            "skylight/space_lifecycle/mod.rs",
            include_str!("skylight/space_lifecycle/mod.rs"),
        ),
        (
            "skylight/readback_wait.rs",
            include_str!("skylight/readback_wait.rs"),
        ),
    ];
    for (name, source) in watched {
        let production = source
            .split("#[cfg(test)]")
            .next()
            .expect("split yields production source");
        for token in [
            "NSAnimationContext",
            "CAAnimationDelegate",
            "CABasicAnimation",
            "CAAnimationGroup",
            ".animator()",
            "dispatch_after",
            "std::thread::sleep",
            "thread::sleep(",
            "setCompletionBlock",
        ] {
            assert!(
                !production.contains(token),
                "{name} contains forbidden timer token: {token}"
            );
        }
    }
}

#[cfg(test)]
mod pacer_tests {
    use crate::skylight::gesture::StretchPacer;
    use std::time::{Duration, Instant};

    #[test]
    fn stretch_pacer_waits_are_driven_by_injected_time() {
        let start = Instant::now();
        fn first_nonzero_wait(start: Instant, delta: isize, now: Instant) -> Duration {
            let mut pacer = StretchPacer::new(delta, 160, start);
            loop {
                let wait = pacer.wait_before_next(now).expect("groups remain");
                if !wait.is_zero() {
                    return wait;
                }
            }
        }
        let fresh = first_nonzero_wait(start, 2, start);
        assert!(fresh > Duration::ZERO);
        let mut late = StretchPacer::new(2, 160, start);
        let waits: Vec<Duration> =
            std::iter::from_fn(|| late.wait_before_next(start + Duration::from_secs(2))).collect();
        assert!(!waits.is_empty());
        assert!(waits.iter().all(|wait| wait.is_zero()));
    }
}
