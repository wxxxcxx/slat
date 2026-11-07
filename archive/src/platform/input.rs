use arc_swap::ArcSwap;
use core::ptr::NonNull;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventType, NSTouch, NSTouchPhase};
use objc2_core_foundation::{CFMachPort, CFRetained, CFRunLoop, kCFRunLoopCommonModes};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType,
};
use objc2_foundation::NSSet;
use scopeguard::ScopeGuard;
use std::ffi::c_void;
use std::marker::PhantomPinned;
use std::pin::Pin;
use std::ptr::null_mut;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use stdext::function_name;
use tracing::{error, info, trace};

use crate::commands::Action;
use crate::config::Config;
use crate::errors::{Error, Result};
use crate::events::{Event, EventSender};
use crate::platform::{Modifiers, ScrollBinding, ScrollDirection, ScrollTrigger};

const NX_DEVICEFNKEYMASK: u64 = 0x0080_0100;

/// The currently active set of passthrough keybindings, shared lock-free with
/// the `CGEvent` tap callback thread via `ArcSwap`.
static FOCUSED_PASSTHROUGH: LazyLock<ArcSwap<Vec<(u8, Modifiers)>>> =
    LazyLock::new(|| ArcSwap::from_pointee(Vec::new()));

/// Replace the passthrough keybinding set that the event tap checks on every
/// key-down. Called from the ECS thread on focus change and config reload.
pub fn set_focused_passthrough(keys: Vec<(u8, Modifiers)>) {
    FOCUSED_PASSTHROUGH.store(Arc::new(keys));
}

/// How long to suppress scroll wheel events after a vertical swipe gesture,
/// covering macOS momentum scroll that continues after finger lift.
const VERTICAL_GESTURE_SCROLL_SUPPRESS: Duration = Duration::from_millis(1200);

/// One finger, as a single gesture event saw it. Sampled out of the `NSTouch`
/// set once per event rather than read repeatedly through Objective-C, since
/// the matching in [`InputHandler::handle_swipe`] is quadratic in finger count.
struct Touch {
    /// Opaque per-finger token, compared with `isEqual:` to follow one finger
    /// across events. `NSSet` iteration order is not stable, so position in the
    /// set says nothing.
    identity: Retained<AnyObject>,
    x: f64,
    y: f64,
    /// Whether the finger landed this event, which suppresses delta tracking
    /// until every finger is down.
    began: bool,
}

impl Touch {
    /// Samples the whole set in one pass.
    fn sample(touches: &NSSet<NSTouch>) -> Vec<Self> {
        touches
            .iter()
            .map(|touch| {
                let position = touch.normalizedPosition();
                Self {
                    identity: touch.identity(),
                    x: position.x,
                    y: position.y,
                    began: touch.phase() == NSTouchPhase::Began,
                }
            })
            .collect()
    }

    /// Whether this and `other` are the same finger.
    fn is(&self, other: &Self) -> bool {
        // SAFETY: `identity` is documented as conforming to `NSObject`, so it
        // answers `isEqual:`.
        unsafe { msg_send![&*self.identity, isEqual: &*other.identity] }
    }
}

/// Keybinds registered by the Lua runtime as `(keycode, modifiers, handler_id)`,
/// shared lock-free with the event tap as the sole hotkey registry.
static LUA_KEYBINDS: LazyLock<ArcSwap<Vec<(u8, Modifiers, u32)>>> =
    LazyLock::new(|| ArcSwap::from_pointee(Vec::new()));

/// Replace the Lua keybind set that the event tap checks on every key-down.
/// Called from the Lua worker on script load and hot reload.
#[cfg(feature = "lua")]
pub fn set_lua_keybinds(keys: Vec<(u8, Modifiers, u32)>) {
    LUA_KEYBINDS.store(Arc::new(keys));
}

/// Scroll chords registered by the Lua runtime, shared lock-free with the event
/// tap the same way keybinds are (ADR 0058).
static LUA_SCROLLBINDS: LazyLock<ArcSwap<Vec<crate::platform::ScrollChordBinding>>> =
    LazyLock::new(|| ArcSwap::from_pointee(Vec::new()));

/// Replace the scroll chords the event tap checks.
#[cfg(feature = "lua")]
pub fn set_lua_scrollbinds(binds: Vec<crate::platform::ScrollChordBinding>) {
    LUA_SCROLLBINDS.store(Arc::new(binds));
}

/// What a matched scroll chord asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ScrollChord {
    /// A surface owns the continuous displacement.
    Route(crate::events::ScrollRoute),
    /// An action fires once per configured step of accumulated distance.
    Discrete(u32),
}

