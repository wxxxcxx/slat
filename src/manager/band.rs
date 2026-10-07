//! The one rule that turns a display's menu-bar observations into a band height.
//!
//! Both the ECS layout side and the Bar's own fallback resolve the band here, so
//! one screen cannot answer two different "usable top" values. The function is
//! pure: it takes whatever was observed and returns logical points, unclamped.

/// The top-edge observations a menu-bar band can be composed from.
///
/// Each source is optional because it may be absent or unreadable on a given
/// screen. Absent and non-finite values are ignored by [`menu_band_points`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BandObservation {
    /// `SLSGetDisplayMenubarHeight`, in logical points.
    pub system: Option<f64>,
    /// The Cocoa `frame − visibleFrame` top inset, in logical points. The ECS
    /// side carries its own observation; the Bar's fallback supplies it here.
    pub top_inset: Option<f64>,
    /// The safe-area top inset (the Notch), in logical points.
    pub safe_top: Option<f64>,
    /// A configured override, in logical points. Replaces, never adds.
    pub override_points: Option<f64>,
    /// The value to fall back to when no positive band is observed. Read only
    /// when the composed band is not positive.
    pub unobserved_floor: Option<f64>,
}

/// The one composition rule. Returns logical points, unclamped.
///
/// A finite override replaces the observed reservation; otherwise the largest
/// finite reservation wins, and the safe-area top is a floor either way. A band
/// that is not positive falls back to the floor. Absent and non-finite values
/// are ignored. Pure: no logging, no side effects.
#[must_use]
pub fn menu_band_points(observed: BandObservation) -> f64 {
    let finite = |value: Option<f64>| value.filter(|value| value.is_finite());
    let system = finite(observed.system);
    let top_inset = finite(observed.top_inset);
    let safe_top = finite(observed.safe_top);
    let override_points = finite(observed.override_points);
    let safe_floor = safe_top.unwrap_or(0.0).max(0.0);

    let reserved = [system, top_inset, safe_top]
        .into_iter()
        .flatten()
        .fold(0.0_f64, f64::max);

    let band = match override_points {
        Some(override_points) => override_points.max(safe_floor),
        None => reserved.max(safe_floor),
    };

    if band > 0.0 {
        band
    } else {
        finite(observed.unobserved_floor)
            .filter(|floor| *floor >= 0.0)
            .unwrap_or(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observation(
        system: Option<f64>,
        top_inset: Option<f64>,
        safe_top: Option<f64>,
        override_points: Option<f64>,
        floor: Option<f64>,
    ) -> BandObservation {
        BandObservation {
            system,
            top_inset,
            safe_top,
            override_points,
            unobserved_floor: floor,
        }
    }

    /// AC-5: the layout path returns the exact observed band, never clamped.
    #[test]
    fn the_layout_composition_never_clamps() {
        assert!(
            (menu_band_points(observation(None, None, Some(38.0), Some(10.0), None)) - 38.0).abs()
                < f64::EPSILON
        );
        assert!(
            (menu_band_points(observation(Some(24.0), None, Some(0.0), Some(10.0), None)) - 10.0)
                .abs()
                < f64::EPSILON
        );
        assert!(
            (menu_band_points(observation(Some(24.0), None, Some(0.0), None, None)) - 24.0).abs()
                < f64::EPSILON
        );
        assert!(menu_band_points(observation(None, None, None, None, None)).abs() < f64::EPSILON);
        assert!(
            (menu_band_points(observation(Some(70.0), None, None, None, None)) - 70.0).abs()
                < f64::EPSILON
        );
        assert!(
            (menu_band_points(observation(Some(12.0), None, None, None, None)) - 12.0).abs()
                < f64::EPSILON
        );
    }

    /// AC-7: totality over the value domain, and the floor's deliberate step.
    #[test]
    fn totality_and_the_floor_step() {
        assert!(menu_band_points(BandObservation::default()).abs() < f64::EPSILON);
        assert!(
            (menu_band_points(observation(None, None, None, None, Some(22.0))) - 22.0).abs()
                < f64::EPSILON
        );
        // A non-finite source is absent, not zero: the floor still applies.
        assert!(
            (menu_band_points(observation(Some(f64::NAN), None, None, None, Some(22.0))) - 22.0)
                .abs()
                < f64::EPSILON
        );
        assert!(
            (menu_band_points(observation(Some(30.0), None, Some(37.0), None, None)) - 37.0).abs()
                < f64::EPSILON
        );
        assert!(
            (menu_band_points(observation(None, None, Some(37.0), Some(50.0), None)) - 50.0).abs()
                < f64::EPSILON
        );
        assert!(
            (menu_band_points(observation(None, None, Some(60.0), Some(50.0), None)) - 60.0).abs()
                < f64::EPSILON
        );
        // The floor only acts on the `band <= 0` branch: a step, not a floor.
        let at_zero = observation(None, Some(0.0), Some(0.0), None, Some(22.0));
        let at_one = observation(None, Some(1.0), Some(0.0), None, Some(22.0));
        assert!((menu_band_points(at_zero) - 22.0).abs() < f64::EPSILON);
        assert!((menu_band_points(at_one) - 1.0).abs() < f64::EPSILON);
    }

    /// The safe-area top is a floor and never a cap, and the result is never
    /// negative (I1).
    #[test]
    fn the_safe_area_top_is_a_floor_and_the_result_is_never_negative() {
        for safe_top in [0.0, 17.0, 37.0, 70.0] {
            let band = menu_band_points(observation(None, None, Some(safe_top), None, None));
            assert!(band >= safe_top - f64::EPSILON, "safe_top {safe_top}");
            assert!(band >= 0.0);
        }
        assert!(menu_band_points(observation(Some(-40.0), None, Some(0.0), None, None)) >= 0.0);
    }
}
