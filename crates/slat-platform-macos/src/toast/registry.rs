//! The Toast registry: owns the active notification cards on one display's
//! resident Toast window.
//!
//! - High-frequency `Info` status hints replace the previous `Info` toast
//!   in-place so rapid Space/ratio switches never spam the screen.
//! - `Success`, `Warning`, and `Error` notifications overlap on top of older
//!   cards with a small vertical offset (up to [`crate::presentation_specs::TOAST_MAX_STACK`])
//!   so an error/warning is not immediately evicted by a casual Space switch.
//! - Each card's lifetime is sampled from the single tick: `advance(now)`
//!   writes the card's pose and removes it when the lifetime ends, leaving an
//!   idle Toast window completely empty with zero timers or delegates.

use super::card::build_toast_card;
use super::style::{CardPose, card_pose};
use crate::overlay::engine_layer_frame;
use crate::presentation_specs::TOAST_MAX_STACK;
use crate::presentation_specs::toast::{
    card_size, lifetime_seconds, stack_offset_for, toast_rect_for,
};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::NSView;
use objc2_core_foundation::CGPoint;
use objc2_quartz_core::{CALayer, CATransform3D};
use slat_platform_api::legacy::{Rect, Size};
use slat_platform_api::{ToastSpec, ToastText};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// One in-flight Toast card (or layer-only test entry).
struct Toast {
    sequence: u64,
    replaces_in_place: bool,
    card_size: Size,
    visible_frame: Rect,
    display_frame: Rect,
    spec: ToastSpec,
    layer: Retained<CALayer>,
    view: Option<Retained<NSView>>,
    final_x: f64,
    final_y: f64,
    /// The tick that first saw this card; `None` until the first advance
    /// anchors its clock.
    started: Option<Instant>,
}

impl Toast {
    fn detach(&self) {
        if let Some(view) = &self.view {
            view.removeFromSuperview();
        } else {
            self.layer.removeFromSuperlayer();
        }
    }
}

fn apply_pose(toast: &Toast, pose: CardPose) {
    crate::overlay::without_implicit_animations(|| {
        toast
            .layer
            .setPosition(CGPoint::new(toast.final_x, pose.position_y));
        toast.layer.setOpacity(pose.opacity as f32);
        toast
            .layer
            .setTransform(CATransform3D::new_scale(pose.scale, pose.scale, 1.0));
    });
}

/// Active Toasts on one display's Toast window (up to [`TOAST_MAX_STACK`]).
pub(crate) struct ToastRegistry {
    entries: Vec<Toast>,
    next_sequence: u64,
    last_now: Option<Instant>,
}

