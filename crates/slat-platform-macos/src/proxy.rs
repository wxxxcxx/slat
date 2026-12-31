//! Generic Slat-owned proxy window shell.
//!
//! A borderless `NSWindow` Slat owns for one managed window. It is lazily
//! created and *resident*: hiding keeps the instance; only `retire` removes it.
//!
//! The stand-in is the first caller of this shell; it adds the snapshot,
//! badge, band and control layers on top. The shell itself knows only presence
//! — `Hidden` / `Shown` — and the AppKit window configuration every Slat proxy
//! shares (ADR-0038 §5).
//!
//! Dismissal hides; the daemon moves a shown proxy directly or retires it on
//! failure (ADR-0024 amendment, ADR-0038 §5).

use crate::appkit::{PresentationCollectionBehavior, PresentationWindowLevel};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSWindow, NSWindowAnimationBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use slat_platform_api::legacy::{SpaceId, WindowId};
use std::collections::BTreeMap;

/// Slat-owned proxy windows never inherit AppKit's orderFront/orderOut
/// animation (ADR-0021).
pub(crate) const PROXY_ANIMATION_BEHAVIOR: NSWindowAnimationBehavior =
    NSWindowAnimationBehavior::None;

/// Whether a proxy window is on screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ProxyState {
    /// The window exists but is ordered out; neither content nor controls are
    /// visible.
    #[default]
    Hidden,
    /// The window is on screen.
    Shown,
}

impl ProxyState {
    /// The state produced by showing a proxy. Showing is idempotent.
    pub(crate) const fn after_show(self) -> Self {
        Self::Shown
    }

    /// The state produced by hiding a proxy. Hiding is idempotent.
    pub(crate) const fn after_hide(self) -> Self {
        Self::Hidden
    }
}

/// The AppKit facts every proxy window shares.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ProxyWindowSpec {
    pub(crate) has_shadow: bool,
    pub(crate) window_level: PresentationWindowLevel,
    pub(crate) collection_behavior: PresentationCollectionBehavior,
}

/// A borderless, transparent, non-animating `NSWindow` plus its presence state.
pub(crate) struct ProxyWindow {
    window: Retained<NSWindow>,
    state: ProxyState,
}

impl ProxyWindow {
    pub(crate) fn new(marker: MainThreadMarker, spec: ProxyWindowSpec) -> Self {
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(marker),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setAnimationBehavior(PROXY_ANIMATION_BEHAVIOR);
        window.setHasShadow(spec.has_shadow);
        window.setLevel(super::presentation::window_level(spec.window_level));
        window.setCollectionBehavior(super::presentation::behavior(spec.collection_behavior));
        unsafe { window.setReleasedWhenClosed(false) };
        Self {
            window,
            state: ProxyState::Hidden,
        }
    }

    pub(crate) fn window(&self) -> &NSWindow {
        &self.window
    }

    /// A retained handle for callers that must own the window.
    pub(crate) fn retained_window(&self) -> Retained<NSWindow> {
        self.window.clone()
    }
}

/// Presence operations a proxy registry needs (testable without a main thread).
pub(crate) trait Proxy {
    fn state(&self) -> ProxyState;
    fn show(&mut self);
    /// Re-order an already-shown window on its current Space.
    fn order_in(&mut self) {
        self.show();
    }
    /// Order the window out and keep the instance. This is what `dismiss`
    /// does; only a wrong-Space rebuild or shutdown `retire`s.
    fn hide(&mut self);
    /// Mark the proxy logically hidden without ordering the window out, so a
    /// visible fade-out can keep drawing the window while facts report it gone.
    fn mark_hidden(&mut self);
    /// Order the window out and drop the instance.
    fn retire(self);
    /// Move an already-shown window to `target_space`; false unless verified.
    fn move_to_space(&mut self, _target_space: SpaceId) -> bool {
        false
    }
}

impl Proxy for ProxyWindow {
    fn state(&self) -> ProxyState {
        self.state
    }

    fn show(&mut self) {
        self.window.orderFrontRegardless();
        self.state = self.state.after_show();
    }

    fn order_in(&mut self) {
        self.window.orderFrontRegardless();
        self.state = self.state.after_show();
    }

    fn hide(&mut self) {
        self.window.orderOut(None);
        self.state = self.state.after_hide();
    }

    fn mark_hidden(&mut self) {
        self.state = self.state.after_hide();
    }

    fn retire(self) {
        self.window.orderOut(None);
    }

    fn move_to_space(&mut self, target_space: SpaceId) -> bool {
        if self.state != ProxyState::Shown {
            return false;
        }
        let number = self.window.windowNumber();
        if number <= 0 {
            return false;
        }
        crate::skylight::move_window_to_space(WindowId(number as u32), target_space).is_ok()
    }
}

/// Resident proxies keyed by managed window id. `retire` drops instances.
pub(crate) struct ProxyRegistry<P: Proxy> {
    entries: BTreeMap<WindowId, P>,
}