/// The chord bound to this direction and these modifiers, if any.
///
/// Both the wheel and the trackpad gesture path ask this one question, so a
/// binding means the same thing whichever device produced the movement.
#[cfg(feature = "lua")]
fn scroll_chord(trigger: ScrollTrigger, modifiers: Modifiers) -> Option<ScrollChord> {
    LUA_SCROLLBINDS
        .load()
        .iter()
        .find(|binding| binding.trigger == trigger && binding.modifiers.matches(modifiers))
        .map(|binding| match binding.binding {
            ScrollBinding::Strip => ScrollChord::Route(crate::events::ScrollRoute::Strip),
            ScrollBinding::Column => ScrollChord::Route(crate::events::ScrollRoute::Column),
            ScrollBinding::Discrete => ScrollChord::Discrete(binding.id),
        })
}

/// Whether any swipe chord names this finger count.
///
/// A bound finger count is intercepted even when the built-in gesture gate does
/// not name it, because the binding is the reason to take the gesture at all.
#[cfg(feature = "lua")]
fn swipe_chord_exists_for(fingers: usize) -> bool {
    LUA_SCROLLBINDS
        .load()
        .iter()
        .any(|binding| binding.trigger.fingers() == Some(fingers))
}

#[cfg(not(feature = "lua"))]
fn scroll_chord(_: ScrollTrigger, _: Modifiers) -> Option<ScrollChord> {
    None
}

#[cfg(not(feature = "lua"))]
fn swipe_chord_exists_for(_: usize) -> bool {
    false
}

/// How long a discrete scroll chord waits after firing before it may fire again.
///
/// A trackpad reports movement continuously, so without this a bound action would
/// repeat at the event rate. A mouse wheel is unaffected: its detents are further
/// apart than this window.
const SCROLL_FIRE_INTERVAL: Duration = Duration::from_millis(30);

/// Accumulates scroll distance and reports whether one configured step is now
/// complete, consuming that step and keeping the remainder.
///
/// Keeping the remainder is what makes a fast gesture produce more actions than a
/// slow one over the same distance.
fn step_fires(accumulated: &mut f64, distance: f64, step: f64) -> bool {
    *accumulated += distance.abs();
    if *accumulated < step {
        return false;
    }
    *accumulated -= step;
    true
}

const SWIPE_THRESHOLD: f64 = 0.001;
const GESTURE_MINIMAL_FINGERS: usize = 3;

/// `InputHandler` manages low-level input events from the macOS `CGEventTap`.
/// It intercepts keyboard and mouse events, processes gestures, and dispatches them as higher-level `Event`s.
pub(super) struct InputHandler {
    /// The `EventSender` for dispatching input events.
    events: Option<EventSender>,
    /// The application `Config` for looking up keybindings.
    config: Config,
    /// The previous event's fingers, for swipe gesture detection.
    finger_position: Option<Vec<Touch>>,
    /// The `CFMachPort` representing the `CGEventTap`.
    tap_port: Option<CFRetained<CFMachPort>>,
    /// Timestamp of the last swipe gesture event. Scroll wheel events
    /// are suppressed for a short window after this to prevent the OS from
    /// scrolling windows underneath, including momentum scroll after finger lift.
    last_swipe_time: Option<Instant>,
    /// Accumulated scroll distance per direction for discrete scroll chords.
    /// The configured step is subtracted each time one fires, so a fast gesture
    /// produces several actions and a slow one produces one.
    scroll_distance: [f64; 4],
    /// When a discrete scroll chord last fired, for the rate cap that keeps a
    /// continuous trackpad stream from becoming a burst of actions.
    last_scroll_fire: Option<(ScrollDirection, Instant)>,
    // Prevents from being Unpin automatically
    _pin: PhantomPinned,
}

pub(super) type PinnedInputHandler =
    ScopeGuard<Pin<Box<InputHandler>>, Box<dyn FnOnce(Pin<Box<InputHandler>>)>>;

impl InputHandler {
    /// Creates a new `InputHandler` instance.
    ///
    /// # Arguments
    ///
    /// * `events` - An `EventSender` to send input-related events.
    /// * `config` - The `Config` object for looking up keybindings.
    ///
    /// # Returns
    ///
    /// A new `InputHandler`.
    pub(super) fn new(events: EventSender, config: Config) -> Self {
        InputHandler {
            events: Some(events),
            config,
            finger_position: None,
            tap_port: None,
            last_swipe_time: None,
            scroll_distance: [0.0; 4],
            last_scroll_fire: None,
            _pin: PhantomPinned,
        }
    }

