//! Pure column intent and width projection. Native observations never own intent.
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::column_tabs::ColumnMode;
use crate::errors::{Error, Result};

use super::height::HeightPolicy;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ColumnId(pub u64);

impl ColumnId {
    fn allocate() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(
            NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
                .expect("runtime column identity exhausted"),
        )
    }
}

/// Width of a layout slot, including both horizontal padding edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum WidthIntent {
    #[default]
    InheritConfig,
    Absolute(f64),
    ViewportRatio(f64),
}

impl WidthIntent {
    pub fn validate(self) -> Result<()> {
        match self {
            Self::InheritConfig => Ok(()),
            Self::Absolute(value) | Self::ViewportRatio(value)
                if value.is_finite() && value > 0.0 =>
            {
                Ok(())
            }
            _ => Err(Error::InvalidInput(
                "column width must be positive and finite".into(),
            )),
        }
    }
}

/// One column's authored width and height intent: the identity
/// `TabsSelectionState` keys on, both intent revisions, the column's
/// height policy, and the observed width constraints.
///
/// This is the column's *whole* persisted state and it is owned by
/// `Column` -- there is no second container aligned by position, so
/// every structural edit moves the column and its intent together. Per-item
/// height intent (weight, revision, native constraint) is not here: it lives on
/// the `WindowItem` it describes, which is why an item's height state
/// cannot drift from its membership. See ADR 0028.
#[derive(Clone, Debug, PartialEq)]
pub struct ColumnState {
    pub height_revision: u64,
    pub id: ColumnId,
    pub width: WidthIntent,
    pub intent_revision: u64,
    pub restore_width: Option<WidthIntent>,
    /// The mode this column was explicitly pinned to, if any.
    ///
    /// `None` defers to the configured default mode, which may itself derive the
    /// mode from the column's content. The override travels with the column: a
    /// reorder, a move, or a Space handover moves the whole column, and only a
    /// destroyed and rebuilt column starts again without one.
    pub mode_override: Option<ColumnMode>,
    pub(crate) configured_width: Option<WidthIntent>,
    pub(crate) config_source: Option<bevy::ecs::entity::Entity>,
    pub(crate) width_initialized: bool,
    pub(crate) height_policy: HeightPolicy,
    pub(crate) height_policy_initialized: bool,
    /// Authored content extent established from the participating cohort when
    /// the current Custom policy began. Native floors can raise the projected
    /// extent but never rewrite this value; Equalize clears it while Balanced.
    pub(crate) custom_content_height: Option<i32>,
    pub(crate) scroll_offset_y: i32,
    /// Trusted constraints observed from the native window backend.
    pub(crate) native_constraints: Vec<WidthConstraint>,
    /// Constraints supplied through the existing explicit seam. Kept separate
    /// so a disappearing native observation never erases another source.
    pub(crate) constraints: Vec<WidthConstraint>,
}

impl Default for ColumnState {
    fn default() -> Self {
        Self {
            id: ColumnId::allocate(),
            height_revision: 0,
            width: WidthIntent::InheritConfig,
            intent_revision: 0,
            restore_width: None,
            mode_override: None,
            configured_width: None,
            config_source: None,
            width_initialized: false,
            height_policy: HeightPolicy::Balanced,
            height_policy_initialized: false,
            custom_content_height: None,
            scroll_offset_y: 0,
            native_constraints: Vec::new(),
            constraints: Vec::new(),
        }
    }
}

impl ColumnState {
    /// State for the other half of a split column: a fresh identity, this
    /// column's width intent and configuration copied, and no inherited native
    /// observation. Items are not copied -- a structural split moves the items
    /// themselves, so per-item height state never needs to be re-associated.
    pub(crate) fn split(&self) -> Self {
        Self {
            id: ColumnId::allocate(),
            height_revision: self.height_revision,
            width: self.width,
            intent_revision: self.intent_revision,
            restore_width: None,
            // A split's new column is a default column: only the width intent
            // and its configuration travel, never an explicit mode.
            mode_override: None,
            configured_width: self.configured_width,
            config_source: None,
            width_initialized: true,
            height_policy: self.height_policy,
            height_policy_initialized: true,
            custom_content_height: self.custom_content_height,
            scroll_offset_y: 0,
            native_constraints: Vec::new(),
            constraints: Vec::new(),
        }
    }
}