impl<P: Proxy> ProxyRegistry<P> {
    pub(crate) fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    /// Returns the resident proxy, creating it only when absent.
    pub(crate) fn ensure(&mut self, id: WindowId, create: impl FnOnce() -> P) -> &mut P {
        self.entries.entry(id).or_insert_with(create)
    }

    pub(crate) fn contains(&self, id: WindowId) -> bool {
        self.entries.contains_key(&id)
    }

    pub(crate) fn get(&self, id: WindowId) -> Option<&P> {
        self.entries.get(&id)
    }

    pub(crate) fn state(&self, id: WindowId) -> Option<ProxyState> {
        self.entries.get(&id).map(Proxy::state)
    }

    pub(crate) fn is_shown(&self, id: WindowId) -> bool {
        self.state(id) == Some(ProxyState::Shown)
    }

    /// Shows a resident proxy; false when absent.
    pub(crate) fn show(&mut self, id: WindowId) -> bool {
        let Some(proxy) = self.entries.get_mut(&id) else {
            return false;
        };
        proxy.show();
        true
    }

    /// Re-orders an already-shown resident proxy. Returns false when none
    /// exists.
    pub(crate) fn order_in(&mut self, id: WindowId) -> bool {
        let Some(proxy) = self.entries.get_mut(&id) else {
            return false;
        };
        proxy.order_in();
        true
    }

    /// Hides a resident proxy. Idempotent, and false when none exists.
    pub(crate) fn hide(&mut self, id: WindowId) -> bool {
        let Some(proxy) = self.entries.get_mut(&id) else {
            return false;
        };
        proxy.hide();
        true
    }

    /// Marks one proxy hidden without ordering out.
    pub(crate) fn mark_hidden(&mut self, id: WindowId) -> bool {
        let Some(proxy) = self.entries.get_mut(&id) else {
            return false;
        };
        proxy.mark_hidden();
        true
    }

    /// Moves an already-shown proxy to another Space. False when absent or
    /// when the platform move/readback fails.
    pub(crate) fn move_to_space(&mut self, id: WindowId, target_space: SpaceId) -> bool {
        let Some(proxy) = self.entries.get_mut(&id) else {
            return false;
        };
        proxy.move_to_space(target_space)
    }

    /// Orders one proxy out and drops its instance (retire only).
    pub(crate) fn retire(&mut self, id: WindowId) -> bool {
        let Some(proxy) = self.entries.remove(&id) else {
            return false;
        };
        proxy.retire();
        true
    }

    /// Orders every proxy out and drops it.
    pub(crate) fn retire_all(&mut self) {
        for (_, proxy) in std::mem::take(&mut self.entries) {
            proxy.retire();
        }
    }

    /// Every existing proxy.
    pub(crate) fn resident_count(&self) -> usize {
        self.entries.len()
    }

    /// Proxies whose window is on screen.
    pub(crate) fn shown_count(&self) -> usize {
        self.entries
            .values()
            .filter(|proxy| proxy.state() == ProxyState::Shown)
            .count()
    }

    /// Every resident proxy with its state, in id order.
    pub(crate) fn states(&self) -> impl Iterator<Item = (WindowId, ProxyState)> + '_ {
        self.entries.iter().map(|(id, proxy)| (*id, proxy.state()))
    }
}

#[cfg(test)]
mod tests {
    use super::{Proxy, ProxyRegistry, ProxyState};
    use slat_platform_api::legacy::WindowId;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Call {
        Show,
        Hide,
        Retire,
    }

    #[derive(Default)]
    struct FakeProxy {
        state: ProxyState,
        calls: Rc<RefCell<Vec<Call>>>,
    }

    impl FakeProxy {
        fn new(calls: Rc<RefCell<Vec<Call>>>) -> Self {
            Self {
                state: ProxyState::Hidden,
                calls,
            }
        }
    }

    impl Proxy for FakeProxy {
        fn state(&self) -> ProxyState {
            self.state
        }

        fn show(&mut self) {
            self.calls.borrow_mut().push(Call::Show);
            self.state = self.state.after_show();
        }

        fn hide(&mut self) {
            self.calls.borrow_mut().push(Call::Hide);
            self.state = self.state.after_hide();
        }

        fn mark_hidden(&mut self) {
            self.state = self.state.after_hide();
        }

        fn retire(self) {
            self.calls.borrow_mut().push(Call::Retire);
        }
    }

    fn registry() -> (ProxyRegistry<FakeProxy>, Rc<RefCell<Vec<Call>>>) {
        (ProxyRegistry::new(), Rc::new(RefCell::new(Vec::new())))
    }

    #[test]
    fn state_transitions_are_pure_and_idempotent() {
        assert_eq!(ProxyState::Hidden.after_show(), ProxyState::Shown);
        assert_eq!(ProxyState::Shown.after_show(), ProxyState::Shown);
        assert_eq!(ProxyState::Shown.after_hide(), ProxyState::Hidden);
        assert_eq!(ProxyState::Hidden.after_hide(), ProxyState::Hidden);
    }