    /// Starts the input handler by creating and enabling a `CGEventTap`. It also sets up a cleanup hook.
    ///
    /// # Returns
    ///
    /// `Ok(())` if the event tap is created and started successfully, otherwise `Err(Error)`.
    pub(super) fn start(self) -> Result<PinnedInputHandler> {
        let mouse_event_mask = (1 << CGEventType::MouseMoved.0)
            | (1 << CGEventType::LeftMouseDown.0)
            | (1 << CGEventType::LeftMouseUp.0)
            | (1 << CGEventType::LeftMouseDragged.0)
            | (1 << CGEventType::RightMouseDown.0)
            | (1 << CGEventType::RightMouseUp.0)
            | (1 << CGEventType::RightMouseDragged.0)
            | (1 << CGEventType::ScrollWheel.0)
            | (1 << NSEventType::Gesture.0)
            | (1 << CGEventType::KeyDown.0);

        let mut pinned = Box::pin(self);
        let this = unsafe { NonNull::new_unchecked(pinned.as_mut().get_unchecked_mut()) }.as_ptr();
        unsafe {
            (*this).tap_port = CGEvent::tap_create(
                CGEventTapLocation::HIDEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                mouse_event_mask,
                Some(Self::callback),
                this.cast(),
            );
        };
        if pinned.tap_port.is_none() {
            return Err(Error::PermissionDenied(format!(
                "{}: Can not create EventTap.",
                function_name!()
            )));
        }

        let (run_loop_source, main_loop) =
            CFMachPort::new_run_loop_source(None, pinned.tap_port.as_deref(), 0)
                .zip(CFRunLoop::main())
                .ok_or(Error::PermissionDenied(format!(
                    "{}: Unable to create run loop source",
                    function_name!()
                )))?;
        let loop_mode = unsafe { kCFRunLoopCommonModes };
        CFRunLoop::add_source(&main_loop, Some(&run_loop_source), loop_mode);

        let port = pinned
            .tap_port
            .clone()
            .ok_or(Error::PermissionDenied(format!(
                "{}: invalid tap port.",
                function_name!()
            )))?;
        Ok(scopeguard::guard(
            pinned,
            Box::new(move |_: Pin<Box<Self>>| {
                info!("Unregistering event_handler");
                CFRunLoop::remove_source(&main_loop, Some(&run_loop_source), loop_mode);
                CFMachPort::invalidate(&port);
                CGEvent::tap_enable(&port, false);
            }),
        ))
    }

    /// The C-callback function for the `CGEventTap`. It dispatches to the `input_handler` method.
    /// This function is declared as `extern "C-unwind"`.
    ///
    /// # Arguments
    ///
    /// * `_` - The `CGEventTapProxy` (unused).
    /// * `event_type` - The `CGEventType` of the event.
    /// * `event_ref` - A mutable `NonNull` pointer to the `CGEvent`.
    /// * `this` - A raw pointer to the `InputHandler` instance.
    ///
    /// # Returns
    ///
    /// A raw mutable pointer to `CGEvent`. Returns `null_mut()` if the event is intercepted.
    extern "C-unwind" fn callback(
        _: CGEventTapProxy,
        event_type: CGEventType,
        mut event_ref: NonNull<CGEvent>,
        this: *mut c_void,
    ) -> *mut CGEvent {
        if let Some(this) =
            NonNull::new(this).map(|this| unsafe { this.cast::<InputHandler>().as_mut() })
        {
            let intercept = this.input_handler(event_type, unsafe { event_ref.as_ref() });
            if intercept {
                return null_mut();
            }
        } else {
            error!("Zero passed to Event Handler.");
        }
        unsafe { event_ref.as_mut() }
    }

    /// Handles various input events received from the `CGEventTap` callback. It sends corresponding `Event`s.
    ///
    /// # Arguments
    ///
    /// * `event_type` - The `CGEventType` of the event.
    /// * `event` - A reference to the `CGEvent`.
    ///
    /// # Returns
    ///
    /// `true` if the event should be intercepted (not passed further), `false` otherwise.
    fn input_handler(&mut self, event_type: CGEventType, event: &CGEvent) -> bool {
        let Some(events) = &self.events else {
            return false;
        };

        let flags = CGEvent::flags(Some(event));
        let modifiers = get_modifiers(flags);

        let result = match event_type {
            CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput => {
                info!("Tap Disabled");
                if let Some(port) = &self.tap_port {
                    CGEvent::tap_enable(port, true);
                }
                Ok(())
            }
            CGEventType::LeftMouseDown | CGEventType::RightMouseDown => {
                let point = CGEvent::location(Some(event));
                events.send(Event::MouseDown { point, modifiers })
            }
            CGEventType::LeftMouseUp | CGEventType::RightMouseUp => {
                let point = CGEvent::location(Some(event));
                events.send(Event::MouseUp { point, modifiers })
            }
            CGEventType::LeftMouseDragged | CGEventType::RightMouseDragged => {
                let point = CGEvent::location(Some(event));
                events.send(Event::MouseDragged { point, modifiers })
            }
            CGEventType::MouseMoved => {
                let point = CGEvent::location(Some(event));
                events.send(Event::MouseMoved { point, modifiers })
            }
            CGEventType::KeyDown => {
                let keycode =
                    CGEvent::integer_value_field(Some(event), CGEventField::KeyboardEventKeycode);
                // handle_keypress can intercept the event, so it may return true.
                return self.handle_keypress(keycode, flags);
            }
            CGEventType::ScrollWheel => {
                return self.handle_scroll_wheel(event);
            }
            // Returns directly: handle_swipe returns bool (intercept flag)
            // rather than Result like the other arms.
            _ => {
                return self.handle_swipe(event);
            }
        };
        if let Err(err) = result {
            error!("error sending event: {err}");
            // The socket is dead, so no use trying to send to it.
            // Trigger cleanup destructor, unregistering the handler.
            self.events = None;
        }
        // Do not intercept this event, let it fall through.
        false
    }

