use slat_core::Size;

/// Which source can answer a window's size limits on this host.
///
/// `AXMinSize` / `AXMaxSize` are absent from every macOS 27 window element the
/// AX survey probed (five applications, ten reads per attribute wherever a
/// window was reachable, none among the 28–29 attribute names). Accessibility
/// answers `kAXErrorAttributeUnsupported` (-25205), so the platform adapter
/// learns once per process that those attributes cannot answer, and the
/// WindowServer's own constraint query remains the only source.
///
/// This is a capability fact for diagnostics only. Layout decisions keep using
/// [`WindowLimits`] with its existing `*_known` semantics: an unknown minimum
/// falls back to the live frame as the projection (which can produce a
/// Snapshot Proxy), and an unknown maximum is unbounded for that pass only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WindowLimitsAvailability {
    /// No probe has run yet, or the probe could not conclude.
    #[default]
    Unknown,
    /// Accessibility answered at least one of `AXMinSize` / `AXMaxSize`.
    Accessibility,
    /// Neither attribute is supported; the WindowServer is the only source.
    WindowServerOnly,
}

/// Per-dimension constraint fact.
///
/// `None` is not enough to distinguish "WindowServer has not produced a
/// constraint snapshot yet" from "this application has no bound". The four
/// `*_known` flags on `WindowLimits` make that distinction explicit while
/// keeping the public numeric projection simple.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WindowLimits {
    pub min_width: Option<f64>,
    pub min_height: Option<f64>,
    pub max_width: Option<f64>,
    pub max_height: Option<f64>,
    pub min_width_known: bool,
    pub min_height_known: bool,
    pub max_width_known: bool,
    pub max_height_known: bool,
}

impl WindowLimits {
    /// Convert known binding bounds into core `SizeConstraints`; a single
    /// known axis is reported with `0.0` on the unknown axis, which core treats
    /// as unbounded, and both axes unknown stays `None`.
    pub fn to_core_constraints(self) -> slat_core::SizeConstraints {
        let min = if self.min_width_known || self.min_height_known {
            Some(slat_core::Size::new(
                if self.min_width_known {
                    self.min_width.unwrap_or(0.0)
                } else {
                    0.0
                },
                if self.min_height_known {
                    self.min_height.unwrap_or(0.0)
                } else {
                    0.0
                },
            ))
        } else {
            None
        };
        let max = if self.max_width_known || self.max_height_known {
            Some(slat_core::Size::new(
                if self.max_width_known {
                    self.max_width.unwrap_or(0.0)
                } else {
                    0.0
                },
                if self.max_height_known {
                    self.max_height.unwrap_or(0.0)
                } else {
                    0.0
                },
            ))
        } else {
            None
        };
        slat_core::SizeConstraints { min, max }
    }

    /// All dimensions are definitively unbounded.
    pub const fn unconstrained() -> Self {
        Self {
            min_width: None,
            min_height: None,
            max_width: None,
            max_height: None,
            min_width_known: true,
            min_height_known: true,
            max_width_known: true,
            max_height_known: true,
        }
    }

    /// No constraint snapshot is available yet.
    pub const fn unknown() -> Self {
        Self {
            min_width: None,
            min_height: None,
            max_width: None,
            max_height: None,
            min_width_known: false,
            min_height_known: false,
            max_width_known: false,
            max_height_known: false,
        }
    }

    /// Build limits from optional snapshots. A missing snapshot stays unknown
    /// so containment projects the live frame instead of treating it as zero.
    pub const fn from_sizes(min: Option<Size>, max: Option<Size>) -> Self {
        Self {
            min_width: match min {
                Some(size) => Some(size.width),
                None => None,
            },
            min_height: match min {
                Some(size) => Some(size.height),
                None => None,
            },
            max_width: match max {
                Some(size) => Some(size.width),
                None => None,
            },
            max_height: match max {
                Some(size) => Some(size.height),
                None => None,
            },
            min_width_known: min.is_some(),
            min_height_known: min.is_some(),
            max_width_known: max.is_some(),
            max_height_known: max.is_some(),
        }
    }

    /// Build limits from off-Space facts, falling back to the ordinary reader
    /// only for dimensions those facts do not know.
    pub fn from_off_space_facts(
        facts: &crate::OffSpaceWindowFacts,
        fallback: Result<Self, crate::ReadError>,
    ) -> Self {
        let base = Self::from_sizes(facts.min_size, facts.max_size);
        match fallback {
            Ok(limits) => base.merge_fallback(limits),
            Err(_) => base,
        }
    }

    /// Fill every unknown dimension from `fallback`, keeping known facts.
    pub fn merge_fallback(self, fallback: Self) -> Self {
        Self {
            min_width: if self.min_width_known {
                self.min_width
            } else {
                fallback.min_width
            },
            min_height: if self.min_height_known {
                self.min_height
            } else {
                fallback.min_height
            },
            max_width: if self.max_width_known {
                self.max_width
            } else {
                fallback.max_width
            },
            max_height: if self.max_height_known {
                self.max_height
            } else {
                fallback.max_height
            },
            min_width_known: self.min_width_known || fallback.min_width_known,
            min_height_known: self.min_height_known || fallback.min_height_known,
            max_width_known: self.max_width_known || fallback.max_width_known,
            max_height_known: self.max_height_known || fallback.max_height_known,
        }
    }

