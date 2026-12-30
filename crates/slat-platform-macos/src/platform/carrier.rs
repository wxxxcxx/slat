//! Exact placement, declaration-idempotence and stand-in carrier selection.
//!
//! The engine owns convergence; this state is the implementation package's
//! record of what it last wrote for a handle and which carrier (the real
//! window or a Slat-owned stand-in) currently presents it.

use slat_core::{Rect, SizeConstraints};
use slat_platform_api::{Phase, PlaceKind, PlatformWindow};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CarrierState {
    Real,
    Proxy(Rect),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TrackedWindow {
    last_request: Option<(Rect, Phase, PlaceKind)>,
    carrier: CarrierState,
    hidden: bool,
}

impl Default for TrackedWindow {
    fn default() -> Self {
        Self {
            last_request: None,
            carrier: CarrierState::Real,
            hidden: false,
        }
    }
}

/// What the platform must do for one `place` request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PlaceDisposition {
    /// Same target and phase as the previous request, unless drift invalidated
    /// it: declarative idempotence, no write and no restarted transition.
    NoOp,
    /// Write the exact frame to the real window.
    WriteReal(Rect),
    /// The frame is smaller than the real window's binding minimum: park the
    /// real window and present the stand-in at `frame`. `already_presented`
    /// means only the stand-in's frame needs updating.
    PresentProxy {
        frame: Rect,
        already_presented: bool,
    },
}

#[derive(Debug, Default)]
pub(crate) struct PlacementCarrier {
    windows: BTreeMap<PlatformWindow, TrackedWindow>,
}

impl PlacementCarrier {
    /// Decide one placement from the request and the window's binding
    /// constraints. `place` is declarative: a repeated target, phase and
    /// write kind is a no-op until an observed drift clears the cache; a park
    /// or unpark leg at the same frame still writes with its own contract.
    pub(crate) fn place(
        &mut self,
        window: PlatformWindow,
        frame: Rect,
        phase: Phase,
        kind: PlaceKind,
        constraints: SizeConstraints,
    ) -> PlaceDisposition {
        let entry = self.windows.entry(window).or_default();
        entry.hidden = false;
        let request = (frame, phase, kind);
        if entry.last_request == Some(request) {
            return PlaceDisposition::NoOp;
        }
        entry.last_request = Some(request);
        if frame_below_min(frame, constraints) {
            let already_presented = matches!(entry.carrier, CarrierState::Proxy(_));
            entry.carrier = CarrierState::Proxy(frame);
            PlaceDisposition::PresentProxy {
                frame,
                already_presented,
            }
        } else {
            entry.carrier = CarrierState::Real;
            PlaceDisposition::WriteReal(frame)
        }
    }

    /// The stand-in could not be presented: fall back to the real window.
    pub(crate) fn fallback_real(&mut self, window: PlatformWindow, frame: Rect) {
        let entry = self.windows.entry(window).or_default();
        entry.carrier = CarrierState::Real;
        entry.last_request = Some((frame, Phase::Arrived, PlaceKind::Place));
    }

    /// The actual visible frame for one handle: the stand-in frame while a
    /// proxy is presented, `None` while hidden or invisible, otherwise the
    /// real window's observed frame. An observed frame that differs from the
    /// last placement clears declarative idempotence so a re-place writes.
    pub(crate) fn visible_frame(
        &mut self,
        window: PlatformWindow,
        real: Option<Rect>,
    ) -> Option<Rect> {
        let entry = self.windows.entry(window).or_default();
        if entry.hidden {
            return None;
        }
        if let CarrierState::Proxy(frame) = entry.carrier {
            return Some(frame);
        }
        if let (Some(observed), Some((requested, _, _))) = (real, entry.last_request)
            && !frames_close(observed, requested)
        {
            entry.last_request = None;
        }
        real
    }

    /// `hide` parks the window internally and reports whether a stand-in must
    /// be dismissed with it.
    pub(crate) fn hide(&mut self, window: PlatformWindow) -> bool {
        let entry = self.windows.entry(window).or_default();
        let had_proxy = matches!(entry.carrier, CarrierState::Proxy(_));
        entry.hidden = true;
        entry.carrier = CarrierState::Real;
        entry.last_request = None;
        had_proxy
    }

    /// `show` returns the handle to the real window carrier.
    pub(crate) fn show(&mut self, window: PlatformWindow, _frame: Rect) -> bool {
        let entry = self.windows.entry(window).or_default();
        let had_proxy = matches!(entry.carrier, CarrierState::Proxy(_));
        entry.hidden = false;
        entry.carrier = CarrierState::Real;
        entry.last_request = None;
        had_proxy
    }

    /// The last frame requested for one handle, used by `hide` to park with
    /// the window's own size.
    pub(crate) fn last_frame(&self, window: PlatformWindow) -> Option<Rect> {
        self.windows
            .get(&window)
            .and_then(|entry| entry.last_request)
            .map(|(frame, _, _)| frame)
    }
}