    /// Applies a bound scroll chord to one movement sample.
    ///
    /// Both the wheel and the trackpad gesture path call this, so a binding means
    /// the same thing whichever device produced the movement (ADR 0058).
    /// Returns whether a chord owned the movement.
    fn apply_scroll_chord(
        &mut self,
        trigger: ScrollTrigger,
        modifiers: Modifiers,
        horizontal: f64,
        vertical: f64,
    ) -> bool {
        let Some(chord) = scroll_chord(trigger, modifiers) else {
            return false;
        };
        let direction = trigger.direction();
        match chord {
            ScrollChord::Route(route) => {
                let (delta, axis) = if horizontal.abs() > vertical.abs() {
                    (horizontal, crate::events::ScrollAxis::Horizontal)
                } else {
                    (vertical, crate::events::ScrollAxis::Vertical)
                };
                if delta.abs() > SWIPE_THRESHOLD
                    && let Some(events) = &self.events
                {
                    _ = events.send(Event::Scroll { delta, axis, route });
                }
            }
            ScrollChord::Discrete(id) => {
                let step = self.config.swipe_scroll_step();
                let distance = horizontal.abs().max(vertical.abs());
                if self.take_scroll_step(direction, distance, step) {
                    trace!(trigger = direction.as_str(), "discrete scroll chord fired");
                    if let Some(events) = &self.events {
                        _ = events.dispatch(Action::Lua(id));
                    }
                }
            }
        }
        true
    }

    /// Whether this movement sample completes one configured step of scroll
    /// distance for a discrete chord.
    ///
    /// Distance accumulates per direction and one step is consumed per firing, so
    /// a long slow gesture produces the same number of actions as a fast one of
    /// the same length. The interval cap keeps a continuous trackpad stream from
    /// firing at the event rate; a mouse wheel's detents are further apart than
    /// it, so a wheel still fires once per detent.
    fn take_scroll_step(&mut self, direction: ScrollDirection, distance: f64, step: f64) -> bool {
        let index = direction.index();
        if !step_fires(&mut self.scroll_distance[index], distance, step) {
            return false;
        }
        let now = Instant::now();
        if self.last_scroll_fire.is_some_and(|(last_direction, at)| {
            last_direction == direction && now.duration_since(at) < SCROLL_FIRE_INTERVAL
        }) {
            // Keep the distance: the step is spent when it actually fires.
            return false;
        }
        self.last_scroll_fire = Some((direction, now));
        true
    }

    /// Handles scroll wheel events. If configured modifier is held, it transforms the scroll into a swipe event.
    fn handle_scroll_wheel(&mut self, event: &CGEvent) -> bool {
        // Suppress scroll events shortly after a swipe gesture to prevent
        // the OS from scrolling windows underneath, including momentum scroll events
        // that arrive after finger lift.
        if self
            .last_swipe_time
            .is_some_and(|t| t.elapsed() < VERTICAL_GESTURE_SCROLL_SUPPRESS)
        {
            return true;
        }

        let flags = CGEvent::flags(Some(event));
        let modifiers = get_modifiers(flags);

        let h_delta = CGEvent::double_value_field(
            Some(event),
            CGEventField::ScrollWheelEventFixedPtDeltaAxis2,
        );
        let v_delta = CGEvent::double_value_field(
            Some(event),
            CGEventField::ScrollWheelEventFixedPtDeltaAxis1,
        );

        // A bound event owns the input before anything else looks at it.
        if let Some(direction) = ScrollDirection::from_delta(h_delta, v_delta)
            && self.apply_scroll_chord(
                ScrollTrigger::Scroll(direction),
                modifiers,
                h_delta,
                v_delta,
            )
        {
            return true;
        }

        // Movement no binding claims belongs to the application, exactly like an
        // unbound key: Spool does not take input it was not told to take.
        false
    }