    #[test]
    fn show_then_hide_tracks_presence_and_leaves_the_proxy_resident() {
        let (mut proxies, calls) = registry();
        let id = WindowId(7);
        proxies.ensure(id, || FakeProxy::new(Rc::clone(&calls)));

        assert_eq!(proxies.state(id), Some(ProxyState::Hidden));
        assert_eq!(proxies.resident_count(), 1);
        assert_eq!(proxies.shown_count(), 0);

        assert!(proxies.show(id));
        assert!(proxies.is_shown(id));
        assert_eq!(proxies.shown_count(), 1);
        assert_eq!(proxies.resident_count(), 1);

        assert!(proxies.hide(id));
        assert_eq!(proxies.state(id), Some(ProxyState::Hidden));
        assert_eq!(proxies.shown_count(), 0);
        assert_eq!(proxies.resident_count(), 1, "hide keeps the instance");
        assert!(proxies.contains(id));
    }

    #[test]
    fn repeated_hide_is_idempotent() {
        let (mut proxies, calls) = registry();
        let id = WindowId(7);
        proxies.ensure(id, || FakeProxy::new(Rc::clone(&calls)));
        proxies.show(id);

        assert!(proxies.hide(id));
        assert!(proxies.hide(id));

        assert_eq!(proxies.state(id), Some(ProxyState::Hidden));
        assert_eq!(
            *calls.borrow(),
            vec![Call::Show, Call::Hide, Call::Hide],
            "every hide reaches the window; presence stays Hidden"
        );
    }

    #[test]
    fn ensure_returns_the_same_instance_after_hide_and_only_retire_recreates() {
        let (mut proxies, calls) = registry();
        let id = WindowId(7);
        let mut creations = 0;
        proxies.ensure(id, || {
            creations += 1;
            FakeProxy::new(Rc::clone(&calls))
        });
        proxies.show(id);
        proxies.hide(id);

        // Showing again must reuse the resident instance rather than create a
        // second window (a new window would bind to whatever Space is front).
        proxies.ensure(id, || {
            creations += 1;
            FakeProxy::new(Rc::clone(&calls))
        });
        assert_eq!(creations, 1);
        proxies.show(id);
        assert!(proxies.is_shown(id));

        assert!(proxies.retire(id));
        assert!(!proxies.contains(id));
        assert_eq!(proxies.resident_count(), 0);
        assert!(proxies.state(id).is_none());

        proxies.ensure(id, || {
            creations += 1;
            FakeProxy::new(Rc::clone(&calls))
        });
        assert_eq!(creations, 2, "retire is the only path back to creation");
        assert_eq!(
            *calls.borrow(),
            vec![Call::Show, Call::Hide, Call::Show, Call::Retire]
        );
    }

    #[test]
    fn hide_and_show_report_false_when_no_proxy_exists() {
        let (mut proxies, _calls) = registry();
        assert!(!proxies.hide(WindowId(9)));
        assert!(!proxies.show(WindowId(9)));
        assert!(!proxies.retire(WindowId(9)));
        assert_eq!(proxies.resident_count(), 0);
    }

    #[test]
    fn retire_all_retires_every_instance_and_forgets_them() {
        let (mut proxies, calls) = registry();
        for id in [WindowId(1), WindowId(2)] {
            proxies.ensure(id, || FakeProxy::new(Rc::clone(&calls)));
            proxies.show(id);
        }

        proxies.retire_all();

        assert_eq!(proxies.resident_count(), 0);
        assert_eq!(proxies.shown_count(), 0);
        assert_eq!(
            calls
                .borrow()
                .iter()
                .filter(|call| **call == Call::Retire)
                .count(),
            2
        );
    }
}

#[cfg(test)]
mod mark_hidden_tests {
    use super::{Proxy, ProxyRegistry, ProxyState};
    use slat_platform_api::legacy::WindowId;
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Fake {
        state: ProxyState,
        hides: Rc<RefCell<usize>>,
    }

    impl Proxy for Fake {
        fn state(&self) -> ProxyState {
            self.state
        }
        fn show(&mut self) {
            self.state = ProxyState::Shown;
        }
        fn hide(&mut self) {
            *self.hides.borrow_mut() += 1;
            self.state = ProxyState::Hidden;
        }
        fn mark_hidden(&mut self) {
            self.state = ProxyState::Hidden;
        }
        fn retire(self) {}
    }

    #[test]
    fn mark_hidden_hides_logically_without_ordering_the_window_out() {
        let hides = Rc::new(RefCell::new(0));
        let mut proxies = ProxyRegistry::new();
        let id = WindowId(11);
        let hides_for_proxy = Rc::clone(&hides);
        proxies.ensure(id, || Fake {
            state: ProxyState::Hidden,
            hides: hides_for_proxy,
        });
        proxies.show(id);
        assert!(proxies.is_shown(id));

        assert!(proxies.mark_hidden(id));
        assert_eq!(proxies.state(id), Some(ProxyState::Hidden));
        assert_eq!(*hides.borrow(), 0, "mark_hidden keeps the window on screen");
        assert!(proxies.contains(id));
        assert!(!proxies.mark_hidden(WindowId(999)));
    }
}