impl Default for ToastRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ToastRegistry {
    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_sequence: 1,
            last_now: None,
        }
    }

    /// How many Toasts are still on screen (holding or fading).
    pub(crate) fn active_count(&self) -> usize {
        self.entries.len()
    }

    /// Drop every active Toast and its view/layer.
    pub(crate) fn clear(&mut self) {
        for toast in self.entries.drain(..) {
            toast.detach();
        }
    }

    /// Remove one finished Toast by sequence and reflow remaining stacked cards.
    /// Idempotent: a replaced Toast may still be in the list.
    fn remove_sequence(&mut self, sequence: u64) {
        let Some(index) = self.entries.iter().position(|t| t.sequence == sequence) else {
            return;
        };
        let removed = self.entries.remove(index);
        removed.detach();
        self.reflow_views();
    }

    /// Reflow stacked native views toward the anchor edge after an eviction or
    /// removal.
    fn reflow_views(&self) {
        for (index, entry) in self.entries.iter().enumerate() {
            if let Some(view) = &entry.view {
                let stack_offset = stack_offset_for(&entry.spec, index);
                let rect = toast_rect_for(
                    &entry.spec,
                    entry.visible_frame,
                    entry.card_size,
                    stack_offset,
                );
                let frame = engine_layer_frame(rect, entry.display_frame);
                view.setFrame(frame);
            }
        }
    }

    /// Advance every card's lifetime to `now`: anchor the first tick, sample
    /// the pose, and remove cards whose lifetime ended.
    pub(crate) fn advance(&mut self, now: Instant) {
        self.last_now = Some(now);
        if self.entries.is_empty() {
            return;
        }
        let mut finished = Vec::new();
        for toast in &mut self.entries {
            let started = *toast.started.get_or_insert(now);
            let lifetime = lifetime_seconds(&toast.spec);
            let elapsed = now.saturating_duration_since(started).as_secs_f64();
            let progress = if lifetime <= 0.0 {
                1.0
            } else {
                (elapsed / lifetime).clamp(0.0, 1.0)
            };
            if progress >= 1.0 {
                finished.push(toast.sequence);
                continue;
            }
            let pose = card_pose(&toast.spec, toast.final_y, progress);
            apply_pose(toast, pose);
        }
        for sequence in finished {
            self.remove_sequence(sequence);
        }
    }

    /// Earliest instant the registry needs the next tick: the next loop-Hz
    /// frame while any card is animating, the card's end instant, or the last
    /// injected `now` when a card still needs its first anchor.
    pub(crate) fn next_deadline(&self, frame: Duration) -> Option<Instant> {
        if self.entries.is_empty() {
            return None;
        }
        let last = self.last_now?;
        let mut deadline: Option<Instant> = None;
        for entry in &self.entries {
            let candidate = match entry.started {
                Some(started) => {
                    let lifetime = Duration::from_secs_f64(lifetime_seconds(&entry.spec).max(0.0));
                    let end = started + lifetime;
                    end.min(last + frame)
                }
                None => last,
            };
            deadline = Some(deadline.map_or(candidate, |current: Instant| current.min(candidate)));
        }
        deadline
    }

    /// Retire in-flight replaceable entries before inserting a new Toast.
    ///
    /// Sequences are collected in their own statement so the immutable
    /// `RefCell` borrow ends before `borrow_mut()` runs (preventing the
    /// double-borrow panic regression).
    #[cfg(test)]
    fn retire_in_flight(shared: &Rc<RefCell<Self>>) {
        let previous: Vec<u64> = shared
            .borrow()
            .entries
            .iter()
            .map(|toast| toast.sequence)
            .collect();
        for sequence in previous {
            shared.borrow_mut().remove_sequence(sequence);
        }
    }

    /// Prepare the stack for an incoming Toast:
    /// - if `replaces_in_place` (`Info`), retire any existing replaceable entry;
    /// - enforce the `TOAST_MAX_STACK` cap by evicting the oldest entry.
    fn prepare_slot(shared: &Rc<RefCell<Self>>, replaces_in_place: bool) {
        let to_remove: Vec<u64> = {
            let registry = shared.borrow();
            let mut ids = Vec::new();
            if replaces_in_place {
                for entry in &registry.entries {
                    if entry.replaces_in_place {
                        ids.push(entry.sequence);
                    }
                }
            }
            let remaining = registry.entries.len().saturating_sub(ids.len());
            if remaining >= TOAST_MAX_STACK {
                let overflow = remaining + 1 - TOAST_MAX_STACK;
                let extra: Vec<u64> = registry
                    .entries
                    .iter()
                    .filter(|entry| !ids.contains(&entry.sequence))
                    .take(overflow)
                    .map(|entry| entry.sequence)
                    .collect();
                ids.extend(extra);
            }
            ids
        };
        for sequence in to_remove {
            shared.borrow_mut().remove_sequence(sequence);
        }
    }

    /// Play one native notification card inside `host_view`.
    pub(crate) fn play_card(
        shared: &Rc<RefCell<Self>>,
        host_view: &NSView,
        visible_frame: Rect,
        display_frame: Rect,
        text: &ToastText,
        spec: &ToastSpec,
    ) -> Result<(), String> {
        let marker = MainThreadMarker::new()
            .ok_or_else(|| "toasts must be played on the AppKit main thread".to_string())?;
        let replaces_in_place = text.replaces_in_place();
        Self::prepare_slot(shared, replaces_in_place);

        let stack_offset = {
            let registry = shared.borrow();
            stack_offset_for(spec, registry.entries.len())
        };
        let card_size = card_size(spec, text);
        let rect = toast_rect_for(spec, visible_frame, card_size, stack_offset);
        let frame = engine_layer_frame(rect, display_frame);
        let card = build_toast_card(marker, frame, text, spec)?;
        let final_x = card.layer.position().x;
        let final_y = card.layer.position().y;

        let sequence = {
            let registry = shared.borrow();
            registry.next_sequence
        };
        host_view.addSubview(&card.container);
        let toast = Toast {
            sequence,
            replaces_in_place,
            card_size,
            visible_frame,
            display_frame,
            spec: *spec,
            layer: card.layer,
            view: Some(card.container),
            final_x,
            final_y,
            started: None,
        };
        // Start at the appear beat's first frame so the card never flashes at
        // full opacity before the first tick samples it.
        apply_pose(&toast, card_pose(spec, final_y, 0.0));

        let mut registry = shared.borrow_mut();
        registry.next_sequence = sequence.saturating_add(1);
        registry.entries.push(toast);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Toast, ToastRegistry};
    use crate::presentation_specs::TOAST_MAX_STACK;
    use crate::presentation_specs::toast::lifetime_seconds;
    use objc2_quartz_core::CALayer;
    use slat_platform_api::ToastSpec;
    use slat_platform_api::legacy::{Rect, Size};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    fn record_play_kind(
        shared: &Rc<RefCell<ToastRegistry>>,
        sequence: u64,
        replaces_in_place: bool,
    ) {
        let mut registry = shared.borrow_mut();
        registry.entries.push(Toast {
            sequence,
            replaces_in_place,
            card_size: Size::new(220.0, 44.0),
            visible_frame: Rect::new(0.0, 25.0, 1440.0, 875.0),
            display_frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
            spec: ToastSpec::default(),
            layer: CALayer::new(),
            view: None,
            final_x: 0.0,
            final_y: 0.0,
            started: None,
        });
        registry.next_sequence = sequence.saturating_add(1);
    }

    fn record_play(shared: &Rc<RefCell<ToastRegistry>>, sequence: u64) {
        record_play_kind(shared, sequence, true);
    }

    #[test]
    fn a_new_registry_plays_no_toast() {
        assert_eq!(
            ToastRegistry::new().active_count(),
            0,
            "idle: no Toast in flight"
        );
    }

    #[test]
    fn retiring_an_in_flight_toast_does_not_double_borrow() {
        let shared = Rc::new(RefCell::new(ToastRegistry::new()));
        record_play(&shared, 1);

        ToastRegistry::retire_in_flight(&shared);

        assert_eq!(
            shared.borrow().active_count(),
            0,
            "the replaced Toast must be gone before the new one is drawn"
        );
        assert!(
            shared.try_borrow_mut().is_ok(),
            "the replacement must not leave a borrow alive past its statement"
        );
    }

    #[test]
    fn three_replacements_in_a_row_keep_one_toast() {
        let shared = Rc::new(RefCell::new(ToastRegistry::new()));
        for sequence in 1..=3_u64 {
            record_play(&shared, sequence);
            ToastRegistry::retire_in_flight(&shared);
            assert_eq!(
                shared.borrow().active_count(),
                0,
                "Toast {sequence} replaced"
            );
        }
    }

    #[test]
    fn retiring_with_nothing_in_flight_is_a_no_op() {
        let shared = Rc::new(RefCell::new(ToastRegistry::new()));
        ToastRegistry::retire_in_flight(&shared);
        assert_eq!(shared.borrow().active_count(), 0);
        assert_eq!(shared.borrow().next_sequence, 1);
    }

    #[test]
    fn a_late_delegate_for_a_replaced_toast_keeps_the_newer_one() {
        let shared = Rc::new(RefCell::new(ToastRegistry::new()));
        record_play(&shared, 2);
        shared.borrow_mut().remove_sequence(1);
        assert_eq!(
            shared.borrow().active_count(),
            1,
            "Toast 2 is still playing"
        );
    }

    #[test]
    fn info_replaces_info_while_warnings_stack_up_to_cap() {
        let shared = Rc::new(RefCell::new(ToastRegistry::new()));
        // Warning 1 stays while Info 2 arrives.
        ToastRegistry::prepare_slot(&shared, false);
        record_play_kind(&shared, 1, false);
        ToastRegistry::prepare_slot(&shared, true);
        record_play_kind(&shared, 2, true);
        assert_eq!(shared.borrow().active_count(), 2);

        // Info 3 replaces Info 2 but keeps Warning 1.
        ToastRegistry::prepare_slot(&shared, true);
        record_play_kind(&shared, 3, true);
        assert_eq!(shared.borrow().active_count(), 2);

        // Stacking past TOAST_MAX_STACK evicts the oldest entry.
        for seq in 4..=7_u64 {
            ToastRegistry::prepare_slot(&shared, false);
            record_play_kind(&shared, seq, false);
            assert!(shared.borrow().active_count() <= TOAST_MAX_STACK);
        }
        assert_eq!(shared.borrow().active_count(), TOAST_MAX_STACK);
    }

    /// Fake-time lifecycle: the first tick anchors the card, the deadline is
    /// the next frame, and the card is removed once the lifetime ends.
    #[test]
    fn advance_samples_the_lifetime_and_removes_the_card_when_it_ends() {
        let shared = Rc::new(RefCell::new(ToastRegistry::new()));
        record_play_kind(&shared, 1, true);
        let spec = ToastSpec::default();
        let lifetime = Duration::from_secs_f64(lifetime_seconds(&spec));
        let frame = Duration::from_millis(16);
        let start = Instant::now();

        assert_eq!(
            shared.borrow().next_deadline(frame),
            None,
            "no tick has run yet, so no clock is anchored"
        );
        shared.borrow_mut().advance(start);
        assert_eq!(
            shared.borrow().next_deadline(frame),
            Some(start + frame),
            "an active card asks for the next frame"
        );
        assert_eq!(shared.borrow().active_count(), 1);

        shared.borrow_mut().advance(start + frame);
        assert_eq!(shared.borrow().active_count(), 1);

        shared
            .borrow_mut()
            .advance(start + lifetime + Duration::from_millis(1));
        assert_eq!(shared.borrow().active_count(), 0, "the card left");
        assert_eq!(shared.borrow().next_deadline(frame), None);
    }
}