    /// Handles swipe gestures. Either dominant axis can scroll the horizontal
    /// layout strip when vertical gesture handling is enabled.
    fn handle_swipe(&mut self, event: &CGEvent) -> bool {
        const NS_EVENT_PHASE_ENDED: usize = 1 << 3; // 8
        const NS_EVENT_PHASE_CANCELLED: usize = 1 << 4; // 16

        let configured_fingers = self
            .config
            .swipe_gesture_fingers()
            .filter(|fingers| *fingers >= GESTURE_MINIMAL_FINGERS);

        let Some(ns_event) = NSEvent::eventWithCGEvent(event) else {
            error!("{}: Unable to convert CGEvent to NSEvent", function_name!());
            return false;
        };
        if ns_event.r#type() != NSEventType::Gesture {
            return false;
        }

        // Fingers lifted off touchpad.
        let phase = ns_event.phase();
        if (phase.0 & NS_EVENT_PHASE_CANCELLED != 0 || phase.0 & NS_EVENT_PHASE_ENDED != 0)
            && let Some(events) = &self.events
        {
            _ = events.send(Event::TouchpadUp);
            return false;
        }

        let fingers = Touch::sample(&ns_event.allTouches());
        // A binding is itself the reason to take a gesture, so a count named by a
        // chord is intercepted even when the built-in gate does not name it.
        let intercept = match configured_fingers {
            Some(configured) => gesture_should_intercept(Some(configured), fingers.len()),
            None => swipe_chord_exists_for(fingers.len()),
        };
        if !intercept {
            return false;
        }
        if fingers.iter().any(|finger| finger.began) {
            // A fresh gesture: nothing carries over from the last one.
            if let Some(events) = &self.events {
                _ = events.send(Event::TouchpadDown);
            }
        }

        if fingers.len() < GESTURE_MINIMAL_FINGERS {
            return false;
        }

        if fingers.iter().all(|finger| !finger.began)
            && let Some(prev) = &self.finger_position
        {
            // Match touches by identity rather than relying on NSSet
            // iteration order, which is not guaranteed to be stable.
            let (x_deltas, y_deltas): (Vec<f64>, Vec<f64>) = fingers
                .iter()
                .filter_map(|current| {
                    prev.iter()
                        .find(|previous| previous.is(current))
                        .map(|previous| (previous.x - current.x, previous.y - current.y))
                })
                .unzip();

            let x_sum: f64 = x_deltas.iter().sum();
            let y_sum: f64 = y_deltas.iter().sum();

            // A bound swipe chord owns the gesture before the built-in behaviour
            // sees it, and it is matched with the finger count this gesture has,
            // so three and four fingers can mean different things (ADR 0059).
            if let Some(direction) = ScrollDirection::from_delta(x_sum, y_sum)
                && self.apply_scroll_chord(
                    ScrollTrigger::Swipe {
                        fingers: fingers.len(),
                        direction,
                    },
                    get_modifiers(CGEvent::flags(Some(event))),
                    x_sum,
                    y_sum,
                )
            {
                self.finger_position = Some(fingers);
                return true;
            }

            if let Some(events) = &self.events {
                if x_sum.abs() >= y_sum.abs() {
                    // Horizontal dominant: use existing swipe path
                    if x_deltas.iter().all(|p| p.abs() > SWIPE_THRESHOLD) {
                        _ = events.send(Event::Swipe {
                            delta: x_sum,
                            fingers: x_deltas.len(),
                        });
                        self.last_swipe_time = Some(Instant::now());
                    }
                } else if y_deltas.iter().all(|p| p.abs() > SWIPE_THRESHOLD) {
                    if !self.config.swipe_vertical() {
                        // Do not intercept the vertical swipe
                        return false;
                    }
                    _ = events.send(Event::Swipe {
                        delta: y_sum,
                        fingers: y_deltas.len(),
                    });
                    self.last_swipe_time = Some(Instant::now());
                }
            }
        }
        self.finger_position = Some(fingers);