/// Only fresh, trusted independent width intervals belong here. Unsupported
/// discrete or coupled constraints are explicit instead of invented intervals.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    dead_code,
    reason = "trusted constraint adapter seam; unknown native capabilities contribute no interval"
)]
pub enum WidthConstraint {
    Interval {
        min: f64,
        max: f64,
    },
    /// The window declares no size package, so the only width its column may
    /// claim is the one the window already presents (ADR 0032).
    ///
    /// It is a placeholder, not a bound: an explicit width statement for the
    /// column outranks it (ADR 0057). A declared [`Self::Interval`] never does.
    Pinned(f64),
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidthProjectionBlocked {
    UnknownViewport,
    UnknownConfiguration,
    InvalidIntent,
    InvalidConstraint,
    UnsupportedConstraint,
    ConflictingConstraints,
    Unrepresentable,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectiveColumnWidth {
    pub requested: f64,
    pub slot: i32,
    pub constrained: bool,
}

/// Convert a native outer-frame interval into slot coordinates exactly once.
#[allow(
    dead_code,
    reason = "native-to-slot conversion seam for trusted capability adapters"
)]
pub fn native_width_constraint(min: f64, max: f64, padding: f64) -> WidthConstraint {
    if !min.is_finite() || !max.is_finite() || !padding.is_finite() || padding < 0.0 {
        return WidthConstraint::Unsupported;
    }
    let min = (min + 2.0 * padding).max(1.0);
    let max = max + 2.0 * padding;
    if max < min {
        return WidthConstraint::Unsupported;
    }
    WidthConstraint::Interval { min, max }
}