fn frame_below_min(frame: Rect, constraints: SizeConstraints) -> bool {
    constraints.min.is_some_and(|min| {
        (min.width > 0.0 && frame.size.width < min.width)
            || (min.height > 0.0 && frame.size.height < min.height)
    })
}

fn frames_close(lhs: Rect, rhs: Rect) -> bool {
    (lhs.origin.x - rhs.origin.x).abs() <= 1.0
        && (lhs.origin.y - rhs.origin.y).abs() <= 1.0
        && (lhs.size.width - rhs.size.width).abs() <= 2.0
        && (lhs.size.height - rhs.size.height).abs() <= 2.0
}

#[cfg(test)]
mod tests {
    use super::{CarrierState, PlaceDisposition, PlacementCarrier};
    use slat_core::{Rect, Size, SizeConstraints};
    use slat_platform_api::{Phase, PlaceKind, PlatformWindow};

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }

    fn win(id: u64) -> PlatformWindow {
        PlatformWindow::from_raw_parts(id, 1)
    }

    fn min(w: f64, h: f64) -> SizeConstraints {
        SizeConstraints {
            min: Some(Size::new(w, h)),
            max: None,
        }
    }

    #[test]
    fn place_writes_the_exact_frame_and_same_target_phase_is_a_noop() {
        let mut carrier = PlacementCarrier::default();
        let handle = win(1);
        let frame = rect(10.0, 20.0, 300.0, 200.0);
        assert_eq!(
            carrier.place(
                handle,
                frame,
                Phase::Arrived,
                PlaceKind::Place,
                SizeConstraints::default()
            ),
            PlaceDisposition::WriteReal(frame)
        );
        assert_eq!(
            carrier.place(
                handle,
                frame,
                Phase::Arrived,
                PlaceKind::Place,
                SizeConstraints::default()
            ),
            PlaceDisposition::NoOp
        );
        assert_eq!(
            carrier.visible_frame(handle, Some(rect(12.0, 20.0, 300.0, 200.0))),
            Some(rect(12.0, 20.0, 300.0, 200.0))
        );
        // The observed drift invalidated idempotence: the same request writes.
        assert_eq!(
            carrier.place(
                handle,
                frame,
                Phase::Arrived,
                PlaceKind::Place,
                SizeConstraints::default()
            ),
            PlaceDisposition::WriteReal(frame)
        );
    }

    #[test]
    fn park_and_place_at_the_same_frame_are_distinct_writes() {
        let mut carrier = PlacementCarrier::default();
        let handle = win(4);
        let frame = rect(10.0, 20.0, 300.0, 200.0);
        assert_eq!(
            carrier.place(
                handle,
                frame,
                Phase::Arrived,
                PlaceKind::Park,
                SizeConstraints::default()
            ),
            PlaceDisposition::WriteReal(frame)
        );
        assert_eq!(
            carrier.place(
                handle,
                frame,
                Phase::Arrived,
                PlaceKind::Unpark,
                SizeConstraints::default()
            ),
            PlaceDisposition::WriteReal(frame),
            "a change of write contract writes even at the same frame"
        );
    }

    #[test]
    fn a_frame_below_the_real_minimum_presents_the_standin_at_that_exact_frame() {
        let mut carrier = PlacementCarrier::default();
        let handle = win(2);
        let slot = rect(100.0, 100.0, 120.0, 120.0);
        assert_eq!(
            carrier.place(
                handle,
                slot,
                Phase::Arrived,
                PlaceKind::Place,
                min(400.0, 300.0)
            ),
            PlaceDisposition::PresentProxy {
                frame: slot,
                already_presented: false,
            }
        );
        // The real window's own frame never leaks through: the visible frame
        // is the stand-in at the exact requested frame.
        assert_eq!(
            carrier.visible_frame(handle, Some(rect(0.0, 0.0, 400.0, 300.0))),
            Some(slot)
        );
        assert_eq!(carrier.windows[&handle].carrier, CarrierState::Proxy(slot));
        // A retarget still below the minimum updates the proxy frame.
        let moved = rect(140.0, 100.0, 120.0, 120.0);
        assert_eq!(
            carrier.place(
                handle,
                moved,
                Phase::Moving,
                PlaceKind::Place,
                min(400.0, 300.0)
            ),
            PlaceDisposition::PresentProxy {
                frame: moved,
                already_presented: true,
            }
        );
        assert_eq!(
            carrier.visible_frame(handle, Some(rect(0.0, 0.0, 400.0, 300.0))),
            Some(moved)
        );
    }

    #[test]
    fn hidden_reports_no_visible_frame_and_show_returns_to_the_real_carrier() {
        let mut carrier = PlacementCarrier::default();
        let handle = win(3);
        let frame = rect(0.0, 0.0, 300.0, 200.0);
        carrier.place(
            handle,
            frame,
            Phase::Arrived,
            PlaceKind::Place,
            min(400.0, 300.0),
        );
        assert!(carrier.hide(handle), "a stand-in was presented");
        assert_eq!(carrier.visible_frame(handle, Some(frame)), None);
        assert!(!carrier.show(handle, frame));
        assert_eq!(carrier.visible_frame(handle, Some(frame)), Some(frame));
    }
}