        // If we have 3 or more fingers on the trackpad, we intercept the event
        // to prevent it from being interpreted as a scroll by the OS.
        true
    }

    /// Handles key press events. It determines the modifier mask and attempts to find a matching keybinding in the configuration.
    /// If a binding is found, it sends a `Action` event and intercepts the key press.
    ///
    /// # Arguments
    ///
    /// * `keycode` - The key code of the pressed key.
    /// * `eventflags` - The `CGEventFlags` representing active modifiers.
    ///
    /// # Returns
    ///
    /// `true` if the key press was handled and should be intercepted, `false` otherwise.
    fn handle_keypress(&self, keycode: i64, eventflags: CGEventFlags) -> bool {
        let Some(events) = &self.events else {
            return false;
        };

        let mask = get_modifiers(eventflags);

        // On a native fullscreen space, keybindings are still intercepted so
        // that spool can actively switch back to the previous workspace.
        // Unbound keys pass through naturally.

        let keycode = u8::try_from(keycode).ok();
        keycode
            .and_then(|keycode| {
                let passthrough = FOCUSED_PASSTHROUGH.load();
                if passthrough
                    .iter()
                    .any(|(c, m)| *c == keycode && m.matches(mask))
                {
                    return None;
                }
                let lua_binds = LUA_KEYBINDS.load();
                if let Some((_, _, id)) = lua_binds
                    .iter()
                    .find(|(c, m, _)| *c == keycode && m.matches(mask))
                {
                    return Some(Action::Lua(*id));
                }
                None
            })
            .and_then(|action| {
                events
                    .dispatch(action)
                    .inspect_err(|err| error!("Error sending action: {err}"))
                    .ok()
            })
            .is_some()
    }
}

fn gesture_should_intercept(configured_fingers: Option<usize>, actual_fingers: usize) -> bool {
    configured_fingers.is_some_and(|configured| {
        configured >= GESTURE_MINIMAL_FINGERS && configured == actual_fingers
    })
}