/// Pin a column's slot width to the width its member already presents.
///
/// The `WindowServer` answers "this window declares no constraint package" for
/// some windows, and that answer is permanent while nothing resizes the window.
/// It states no bound, so the projection may not choose a width from it; the only
/// size the column can then claim is the size the window already has. Pinning the
/// interval to that size makes the published slot reproduce the window, and the
/// step that commits it is a reposition rather than a resize (ADR 0032).
///
/// `None` means the observed size is unusable (`0` or negative), which leaves the
/// caller to keep the constraint unsupported rather than invent a pin.
pub fn pinned_width_constraint(points: i32) -> Option<WidthConstraint> {
    (points > 0).then(|| WidthConstraint::Pinned(f64::from(points)))
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::float_cmp,
    reason = "validated rounded integer coordinates are exactly representable as f64"
)]
pub fn project_column_width(
    intent: WidthIntent,
    inherited: WidthIntent,
    viewport: Option<i32>,
    constraints: impl IntoIterator<Item = WidthConstraint>,
) -> std::result::Result<EffectiveColumnWidth, WidthProjectionBlocked> {
    use WidthProjectionBlocked as Blocked;
    // Whether the column itself states a width, rather than falling back to what
    // its configuration inherited. A statement outranks a pinned placeholder; a
    // configuration default does not (ADR 0057).
    let stated = intent != WidthIntent::InheritConfig;
    let intent = if stated { intent } else { inherited };
    intent.validate().map_err(|_| Blocked::InvalidIntent)?;
    let requested = match intent {
        WidthIntent::InheritConfig => return Err(Blocked::UnknownConfiguration),
        WidthIntent::Absolute(width) => width,
        WidthIntent::ViewportRatio(ratio) => {
            ratio
                * f64::from(
                    viewport
                        .filter(|width| *width > 0)
                        .ok_or(Blocked::UnknownViewport)?,
                )
        }
    };
    if !requested.is_finite() || requested.round() < 1.0 || requested.round() > f64::from(i32::MAX)
    {
        return Err(Blocked::Unrepresentable);
    }
    let mut lower = 1.0_f64;
    let mut upper = f64::from(i32::MAX);
    for constraint in constraints {
        match constraint {
            WidthConstraint::Unsupported => return Err(Blocked::UnsupportedConstraint),
            WidthConstraint::Pinned(points) => {
                if !points.is_finite() || points <= 0.0 {
                    return Err(Blocked::InvalidConstraint);
                }
                // The pin only says "reproduce the size this window already
                // presents", so a width the column states for itself replaces
                // it. A declared interval below still has the last word.
                if stated {
                    continue;
                }
                lower = lower.max(points.ceil());
                upper = upper.min(points.floor());
            }
            WidthConstraint::Interval { min, max } => {
                if !min.is_finite() || !max.is_finite() || min <= 0.0 || max < min {
                    return Err(Blocked::InvalidConstraint);
                }
                lower = lower.max(min.ceil());
                upper = upper.min(max.floor());
            }
        }
    }
    if lower > upper {
        return Err(Blocked::ConflictingConstraints);
    }
    let effective = requested.round().clamp(lower, upper);
    Ok(EffectiveColumnWidth {
        requested,
        slot: effective as i32,
        constrained: effective != requested.round(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn constraints_preserve_raw_intent_and_padding_is_applied_once() {
        let intent = WidthIntent::Absolute(800.0);
        let result = project_column_width(
            intent,
            WidthIntent::Absolute(900.0),
            None,
            [native_width_constraint(984.0, 1200.0, 8.0)],
        )
        .unwrap();
        assert_eq!(result.slot, 1000);
        assert!(result.constrained);
        assert_eq!(intent, WidthIntent::Absolute(800.0));
        assert_eq!(
            project_column_width(intent, WidthIntent::Absolute(900.0), None, [])
                .unwrap()
                .slot,
            800
        );
        assert_eq!(
            native_width_constraint(0.0, f64::from(i32::MAX), 8.0),
            WidthConstraint::Interval {
                min: 16.0,
                max: f64::from(i32::MAX) + 16.0,
            }
        );
    }
    #[test]
    fn ratio_is_valid_without_a_viewport_but_projection_is_blocked() {
        let intent = WidthIntent::ViewportRatio(0.5);
        assert!(intent.validate().is_ok());
        assert_eq!(
            project_column_width(intent, intent, None, []),
            Err(WidthProjectionBlocked::UnknownViewport)
        );
        assert_eq!(
            project_column_width(intent, intent, Some(1800), [])
                .unwrap()
                .slot,
            900
        );
    }
    #[test]
    fn incompatible_or_unsupported_constraints_block() {
        let intent = WidthIntent::Absolute(800.0);
        assert_eq!(
            project_column_width(
                intent,
                intent,
                None,
                [
                    WidthConstraint::Interval {
                        min: 1000.0,
                        max: 1200.0
                    },
                    WidthConstraint::Interval {
                        min: 500.0,
                        max: 900.0
                    }
                ]
            ),
            Err(WidthProjectionBlocked::ConflictingConstraints)
        );
        assert_eq!(
            project_column_width(intent, intent, None, [WidthConstraint::Unsupported]),
            Err(WidthProjectionBlocked::UnsupportedConstraint)
        );
    }
    #[test]
    fn inheritance_follows_configuration_but_explicit_equal_width_does_not() {
        for default in [800.0, 900.0] {
            assert_eq!(
                project_column_width(
                    WidthIntent::InheritConfig,
                    WidthIntent::Absolute(default),
                    None,
                    []
                )
                .unwrap()
                .slot,
                crate::util::round_px(default)
            );
            assert_eq!(
                project_column_width(
                    WidthIntent::Absolute(800.0),
                    WidthIntent::Absolute(default),
                    None,
                    []
                )
                .unwrap()
                .slot,
                800
            );
        }
    }
}
