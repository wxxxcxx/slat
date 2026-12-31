//! Constraints learned from a write the application clamped.
//!
//! The platform must not silently deviate from the desired frame, but an
//! application can still refuse a size (for example an AX write larger than
//! its real maximum). The landed frame is then observed as a stable deviation;
//! this cache turns that observation into a binding maximum for future
//! `size_limits` reads so containment can clamp/centre before writing again.

use slat_platform_api::legacy::WindowLimits;
use slat_platform_api::legacy::{Rect, WindowId};
use std::cell::RefCell;
use std::collections::BTreeMap;

const LEARN_TOLERANCE: f64 = 2.0;

thread_local! {
    static LEARNED: RefCell<BTreeMap<WindowId, WindowLimits>> = const { RefCell::new(BTreeMap::new()) };
}

/// Infer a maximum-size constraint from a write whose landed frame is smaller
/// than the requested target on a size axis.
pub(crate) fn infer_limits(requested: Rect, observed: Rect) -> Option<WindowLimits> {
    let width_clamped = observed.size.width + LEARN_TOLERANCE < requested.size.width;
    let height_clamped = observed.size.height + LEARN_TOLERANCE < requested.size.height;
    if !width_clamped && !height_clamped {
        return None;
    }
    Some(WindowLimits {
        min_width: None,
        min_height: None,
        max_width: width_clamped.then_some(observed.size.width),
        max_height: height_clamped.then_some(observed.size.height),
        min_width_known: false,
        min_height_known: false,
        max_width_known: width_clamped,
        max_height_known: height_clamped,
    })
}

pub(crate) fn record(window_id: WindowId, requested: Rect, observed: Rect) {
    let Some(inferred) = infer_limits(requested, observed) else {
        return;
    };
    LEARNED.with(|learned| {
        learned
            .borrow_mut()
            .entry(window_id)
            .and_modify(|existing| {
                *existing = std::mem::take(existing).conservative_merge(inferred);
            })
            .or_insert(inferred);
    });
}

pub(crate) fn apply(window_id: WindowId, limits: WindowLimits) -> WindowLimits {
    LEARNED.with(|learned| match learned.borrow().get(&window_id) {
        Some(learned) => limits.merge_fallback(*learned).conservative_merge(*learned),
        None => limits,
    })
}

#[cfg(test)]
mod tests {
    use super::infer_limits;
    use slat_core::{Size, SizeConstraints};
    use slat_platform_api::legacy::{Rect, WindowLimits};

    #[test]
    fn clamped_landing_learns_binding_max_width() {
        let inferred = infer_limits(
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            Rect::new(0.0, 0.0, 400.0, 800.0),
        )
        .expect("clamped width should infer a constraint");
        assert_eq!(inferred.max_width, Some(400.0));
        assert!(inferred.max_width_known);
        assert!(!inferred.max_height_known);
    }

    #[test]
    fn unclamped_landing_learns_nothing() {
        assert!(
            infer_limits(
                Rect::new(0.0, 0.0, 400.0, 400.0),
                Rect::new(0.0, 0.0, 400.0, 400.0)
            )
            .is_none()
        );
    }

    #[test]
    fn learned_max_is_reported_in_core_constraints() {
        let inferred = infer_limits(
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            Rect::new(0.0, 0.0, 400.0, 800.0),
        )
        .unwrap();
        let merged = WindowLimits::unknown().conservative_merge(inferred);
        assert_eq!(
            merged.to_core_constraints(),
            SizeConstraints {
                min: None,
                max: Some(Size::new(400.0, 0.0)),
            }
        );
    }
}