fn get_modifiers(eventflags: CGEventFlags) -> Modifiers {
    const SIDE_MASKS: [(Modifiers, u64); 8] = [
        (Modifiers::LALT, 0x0000_0020),
        (Modifiers::RALT, 0x0000_0040),
        (Modifiers::LSHIFT, 0x0000_0002),
        (Modifiers::RSHIFT, 0x0000_0004),
        (Modifiers::LCMD, 0x0000_0008),
        (Modifiers::RCMD, 0x0000_0010),
        (Modifiers::LCTRL, 0x0000_0001),
        (Modifiers::RCTRL, 0x0000_2000),
    ];
    const GENERIC_MASKS: [(Modifiers, CGEventFlags); 4] = [
        (Modifiers::ALT, CGEventFlags::MaskAlternate),
        (Modifiers::SHIFT, CGEventFlags::MaskShift),
        (Modifiers::CMD, CGEventFlags::MaskCommand),
        (Modifiers::CTRL, CGEventFlags::MaskControl),
    ];

    // Fn key should be checked for separately, because pressing
    // some keys (i.e. leftarrow) seems to inadvertently toggling it.
    if eventflags.0 == NX_DEVICEFNKEYMASK {
        tracing::debug!("event flags {:#x}", eventflags.0);
        return Modifiers::FN;
    }

    let side_modifiers =
        SIDE_MASKS
            .iter()
            .fold(Modifiers::empty(), |modifiers, (modifier, mask)| {
                if eventflags.0 & mask != 0 {
                    modifiers | *modifier
                } else {
                    modifiers
                }
            });

    GENERIC_MASKS
        .iter()
        .fold(side_modifiers, |modifiers, (group, mask)| {
            if (modifiers & *group).is_empty() && eventflags.contains(*mask) {
                modifiers | *group
            } else {
                modifiers
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_foundation::CGPoint;

    const NX_DEVICELALTKEYMASK: u64 = 0x0000_0020;
    const NX_DEVICERALTKEYMASK: u64 = 0x0000_0040;
    const NX_DEVICELSHIFTKEYMASK: u64 = 0x0000_0002;
    const NX_DEVICERSHIFTKEYMASK: u64 = 0x0000_0004;
    const NX_DEVICELCMDKEYMASK: u64 = 0x0000_0008;
    const NX_DEVICERCMDKEYMASK: u64 = 0x0000_0010;
    const NX_DEVICELCTLKEYMASK: u64 = 0x0000_0001;
    const NX_DEVICERCTLKEYMASK: u64 = 0x0000_2000;

    #[test]
    fn no_modifiers() {
        assert_eq!(get_modifiers(CGEventFlags(0)), Modifiers::empty());
    }

    #[test]
    fn fn_modifier() {
        assert_eq!(
            get_modifiers(CGEventFlags(NX_DEVICEFNKEYMASK)),
            Modifiers::FN
        );
    }

    #[test]
    fn single_left_modifier() {
        assert_eq!(
            get_modifiers(CGEventFlags(NX_DEVICELALTKEYMASK)),
            Modifiers::LALT
        );
        assert_eq!(
            get_modifiers(CGEventFlags(NX_DEVICELSHIFTKEYMASK)),
            Modifiers::LSHIFT
        );
        assert_eq!(
            get_modifiers(CGEventFlags(NX_DEVICELCMDKEYMASK)),
            Modifiers::LCMD
        );
        assert_eq!(
            get_modifiers(CGEventFlags(NX_DEVICELCTLKEYMASK)),
            Modifiers::LCTRL
        );
    }

    #[test]
    fn single_right_modifier() {
        assert_eq!(
            get_modifiers(CGEventFlags(NX_DEVICERALTKEYMASK)),
            Modifiers::RALT
        );
        assert_eq!(
            get_modifiers(CGEventFlags(NX_DEVICERSHIFTKEYMASK)),
            Modifiers::RSHIFT
        );
        assert_eq!(
            get_modifiers(CGEventFlags(NX_DEVICERCMDKEYMASK)),
            Modifiers::RCMD
        );
        assert_eq!(
            get_modifiers(CGEventFlags(NX_DEVICERCTLKEYMASK)),
            Modifiers::RCTRL
        );
    }

    #[test]
    fn both_sides_of_same_modifier() {
        let flags = NX_DEVICELALTKEYMASK | NX_DEVICERALTKEYMASK;
        assert_eq!(get_modifiers(CGEventFlags(flags)), Modifiers::ALT);
    }

    #[test]
    fn multiple_different_modifiers() {
        let flags = NX_DEVICELCTLKEYMASK | NX_DEVICELALTKEYMASK;
        assert_eq!(
            get_modifiers(CGEventFlags(flags)),
            Modifiers::LCTRL | Modifiers::LALT
        );
    }

    #[test]
    fn mixed_sides_across_groups() {
        let flags = NX_DEVICELCMDKEYMASK | NX_DEVICERALTKEYMASK | NX_DEVICERSHIFTKEYMASK;
        assert_eq!(
            get_modifiers(CGEventFlags(flags)),
            Modifiers::LCMD | Modifiers::RALT | Modifiers::RSHIFT
        );
    }

    #[test]
    fn device_independent_flags_fill_missing_side_information() {
        let generic =
            CGEventFlags::MaskAlternate | CGEventFlags::MaskControl | CGEventFlags::MaskCommand;
        assert_eq!(
            get_modifiers(generic),
            Modifiers::ALT | Modifiers::CTRL | Modifiers::CMD
        );

        let generic_and_left_alt = CGEventFlags(generic.0 | NX_DEVICELALTKEYMASK);
        assert_eq!(
            get_modifiers(generic_and_left_alt),
            Modifiers::LALT | Modifiers::CTRL | Modifiers::CMD
        );
    }
    #[test]
    fn secondary_fn_flag_is_not_ignored() {
        // Ensure we don't accidentally filter out the fn mask as "device independent"
        assert_eq!(
            get_modifiers(CGEventFlags(NX_DEVICEFNKEYMASK)),
            Modifiers::FN
        );
    }

    #[test]
    fn only_intercepts_the_explicitly_configured_gesture() {
        assert!(!gesture_should_intercept(None, 3));
        assert!(!gesture_should_intercept(Some(2), 2));
        assert!(gesture_should_intercept(Some(3), 3));
        assert!(!gesture_should_intercept(Some(4), 3));
        assert!(gesture_should_intercept(Some(4), 4));
    }

    #[test]
    fn left_button_events_at_every_display_edge_are_forwarded_unchanged() {
        use objc2_core_graphics::CGMouseButton;

        let (events, receiver) = EventSender::new();
        let mut handler = InputHandler::new(events, Config::default());
        let points = [
            CGPoint::new(0.0, 400.0),
            CGPoint::new(1023.0, 400.0),
            CGPoint::new(400.0, 0.0),
            CGPoint::new(400.0, 767.0),
        ];

        for point in points {
            for (event_type, expected) in [
                (CGEventType::LeftMouseDown, "mouse down"),
                (CGEventType::LeftMouseUp, "mouse up"),
                (CGEventType::LeftMouseDragged, "mouse drag"),
            ] {
                let event = CGEvent::new_mouse_event(None, event_type, point, CGMouseButton::Left)
                    .expect("create a synthetic left-button event");
                assert!(
                    !handler.input_handler(event_type, &event),
                    "the input tap must not intercept {expected} at the display edge"
                );
                let delivered = receiver.try_recv().expect("the event must be forwarded");
                match (delivered, event_type) {
                    (
                        Event::MouseDown {
                            point: delivered,
                            modifiers,
                        },
                        CGEventType::LeftMouseDown,
                    )
                    | (
                        Event::MouseUp {
                            point: delivered,
                            modifiers,
                        },
                        CGEventType::LeftMouseUp,
                    )
                    | (
                        Event::MouseDragged {
                            point: delivered,
                            modifiers,
                        },
                        CGEventType::LeftMouseDragged,
                    ) => {
                        assert_eq!(delivered, point);
                        assert_eq!(modifiers, Modifiers::empty());
                    }
                    (other, _) => panic!("expected a plain mouse event, got {other:?}"),
                }
            }
        }
    }
}

#[cfg(test)]
mod scroll_chord_tests {
    use super::*;

    #[test]
    fn a_scroll_direction_round_trips_through_its_trigger_name() {
        for direction in [
            ScrollDirection::Up,
            ScrollDirection::Down,
            ScrollDirection::Left,
            ScrollDirection::Right,
        ] {
            assert_eq!(
                ScrollDirection::from_trigger(direction.as_str()),
                Some(direction),
                "{direction:?} must parse back from its own trigger name"
            );
        }
        assert_eq!(
            ScrollDirection::from_trigger("h"),
            None,
            "a key name is not a scroll direction"
        );
    }

    #[test]
    fn the_dominant_axis_names_the_direction() {
        // Positive horizontal scrolls right, positive vertical scrolls up; the
        // axis with more movement wins, and a still event names nothing.
        assert_eq!(
            ScrollDirection::from_delta(3.0, 0.5),
            Some(ScrollDirection::Right)
        );
        assert_eq!(
            ScrollDirection::from_delta(-3.0, 0.5),
            Some(ScrollDirection::Left)
        );
        assert_eq!(
            ScrollDirection::from_delta(0.5, 3.0),
            Some(ScrollDirection::Up)
        );
        assert_eq!(
            ScrollDirection::from_delta(0.5, -3.0),
            Some(ScrollDirection::Down)
        );
        assert_eq!(ScrollDirection::from_delta(0.0, 0.0), None);
    }

    #[test]
    fn a_step_fires_once_per_configured_distance_and_keeps_the_remainder() {
        let mut accumulated = 0.0;
        assert!(!step_fires(&mut accumulated, 0.4, 1.0));
        assert!(!step_fires(&mut accumulated, 0.4, 1.0));
        assert!(
            step_fires(&mut accumulated, 0.4, 1.0),
            "1.2 reaches one step"
        );
        assert!(
            accumulated < 1.0,
            "the remainder carries into the next step"
        );
        assert!(
            !step_fires(&mut accumulated, 0.1, 1.0),
            "a fast gesture does not carry over into extra actions"
        );
        let mut fast = 0.0;
        assert!(step_fires(&mut fast, 2.5, 1.0), "a large sample fires");
        assert!(
            step_fires(&mut fast, 0.0, 1.0),
            "the leftover distance still counts"
        );
    }

    #[test]
    fn a_step_ignores_the_direction_it_arrived_from() {
        let mut accumulated = 0.0;
        assert!(!step_fires(&mut accumulated, -0.6, 1.0));
        assert!(
            step_fires(&mut accumulated, 0.6, 1.0),
            "distance accumulates by magnitude"
        );
    }
}

#[cfg(test)]
mod scroll_event_name_tests {
    use super::*;

    #[test]
    fn a_scroll_event_name_carries_its_direction() {
        for (name, direction) in [
            ("scrollup", ScrollDirection::Up),
            ("scrolldown", ScrollDirection::Down),
            ("scrollleft", ScrollDirection::Left),
            ("scrollright", ScrollDirection::Right),
        ] {
            assert_eq!(
                ScrollTrigger::from_trigger(name),
                Some(ScrollTrigger::Scroll(direction))
            );
        }
    }

    #[test]
    fn a_swipe_event_name_carries_its_fingers_and_direction() {
        assert_eq!(
            ScrollTrigger::from_trigger("swipe3up"),
            Some(ScrollTrigger::Swipe {
                fingers: 3,
                direction: ScrollDirection::Up
            })
        );
        assert_eq!(
            ScrollTrigger::from_trigger("swipe4left"),
            Some(ScrollTrigger::Swipe {
                fingers: 4,
                direction: ScrollDirection::Left
            })
        );
        // One finger is not a swipe, and macOS reports at most five.
        assert_eq!(ScrollTrigger::from_trigger("swipe1up"), None);
        assert_eq!(ScrollTrigger::from_trigger("swipe6up"), None);
        // A direction word alone is not a scroll event.
        assert_eq!(ScrollTrigger::from_trigger("up"), None);
        // A key name stays a key name.
        assert_eq!(ScrollTrigger::from_trigger("h"), None);
    }

    #[test]
    fn a_trigger_reports_the_finger_count_only_for_a_swipe() {
        assert_eq!(
            ScrollTrigger::Scroll(ScrollDirection::Up).fingers(),
            None,
            "a wheel has no finger count"
        );
        assert_eq!(
            ScrollTrigger::Swipe {
                fingers: 3,
                direction: ScrollDirection::Down
            }
            .fingers(),
            Some(3)
        );
    }
}