    /// Minimum size only when both dimensions are known.
    pub fn min_size(self) -> Option<Size> {
        if !self.min_width_known || !self.min_height_known {
            return None;
        }
        Some(Size::new(self.min_width?, self.min_height?))
    }

    /// Maximum size only when both dimensions are known.
    pub fn max_size(self) -> Option<Size> {
        if !self.max_width_known || !self.max_height_known {
            return None;
        }
        Some(Size::new(self.max_width?, self.max_height?))
    }

    pub const fn all_known(self) -> bool {
        self.min_width_known
            && self.min_height_known
            && self.max_width_known
            && self.max_height_known
    }

    pub const fn any_unknown(self) -> bool {
        !(self.min_width_known
            && self.min_height_known
            && self.max_width_known
            && self.max_height_known)
    }

    pub const fn any_known(self) -> bool {
        self.min_width_known
            || self.min_height_known
            || self.max_width_known
            || self.max_height_known
    }

    /// Merge a newer partial snapshot without letting `unknown` overwrite a
    /// previously known value. Finite bounds win over unbounded bounds because
    /// they are the conservative value for layout convergence.
    pub fn conservative_merge(self, newer: Self) -> Self {
        let (min_width, min_width_known) = merge_minimum(
            self.min_width,
            self.min_width_known,
            newer.min_width,
            newer.min_width_known,
        );
        let (min_height, min_height_known) = merge_minimum(
            self.min_height,
            self.min_height_known,
            newer.min_height,
            newer.min_height_known,
        );
        let (max_width, max_width_known) = merge_maximum(
            self.max_width,
            self.max_width_known,
            newer.max_width,
            newer.max_width_known,
        );
        let (max_height, max_height_known) = merge_maximum(
            self.max_height,
            self.max_height_known,
            newer.max_height,
            newer.max_height_known,
        );
        Self {
            min_width,
            min_height,
            max_width,
            max_height,
            min_width_known,
            min_height_known,
            max_width_known,
            max_height_known,
        }
    }
}

/// Fill missing `min_size` / `max_size` fields from a WindowServer limits read.
pub fn fill_missing_sizes(
    min_size: &mut Option<Size>,
    max_size: &mut Option<Size>,
    limits: WindowLimits,
) {
    if min_size.is_none() {
        *min_size = limits.min_size();
    }
    if max_size.is_none() {
        *max_size = limits.max_size();
    }
}

fn merge_minimum(
    current: Option<f64>,
    current_known: bool,
    newer: Option<f64>,
    newer_known: bool,
) -> (Option<f64>, bool) {
    if !current_known {
        return (newer, newer_known);
    }
    if !newer_known {
        return (current, true);
    }
    match (current, newer) {
        (Some(current), Some(newer)) => (Some(current.max(newer)), true),
        (Some(current), None) => (Some(current), true),
        (None, Some(newer)) => (Some(newer), true),
        (None, None) => (None, true),
    }
}

fn merge_maximum(
    current: Option<f64>,
    current_known: bool,
    newer: Option<f64>,
    newer_known: bool,
) -> (Option<f64>, bool) {
    if !current_known {
        return (newer, newer_known);
    }
    if !newer_known {
        return (current, true);
    }
    match (current, newer) {
        (Some(current), Some(newer)) => (Some(current.min(newer)), true),
        (Some(current), None) => (Some(current), true),
        (None, Some(newer)) => (Some(newer), true),
        (None, None) => (None, true),
    }
}

#[cfg(test)]
mod constraints_tests {
    use super::WindowLimits;
    use slat_core::{Size, SizeConstraints};

    #[test]
    fn unknown_limits_report_no_binding_constraints() {
        assert_eq!(
            WindowLimits::unknown().to_core_constraints(),
            SizeConstraints::default()
        );
    }

    #[test]
    fn partial_known_bounds_preserve_known_axis() {
        let limits = WindowLimits {
            min_width: Some(200.0),
            min_width_known: true,
            min_height: Some(100.0),
            min_height_known: false,
            max_width: None,
            max_width_known: false,
            max_height: None,
            max_height_known: false,
        };
        assert_eq!(
            limits.to_core_constraints(),
            SizeConstraints {
                min: Some(Size::new(200.0, 0.0)),
                max: None,
            }
        );
    }

    #[test]
    fn complete_known_bounds_convert_to_binding_constraints() {
        let limits = WindowLimits {
            min_width: Some(200.0),
            min_height: Some(100.0),
            max_width: Some(800.0),
            max_height: Some(600.0),
            min_width_known: true,
            min_height_known: true,
            max_width_known: true,
            max_height_known: true,
        };
        assert_eq!(
            limits.to_core_constraints(),
            SizeConstraints {
                min: Some(Size::new(200.0, 100.0)),
                max: Some(Size::new(800.0, 600.0)),
            }
        );
    }
}
