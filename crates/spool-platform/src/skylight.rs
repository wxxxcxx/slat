use libloading::Library;
use objc2_core_foundation::{
    CFArray, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGSize,
};
use objc2_core_graphics::{
    CGEvent, CGEventFlags, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventType,
};
use spool_domain::{
    DisplayId, ReadError, SpaceId, SpaceSwitchOutcome, SpaceType, WindowId, WindowLimits,
};
use std::collections::BTreeSet;
use std::ptr::NonNull;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const SKYLIGHT_PATH: &str = "/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight";
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ManagedDisplaySpaces {
    pub display_id: DisplayId,
    pub spaces: Vec<(SpaceId, SpaceType)>,
    pub current_space: Option<SpaceId>,
}

#[derive(Clone, Copy)]
struct SkyLightApi {
    main_connection_id: unsafe extern "C" fn() -> i32,
    get_active_space: unsafe extern "C" fn(i32) -> u64,
    copy_managed_display_spaces: unsafe extern "C" fn(i32) -> *mut CFArray,
    copy_spaces_for_windows: unsafe extern "C" fn(i32, i32, *const CFArray) -> *mut CFArray,
    window_query_windows: unsafe extern "C" fn(i32, *const CFArray, isize) -> *mut CFType,
    window_query_result_copy_windows: unsafe extern "C" fn(*const CFType) -> *mut CFType,
    window_iterator_advance: unsafe extern "C" fn(*const CFType) -> bool,
    window_iterator_get_window_id: unsafe extern "C" fn(*const CFType) -> u32,
    window_iterator_get_constraints:
        unsafe extern "C" fn(*const CFType, *mut CGSize, *mut CGSize, *mut CGSize),
}

pub(crate) fn active_space() -> Result<SpaceId, ReadError> {
    let api = api()?;
    let connection = unsafe { (api.main_connection_id)() };
    Ok(SpaceId(unsafe { (api.get_active_space)(connection) }))
}

pub(crate) fn managed_display_spaces() -> Result<Vec<ManagedDisplaySpaces>, ReadError> {
    let api = api()?;
    let connection = unsafe { (api.main_connection_id)() };
    let pointer = unsafe { (api.copy_managed_display_spaces)(connection) };
    let array = created_array(pointer, "SLSCopyManagedDisplaySpaces")?;
    let array = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(array) };
    let mut displays = Vec::with_capacity(array.len());
    for index in 0..array.len() {
        let Some(entry) = array.get(index) else {
            continue;
        };
        let Ok(dictionary) = entry.downcast::<CFDictionary>() else {
            continue;
        };
        let dictionary =
            unsafe { CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(dictionary) };
        let Some(display_id) = string_value(&dictionary, "Display Identifier") else {
            continue;
        };
        let mut spaces = Vec::new();
        if let Some(value) = dictionary.get(&CFString::from_static_str("Spaces"))
            && let Ok(raw_spaces) = value.downcast::<CFArray>()
        {
            let raw_spaces = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(raw_spaces) };
            for space_index in 0..raw_spaces.len() {
                let Some(raw_space) = raw_spaces.get(space_index) else {
                    continue;
                };
                let Ok(space_dictionary) = raw_space.downcast::<CFDictionary>() else {
                    continue;
                };
                let space_dictionary = unsafe {
                    CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(space_dictionary)
                };
                if let Some(space_id) = space_id(&space_dictionary) {
                    let space_type = number_value(&space_dictionary, "type")
                        .map(|value| SpaceType::from_raw(value as i32))
                        .unwrap_or(SpaceType::Other(-1));
                    spaces.push((space_id, space_type));
                }
            }
        }
        let current_space = dictionary
            .get(&CFString::from_static_str("Current Space"))
            .and_then(|value| value.downcast::<CFDictionary>().ok())
            .map(|value| unsafe {
                CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(value)
            })
            .and_then(|dictionary| space_id(&dictionary));
        displays.push(ManagedDisplaySpaces {
            display_id: DisplayId(display_id),
            spaces,
            current_space,
        });
    }
    Ok(displays)
}

pub(crate) fn spaces_for_window(window_id: WindowId) -> Result<Vec<SpaceId>, ReadError> {
    let api = api()?;
    let connection = unsafe { (api.main_connection_id)() };
    let window_number = CFNumber::new_i32(window_id.0 as i32);
    let windows = CFArray::from_retained_objects(&[window_number]);
    let pointer = unsafe { (api.copy_spaces_for_windows)(connection, 0x7, windows.as_opaque()) };
    let array = created_array(pointer, "SLSCopySpacesForWindows")?;
    let array = unsafe { CFRetained::cast_unchecked::<CFArray<CFNumber>>(array) };
    let mut spaces = Vec::with_capacity(array.len());
    for index in 0..array.len() {
        if let Some(number) = array.get(index)
            && let Some(value) = number.as_i64()
        {
            spaces.push(SpaceId(value as u64));
        }
    }
    Ok(spaces)
}

pub(crate) fn constraints(window_id: WindowId) -> Result<WindowLimits, ReadError> {
    let api = api()?;
    let connection = unsafe { (api.main_connection_id)() };
    let window_number = CFNumber::new_i32(window_id.0 as i32);
    let windows = CFArray::from_retained_objects(&[window_number]);
    let query_pointer = unsafe { (api.window_query_windows)(connection, windows.as_opaque(), 1) };
    let query = created_type(query_pointer, "SLSWindowQueryWindows")?;
    let iterator_pointer = unsafe { (api.window_query_result_copy_windows)(&*query) };
    let iterator = created_type(iterator_pointer, "SLSWindowQueryResultCopyWindows")?;
    while unsafe { (api.window_iterator_advance)(&*iterator) } {
        if unsafe { (api.window_iterator_get_window_id)(&*iterator) } != window_id.0 {
            continue;
        }
        let mut minimum = CGSize::new(0.0, 0.0);
        let mut maximum = CGSize::new(0.0, 0.0);
        let mut current = CGSize::new(0.0, 0.0);
        unsafe {
            (api.window_iterator_get_constraints)(
                &*iterator,
                &mut minimum,
                &mut maximum,
                &mut current,
            )
        }
        let (min_width, min_width_known) = constraint_minimum(minimum.width);
        let (min_height, min_height_known) = constraint_minimum(minimum.height);
        let (max_width, max_width_known) = constraint_maximum(maximum.width);
        let (max_height, max_height_known) = constraint_maximum(maximum.height);
        return Ok(WindowLimits {
            min_width,
            min_height,
            max_width,
            max_height,
            min_width_known,
            min_height_known,
            max_width_known,
            max_height_known,
        });
    }
    Err(ReadError::Platform(format!(
        "WindowServer returned no constraints for window #{}",
        window_id.0
    )))
}

fn api() -> Result<&'static SkyLightApi, ReadError> {
    static API: OnceLock<Result<SkyLightApi, String>> = OnceLock::new();
    API.get_or_init(load_api)
        .as_ref()
        .map_err(|error| ReadError::Unavailable(format!("SkyLight read capabilities ({error})")))
}

fn load_api() -> Result<SkyLightApi, String> {
    let library = Box::leak(Box::new(unsafe {
        Library::new(SKYLIGHT_PATH).map_err(|error| format!("dlopen SkyLight: {error}"))?
    }));
    macro_rules! symbol {
        ($name:literal, $type:ty) => {{
            let symbol = unsafe {
                library
                    .get::<$type>(concat!($name, "\0").as_bytes())
                    .map_err(|error| format!("missing {}: {error}", $name))?
            };
            *symbol
        }};
    }
    Ok(SkyLightApi {
        main_connection_id: symbol!("SLSMainConnectionID", unsafe extern "C" fn() -> i32),
        get_active_space: symbol!("SLSGetActiveSpace", unsafe extern "C" fn(i32) -> u64),
        copy_managed_display_spaces: symbol!(
            "SLSCopyManagedDisplaySpaces",
            unsafe extern "C" fn(i32) -> *mut CFArray
        ),
        copy_spaces_for_windows: symbol!(
            "SLSCopySpacesForWindows",
            unsafe extern "C" fn(i32, i32, *const CFArray) -> *mut CFArray
        ),
        window_query_windows: symbol!(
            "SLSWindowQueryWindows",
            unsafe extern "C" fn(i32, *const CFArray, isize) -> *mut CFType
        ),
        window_query_result_copy_windows: symbol!(
            "SLSWindowQueryResultCopyWindows",
            unsafe extern "C" fn(*const CFType) -> *mut CFType
        ),
        window_iterator_advance: symbol!(
            "SLSWindowIteratorAdvance",
            unsafe extern "C" fn(*const CFType) -> bool
        ),
        window_iterator_get_window_id: symbol!(
            "SLSWindowIteratorGetWindowID",
            unsafe extern "C" fn(*const CFType) -> u32
        ),
        window_iterator_get_constraints: symbol!(
            "SLSWindowIteratorGetConstraints",
            unsafe extern "C" fn(*const CFType, *mut CGSize, *mut CGSize, *mut CGSize)
        ),
    })
}

unsafe extern "C" {
    /// The clock a CGEvent timestamp is expressed in. Only consulted when a
    /// freshly created event reports a zero timestamp, so the serialized IOHID
    /// payload still carries a plausible one.
    fn mach_absolute_time() -> u64;
}

/// How long the readback waits for the WindowServer composite to settle after
/// the gesture. A non-animated switch lands in a few frames; the budget only
/// absorbs a slow display and the composite readback that follows.
const SWITCH_DEADLINE: Duration = Duration::from_secs(2);
const SWITCH_POLL: Duration = Duration::from_millis(50);

/// How long the `system` transport waits for its own chord to clear this
/// process's consuming session tap before handing over to the readback.
///
/// The tap callback only runs when the main thread returns to its run loop, and
/// a synthetic HID chord normally passes it in a few milliseconds. This is a
/// bound on *dispatching* the input, not on the Space transition ("must have
/// happened", never "waited for"); the two-criterion readback still decides
/// success. A chord that has not been observed by then is left to the
/// readback's own deadline rather than reported as success.
const INPUT_DISPATCH_DEADLINE: Duration = Duration::from_millis(100);
/// One run-loop turn while waiting for the chord to clear the tap.
const INPUT_PUMP_INTERVAL: Duration = Duration::from_millis(2);

/// Private CGEvent fields used by the SIP-on gesture yabai ships.
/// They are not public API and may move between macOS releases; the switch
/// reports a failure instead of guessing when the readback never settles.
const GESTURE_EVENT_TYPE: objc2_core_graphics::CGEventField = objc2_core_graphics::CGEventField(55);
const GESTURE_HID_TYPE: objc2_core_graphics::CGEventField = objc2_core_graphics::CGEventField(110);
const SWIPE_MOTION: objc2_core_graphics::CGEventField = objc2_core_graphics::CGEventField(123);
const SWIPE_PROGRESS: objc2_core_graphics::CGEventField = objc2_core_graphics::CGEventField(124);
const SWIPE_POSITION_X: objc2_core_graphics::CGEventField = objc2_core_graphics::CGEventField(125);
const SWIPE_VELOCITY_X: objc2_core_graphics::CGEventField = objc2_core_graphics::CGEventField(129);
const GESTURE_PHASE: objc2_core_graphics::CGEventField = objc2_core_graphics::CGEventField(132);
/// Animated transport keycodes (virtual key 0x7b/0x7c). Values and flags are
/// the ones measured in `.scratch/space-switch-animation/prototype.md`.
const LEFT_ARROW_KEYCODE: u16 = 0x7b;
const RIGHT_ARROW_KEYCODE: u16 = 0x7c;

/// `kCGSEventDockControl`: the event the Dock reads the swipe from.
const DOCK_CONTROL_EVENT_TYPE: i64 = 30;
/// `kCGSEventGesture`: macOS 27 requires one of these right after every
/// DockControl event; a lone DockControl event is dropped without it.
const COMPANION_GESTURE_EVENT_TYPE: i64 = 29;
/// `kIOHIDEventTypeDockSwipe`.
const DOCK_SWIPE_HID_TYPE: i64 = 23;
/// `kCGGestureMotionHorizontal`.
const HORIZONTAL_SWIPE_MOTION: i64 = 1;

const SWIPE_PHASE_BEGAN: u8 = 1;
const SWIPE_PHASE_CHANGED: u8 = 2;
const SWIPE_PHASE_ENDED: u8 = 4;

/// The progress and fling values from the construction measured on macOS 27
/// (`.scratch/space-restore-bug/gesture-landing.md`): 10/10 switches in
/// 56–80 ms with no double-Space composite. The progress is deliberately not
/// near zero: `1e-4` switches but lands on a black Space. Only `instant` uses
/// this flat value; `stretch` must run an increasing curve instead.
const SWIPE_PROGRESS_VALUE: f64 = 0.1;
/// Peak amplitude of the stretch curve (prototype §推荐参数). A constant 0.1
/// produces a stationary offset, not an animation.
const STRETCH_PROGRESS_AMPLITUDE: f64 = 0.9;
/// Interval between stretch events, about 60 Hz (prototype §推荐参数).
const STRETCH_STEP_INTERVAL: Duration = Duration::from_millis(16);
/// Pause between the full sequences of two Spaces in one switch. The duration
/// is not multiplied by `delta`; the prototype measured T=250/delta=2 at 344 ms.
const STRETCH_GROUP_GAP: Duration = Duration::from_millis(30);
const SWIPE_POSITION_VALUE: f64 = 0.1;
const SWIPE_FLING_VELOCITY: f64 = 9999.0;

/// CGEvent field carrying the serialized raw IOHID queue (0x106D). The plain
/// setters cannot write it, so it is appended to the event's serialized form.
const RAW_IOHID_PAYLOAD_TAG: u16 = 4205;

// IOHID queue payload layout, as serialized by the measured construction.
// Everything is little-endian; field names follow the reverse-engineered
// `IOHIDSystemQueueElementHeader` / `IOHIDFluidTouchGestureData` /
// `IOHIDVelocityEventData` layout.
const QUEUE_HEADER_SIZE: u32 = 28;
const FLUID_TOUCH_GESTURE_SIZE: u32 = 40;
const FLUID_TOUCH_GESTURE_TYPE: u32 = 23;
const VELOCITY_EVENT_SIZE: u32 = 28;
const VELOCITY_EVENT_TYPE: u32 = 9;
const DOCK_PRIMARY_GESTURE_FLAVOR: u16 = 3;

/// The WindowServer's menu-bar window for one Space. Two of these on screen at
/// once, belonging to different Spaces, is the composite state this switch
/// must never leave behind.
const WINDOW_SERVER_OWNER: &str = "Window Server";
const MENU_BAR_LAYER: i32 = 24;

/// Switch the display's current Space by asking the system to perform its own
/// transition.
///
/// The private `SLSManagedDisplaySetCurrentSpace` write is deliberately not
/// used: it updates the current-Space pointer without the shown-Space
/// bookkeeping, and the WindowServer keeps compositing the departed Space next
/// to the new one. A failure is reported as a failure; there is no quiet
/// fallback that could leave that state behind (ADR-0033, pending).
/// `mode` selects the synthesized transition; `duration_ms` is the configured
/// length of the `stretch` animation and is ignored by the other modes.
pub(crate) fn switch_space(
    space: SpaceId,
    display: &DisplayId,
    mode: spool_domain::SpaceSwitchAnimation,
    duration_ms: u32,
    origin: Option<SpaceId>,
    interrupted: &dyn Fn() -> bool,
) -> SpaceSwitchOutcome {
    switch_space_with_transport(space, display, mode, duration_ms, origin, interrupted)
}

/// All modes share inventory, delta and readback; only step 3 (the synthesized
/// events) diverges: `system` posts the Ctrl+Fn chord on the HID tap, `stretch`
/// posts the timed gesture, and `instant` posts the single-group swipe.
fn switch_space_with_transport(
    space: SpaceId,
    display: &DisplayId,
    mode: spool_domain::SpaceSwitchAnimation,
    duration_ms: u32,
    origin: Option<SpaceId>,
    interrupted: &dyn Fn() -> bool,
) -> SpaceSwitchOutcome {
    switch_space_with_transport_and_wait(
        space,
        display,
        mode,
        duration_ms,
        &SystemSyntheticInputWait,
        origin,
        interrupted,
    )
}

/// The physical side of a switch: post the synthesized events and bound how
/// long to wait for them to land.
///
/// Split from the readback policy so a deterministic test can drive the whole
/// gesture → settle → readback path without posting real events or reading a
/// live WindowServer.
trait SyntheticInputWait {
    /// Post the transition events; `false` means construction or posting
    /// failed, which is reported as `Unsupported`, not a silent success.
    fn post(
        &self,
        mode: spool_domain::SpaceSwitchAnimation,
        delta: isize,
        duration_ms: u32,
    ) -> bool;
    /// Block until the posted input may have left this process's event path, or
    /// return without waiting when it will not for this mode.
    fn wait_until_dispatched(&self, mode: spool_domain::SpaceSwitchAnimation, delta: isize);
}

/// The real transport. The wait is not cosmetic: the daemon owns a consuming
/// session event tap whose run-loop source is on the main thread, and a
/// `system` chord posted to the HID tap queues *behind* that tap. If the main
/// thread sleeps through the readback instead of returning to its run loop, the
/// tap callback that would release the chord never runs and the switch cannot
/// land before the deadline. This is the event-path analogue of ADR-0014's
/// "event paths must not block input": the path must not synchronously await an
/// effect on the same thread that owns the consuming tap.
struct SystemSyntheticInputWait;

/// The transport for a switch that must not post anything: a zero-step
/// dispatch whose in-flight gesture is already heading at the target
/// (ADR-0039 third revision). It contributes no events and no dispatch wait;
/// the switch's whole job is the bounded readback that confirms the landing.
struct SkipPost;

impl SyntheticInputWait for SkipPost {
    fn post(
        &self,
        _mode: spool_domain::SpaceSwitchAnimation,
        _delta: isize,
        _duration_ms: u32,
    ) -> bool {
        true
    }

    fn wait_until_dispatched(&self, _mode: spool_domain::SpaceSwitchAnimation, _delta: isize) {}
}

impl SyntheticInputWait for SystemSyntheticInputWait {
    fn post(
        &self,
        mode: spool_domain::SpaceSwitchAnimation,
        delta: isize,
        duration_ms: u32,
    ) -> bool {
        match mode {
            spool_domain::SpaceSwitchAnimation::System => post_animated_space_shortcut(delta),
            spool_domain::SpaceSwitchAnimation::Stretch => {
                post_native_space_gesture(delta, duration_ms)
            }
            spool_domain::SpaceSwitchAnimation::Instant => post_native_space_gesture_instant(delta),
        }
    }

    fn wait_until_dispatched(&self, mode: spool_domain::SpaceSwitchAnimation, _delta: isize) {
        // Only the `system` chord is a keyboard event, and only it can be
        // swallowed by this process's own session tap. The gestures travel a
        // path the tap never observes.
        if mode_needs_dispatch_wait(mode) {
            pump_until_input_dispatched();
        }
    }
}

/// Whether a transition mode's synthesized input can queue behind this
/// process's own consuming session tap.
///
/// `system` is the only keyboard-event transport, so it is the only one that
/// needs the dispatch wait; `stretch` and `instant` post gesture events the
/// hotkey tap never observes and keep their original readback timing.
fn mode_needs_dispatch_wait(mode: spool_domain::SpaceSwitchAnimation) -> bool {
    mode == spool_domain::SpaceSwitchAnimation::System
}

fn switch_space_with_transport_and_wait(
    space: SpaceId,
    display: &DisplayId,
    mode: spool_domain::SpaceSwitchAnimation,
    duration_ms: u32,
    wait: &dyn SyntheticInputWait,
    origin: Option<SpaceId>,
    interrupted: &dyn Fn() -> bool,
) -> SpaceSwitchOutcome {
    let inventory = match managed_display_spaces() {
        Ok(inventory) => inventory,
        Err(_) => return SpaceSwitchOutcome::Unsupported,
    };
    let Some(entry) = inventory
        .iter()
        .find(|candidate| &candidate.display_id == display)
    else {
        return SpaceSwitchOutcome::Unsupported;
    };
    let Some(current) = entry.current_space else {
        return SpaceSwitchOutcome::Unsupported;
    };
    let order = entry
        .spaces
        .iter()
        .map(|(space, _)| *space)
        .collect::<Vec<_>>();
    let Some((delta, post_gesture)) = chained_gesture_delta(&order, current, origin, space) else {
        return SpaceSwitchOutcome::Unsupported;
    };

    if delta == 0 && origin.is_none() {
        // Nothing is in flight and the display already reports the target.
        return if readback_settled(&inventory, display, space) {
            SpaceSwitchOutcome::Noop
        } else {
            // The composite still carries a second Space's menu bar. There is
            // no gesture to make; report the residual state instead of
            // claiming a clean switch.
            SpaceSwitchOutcome::Failed
        };
    }

    if !post_gesture {
        // Zero steps from the in-flight transition's target: a gesture is
        // already heading here, so posting another would double the steps.
        // Wait for that transition to land and confirm it by readback —
        // still interruptible by a newer request, which then chains from
        // this target.
        return settle_after_post(
            mode,
            0,
            duration_ms,
            &SkipPost,
            SWITCH_DEADLINE,
            interrupted,
            || managed_display_spaces().ok(),
            |inventory| readback_settled(inventory, display, space),
            Instant::now,
            readback_sleep,
        );
    }

    // Synthetic input only reaches other processes while this one holds
    // Accessibility. Posting without it would time out as a failed switch with
    // no clue why, so the transport is reported as unavailable instead.
    if !crate::accessibility::accessibility_granted() {
        return SpaceSwitchOutcome::Unsupported;
    }

    settle_after_post(
        mode,
        delta,
        duration_ms,
        wait,
        SWITCH_DEADLINE,
        interrupted,
        || managed_display_spaces().ok(),
        |inventory| readback_settled(inventory, display, space),
        Instant::now,
        readback_sleep,
    )
}

/// The gesture step count for a switch, and whether a gesture must be posted
/// at all (ADR-0039 third revision).
///
/// Without an in-flight `origin` the steps count from the live current Space,
/// as always. With one, the steps count from the in-flight transition's
/// target: the transport is step-relative, and the live current still reads as
/// the *pre-transition* Space until the transition lands, so counting from it
/// stacks the two gestures and lands past the target. A zero step count with
/// an origin means a gesture is already heading at the target — post nothing
/// and wait for it.
fn chained_gesture_delta(
    order: &[SpaceId],
    live_current: SpaceId,
    origin: Option<SpaceId>,
    target: SpaceId,
) -> Option<(isize, bool)> {
    let base = origin.unwrap_or(live_current);
    let delta = native_space_gesture_delta(order, base, target)?;
    Some((delta, delta != 0 || origin.is_none()))
}

/// One readback turn that keeps this process's event path serviced.
///
/// The hotkey tap's run-loop source lives on the main thread; a plain
/// `std::thread::sleep` leaves the thread off the run loop for the whole
/// readback, so a keystroke queued at the consuming tap during the switch can
/// wait past the system's tap timeout. The tap is then reported disabled and
/// that keystroke reaches the foreground application unintercepted — the
/// "sometimes a character appears" residue of the switch failure path. On the
/// main thread the turn runs the run loop instead, same wall-clock budget,
/// which keeps the tap serviced; off the main thread there is no run loop to
/// pump, so the plain sleep is kept.
fn readback_sleep(duration: Duration) {
    if is_main_thread() {
        pump_run_loop_for(duration);
    } else {
        std::thread::sleep(duration);
    }
}

/// Post, give the chord a bounded chance to clear this process's own consuming
/// tap, then decide the outcome only from real readback facts.
///
/// The readback budget starts *after* the post: `stretch` posts over
/// `duration_ms`, and charging that time to the readback would silently shorten
/// its budget. Generic over the dispatch wait, the readback, the clock and the
/// sleep so a deterministic test can prove the ordering (post → wait → readback)
/// and the deadline without posting real events or reading a live WindowServer.
/// The `system` transport's dispatch wait between the post and the first poll is
/// what #112 was missing: sleeping straight into the readback left the chord
/// stuck behind the hotkey tap.
///
/// `interrupted` is checked at the top of every readback turn. A newer
/// Space-switch request sets it (immediate redirection, ADR-0039 third
/// revision): the wait for *this* target ends immediately with `Superseded`,
/// and the superseding switch chains its steps from this switch's target.
/// The posted gesture itself is never truncated — WindowServer absorbs a
/// follow-up chord on top of a running transition on its own.
#[allow(clippy::too_many_arguments)]
fn settle_after_post<Inventory, Read, Settled, Now, Sleep>(
    mode: spool_domain::SpaceSwitchAnimation,
    delta: isize,
    duration_ms: u32,
    wait: &dyn SyntheticInputWait,
    budget: Duration,
    interrupted: &dyn Fn() -> bool,
    mut read_inventory: Read,
    settled: Settled,
    mut now: Now,
    mut sleep: Sleep,
) -> SpaceSwitchOutcome
where
    Read: FnMut() -> Option<Inventory>,
    Settled: Fn(&Inventory) -> bool,
    Now: FnMut() -> Instant,
    Sleep: FnMut(Duration),
{
    if !wait.post(mode, delta, duration_ms) {
        return SpaceSwitchOutcome::Unsupported;
    }
    // Start the budget now, not before the post: a paced `stretch` post already
    // spent `duration_ms`, and that must not come out of the readback window.
    let deadline = now() + budget;
    // Wait for the event to be *dispatched*, never for the Space to change;
    // the readback below is still the only source of success.
    wait.wait_until_dispatched(mode, delta);
    while now() < deadline {
        if interrupted() {
            return SpaceSwitchOutcome::Superseded;
        }
        if let Some(inventory) = read_inventory()
            && settled(&inventory)
        {
            return SpaceSwitchOutcome::Switched;
        }
        sleep(SWITCH_POLL);
    }
    SpaceSwitchOutcome::Failed
}

/// The signed number of gesture steps between two Spaces inside one display's
/// own Space order.
///
/// The order is the display's, not a global sort: two displays interleave their
/// Space IDs, and stepping by the numeric difference would land on the wrong
/// screen. `None` means the gesture cannot be derived (an unreadable current
/// Space, or a Space that does not live on this display).
fn native_space_gesture_delta(
    spaces: &[SpaceId],
    current: SpaceId,
    target: SpaceId,
) -> Option<isize> {
    let current = spaces.iter().position(|space| *space == current)?;
    let target = spaces.iter().position(|space| *space == target)?;
    Some(target as isize - current as isize)
}

/// One phase of one swipe step, carrying the values the macOS 27 Dock accepts.
#[derive(Debug, Clone, Copy, PartialEq)]
struct DockSwipeStep {
    phase: u8,
    progress: f64,
    velocity_x: f64,
}

/// Direction of the synthetic swipe, stated for natural scrolling on (the
/// system default): moving right in this display's Space order posts negative
/// progress and velocity. The measured construction did not flip that sign
/// when natural scrolling is off; such a machine fails the readback instead of
/// reporting a backwards switch as success.
fn swipe_direction(delta: isize) -> f64 {
    if delta > 0 { -1.0 } else { 1.0 }
}

/// The flat-progress triplet preserved exactly from the original construction:
/// one began → changed → ended group per Space (`instant`, and a zero-duration
/// `stretch`).
fn instant_swipe_steps(delta: isize) -> Vec<DockSwipeStep> {
    let direction = swipe_direction(delta);
    let progress = direction * SWIPE_PROGRESS_VALUE;
    let mut steps = Vec::with_capacity(3 * delta.unsigned_abs());
    for _ in 0..delta.unsigned_abs() {
        for phase in [SWIPE_PHASE_BEGAN, SWIPE_PHASE_CHANGED, SWIPE_PHASE_ENDED] {
            steps.push(DockSwipeStep {
                phase,
                progress,
                velocity_x: if phase == SWIPE_PHASE_ENDED {
                    direction * SWIPE_FLING_VELOCITY
                } else {
                    0.0
                },
            });
        }
    }
    steps
}

/// Number of changed-phase ticks for a stretch duration: `round(T / 16 ms)`.
/// Zero duration means no stretch at all (the caller falls back to one instant
/// group), but the mode itself is unchanged.
fn stretch_step_count(duration_ms: u32) -> usize {
    let interval = STRETCH_STEP_INTERVAL.as_millis() as u32;
    ((duration_ms as f64 / interval as f64).round()) as usize
}

/// Ease-in-out progress for tick `i` of `steps` (prototype §推荐参数):
/// `direction * 0.9 * (0.5 - 0.5 * cos(pi * i / steps))`.
fn stretch_progress(direction: f64, i: usize, steps: usize) -> f64 {
    if steps == 0 {
        return 0.0;
    }
    let u = i as f64 / steps as f64;
    direction * STRETCH_PROGRESS_AMPLITUDE * (0.5 - 0.5 * (std::f64::consts::PI * u).cos())
}

/// One full stretch sequence: began at progress(0), then `steps` changed
/// events with increasing progress, then ended carrying the last progress and
/// the direction's fling velocity. `delta > 1` repeats this sequence once per
/// Space with a 30 ms gap between groups, never a longer per-group duration.
fn stretch_swipe_steps(delta: isize, duration_ms: u32) -> Vec<DockSwipeStep> {
    let direction = swipe_direction(delta);
    let steps = stretch_step_count(duration_ms);
    let groups = delta.unsigned_abs();
    let mut events = Vec::with_capacity(groups * (steps + 2));
    for _ in 0..groups {
        events.extend(stretch_group_steps_for_direction(direction, steps));
    }
    events
}

/// One stretch group's events for a known direction and tick count.
fn stretch_group_steps_for_direction(direction: f64, steps: usize) -> Vec<DockSwipeStep> {
    let mut events = Vec::with_capacity(steps + 2);
    events.push(DockSwipeStep {
        phase: SWIPE_PHASE_BEGAN,
        progress: stretch_progress(direction, 0, steps),
        velocity_x: 0.0,
    });
    for i in 0..steps {
        events.push(DockSwipeStep {
            phase: SWIPE_PHASE_CHANGED,
            progress: stretch_progress(direction, i, steps),
            velocity_x: 0.0,
        });
    }
    events.push(DockSwipeStep {
        phase: SWIPE_PHASE_ENDED,
        progress: stretch_progress(direction, steps, steps),
        velocity_x: direction * SWIPE_FLING_VELOCITY,
    });
    events
}

/// Delay before each event of a stretch switch, one entry per built event.
///
/// The whole switch is paced against a single cumulative deadline inside one
/// `duration_ms` window, exactly like the prototype: group 1 spreads
/// `began → ended` across T, and every later group waits [`STRETCH_GROUP_GAP`]
/// and then posts immediately because the shared deadline has already passed.
/// So `delta=2` costs about `T + 30 ms`, not `2T`; the configured duration is
/// never multiplied by delta.
///
/// This is pure scheduling arithmetic (posting time is not modelled); the
/// caller paces each real event against the accumulated deadline so real
/// posting overhead does not stretch the window either.
fn stretch_pacing(delta: isize, duration_ms: u32) -> Vec<Duration> {
    let steps = stretch_step_count(duration_ms);
    let per_group = steps + 2;
    let groups = delta.unsigned_abs();
    let mut delays = Vec::with_capacity(groups * per_group);
    let mut scheduled = Duration::ZERO;
    for group in 0..groups {
        for index in 0..per_group {
            let target =
                Duration::from_millis((index as u64 * u64::from(duration_ms)) / (steps as u64 + 1));
            // The gap before a later group belongs to that group's first
            // event, so there is exactly one delay per built event.
            let gap = if index == 0 && group > 0 {
                STRETCH_GROUP_GAP
            } else {
                Duration::ZERO
            };
            let wait = gap + target.saturating_sub(scheduled + gap);
            delays.push(wait);
            scheduled += wait;
        }
    }
    delays
}

/// The full event sequence for one switch. `instant` (and a zero-duration
/// `stretch`) keeps the original began → changed → ended triplet per Space.
#[cfg(test)]
fn dock_swipe_steps(
    delta: isize,
    mode: spool_domain::SpaceSwitchAnimation,
    duration_ms: u32,
) -> Vec<DockSwipeStep> {
    if delta == 0 {
        return Vec::new();
    }
    if mode == spool_domain::SpaceSwitchAnimation::Stretch && duration_ms > 0 {
        stretch_swipe_steps(delta, duration_ms)
    } else {
        instant_swipe_steps(delta)
    }
}

/// Pre-build and augment every event before posting any: construction failure
/// must not leave the Dock inside a partial gesture.
fn build_gesture_pairs(
    steps: Vec<DockSwipeStep>,
) -> Option<Vec<(CFRetained<CGEvent>, CFRetained<CGEvent>)>> {
    let mut pairs = Vec::with_capacity(steps.len());
    for step in steps {
        let dock = augmented_dock_swipe(&step)?;
        let companion = companion_gesture_event()?;
        pairs.push((dock, companion));
    }
    Some(pairs)
}

fn post_pairs(pairs: Vec<(CFRetained<CGEvent>, CFRetained<CGEvent>)>) {
    for (dock, companion) in pairs {
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&dock));
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&companion));
    }
}

/// The original instant switch: one flat triplet per Space, posted back to
/// back.
fn post_native_space_gesture_instant(delta: isize) -> bool {
    if delta == 0 {
        return true;
    }
    let Some(pairs) = build_gesture_pairs(instant_swipe_steps(delta)) else {
        return false;
    };
    post_pairs(pairs);
    true
}

/// A stretch switch: one event sequence per Space, all paced against a single
/// `duration_ms` deadline (so delta=2 does not double the animation) with a
/// 30 ms gap before each later group.
fn post_native_space_gesture(delta: isize, duration_ms: u32) -> bool {
    if delta == 0 {
        return true;
    }
    if duration_ms == 0 {
        return post_native_space_gesture_instant(delta);
    }
    let Some(built) = build_gesture_pairs(stretch_swipe_steps(delta, duration_ms)) else {
        return false;
    };
    // Pace against the wall clock since the first post, not by summing nominal
    // sleeps: real posting overhead must not push a later group past the
    // shared deadline and stretch the whole switch.
    let delays = stretch_pacing(delta, duration_ms);
    let started = std::time::Instant::now();
    let mut scheduled = Duration::ZERO;
    for ((dock, companion), delay) in built.into_iter().zip(delays) {
        scheduled += delay;
        let elapsed = started.elapsed();
        if scheduled > elapsed {
            std::thread::sleep(scheduled - elapsed);
        }
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&dock));
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&companion));
    }
    true
}

/// The Gesture(29) companion macOS 27 requires after each DockControl event.
fn companion_gesture_event() -> Option<CFRetained<CGEvent>> {
    let event = CGEvent::new(None)?;
    CGEvent::set_flags(Some(&event), CGEventFlags::empty());
    CGEvent::set_integer_value_field(
        Some(&event),
        GESTURE_EVENT_TYPE,
        COMPANION_GESTURE_EVENT_TYPE,
    );
    Some(event)
}

fn augmented_dock_swipe(step: &DockSwipeStep) -> Option<CFRetained<CGEvent>> {
    // A null source keeps the user's held modifiers out of the synthetic
    // event: the switch may be requested from an `alt+<n>` hotkey, and the
    // gesture must not carry that Option flag into the WindowServer.
    let event = CGEvent::new(None)?;
    CGEvent::set_flags(Some(&event), CGEventFlags::empty());
    CGEvent::set_integer_value_field(Some(&event), GESTURE_EVENT_TYPE, DOCK_CONTROL_EVENT_TYPE);
    CGEvent::set_integer_value_field(Some(&event), GESTURE_HID_TYPE, DOCK_SWIPE_HID_TYPE);
    CGEvent::set_integer_value_field(Some(&event), GESTURE_PHASE, i64::from(step.phase));
    CGEvent::set_double_value_field(Some(&event), SWIPE_PROGRESS, step.progress);
    CGEvent::set_integer_value_field(Some(&event), SWIPE_MOTION, HORIZONTAL_SWIPE_MOTION);
    CGEvent::set_double_value_field(Some(&event), SWIPE_POSITION_X, SWIPE_POSITION_VALUE);
    if step.phase == SWIPE_PHASE_ENDED {
        CGEvent::set_double_value_field(Some(&event), SWIPE_VELOCITY_X, step.velocity_x);
    }
    let timestamp = match CGEvent::timestamp(Some(&event)) {
        0 => unsafe { mach_absolute_time() },
        timestamp => timestamp,
    };
    let payload = raw_iohid_payload(timestamp, step);
    augment_with_raw_payload(&event, &payload)
}

/// Appends the raw IOHID payload under field 4205 by round-tripping the event
/// through its serialized form: that field carries a length-prefixed blob and
/// the plain setters cannot write it.
fn augment_with_raw_payload(event: &CGEvent, payload: &[u8]) -> Option<CFRetained<CGEvent>> {
    let data = CGEvent::new_data(None, Some(event))?;
    let mut bytes = data.to_vec();
    // The serialized-event format must be version 2 (header 00 00 00 02).
    if bytes.len() < 4 || bytes[..4] != [0, 0, 0, 2] {
        return None;
    }
    let length = u16::try_from(payload.len()).ok()?;
    bytes.extend_from_slice(&length.to_be_bytes());
    bytes.extend_from_slice(&RAW_IOHID_PAYLOAD_TAG.to_be_bytes());
    bytes.extend_from_slice(payload);
    let data = CFData::from_bytes(&bytes);
    CGEvent::from_data(None, Some(&data))
}

/// Serialized raw IOHID queue: a queue header, one fluid-touch gesture record
/// and — on the ended phase, where the fling velocity is set — one velocity
/// record. macOS 27 validates synthetic Dock swipes against this blob; without
/// it the Dock ignores the gesture.
fn raw_iohid_payload(timestamp: u64, step: &DockSwipeStep) -> Vec<u8> {
    let include_velocity = step.velocity_x != 0.0 || step.phase == SWIPE_PHASE_ENDED;
    let mut payload = Vec::with_capacity(
        (QUEUE_HEADER_SIZE + FLUID_TOUCH_GESTURE_SIZE) as usize
            + if include_velocity {
                VELOCITY_EVENT_SIZE as usize
            } else {
                0
            },
    );
    // IOHIDSystemQueueElementHeader (28 bytes).
    push_le(&mut payload, timestamp);
    push_le(&mut payload, 0u64); // sender_id
    push_le(&mut payload, 0u32); // options
    push_le(&mut payload, 0u32); // attribute_length
    push_le(&mut payload, if include_velocity { 2u32 } else { 1 }); // event_count
    // IOHIDFluidTouchGestureData (40 bytes): 16-byte base + fields.
    push_le(&mut payload, FLUID_TOUCH_GESTURE_SIZE); // base.size
    push_le(&mut payload, FLUID_TOUCH_GESTURE_TYPE); // base.type
    push_le(&mut payload, (u32::from(step.phase) & 0xFF) << 24); // base.options
    payload.extend_from_slice(&[0, 0, 0, 0]); // base.depth + reserved[3]
    push_le(&mut payload, fixed_16_16(SWIPE_POSITION_VALUE)); // position_x
    push_le(&mut payload, fixed_16_16(0.0)); // position_y
    push_le(&mut payload, 0i32); // position_z
    // swipe_mask (field 115 is never set, so the measured event carries 0).
    push_le(&mut payload, 0u32);
    push_le(&mut payload, HORIZONTAL_SWIPE_MOTION as u16); // gesture_motion
    push_le(&mut payload, DOCK_PRIMARY_GESTURE_FLAVOR); // gesture_flavor
    push_le(&mut payload, fixed_16_16(step.progress)); // swipe_progress
    if include_velocity {
        // IOHIDVelocityEventData (28 bytes): 16-byte base + 3 velocities.
        push_le(&mut payload, VELOCITY_EVENT_SIZE); // base.size
        push_le(&mut payload, VELOCITY_EVENT_TYPE); // base.type
        push_le(&mut payload, 0u32); // base.options
        payload.extend_from_slice(&[1, 0, 0, 0]); // base.depth = 1 + reserved
        push_le(&mut payload, fixed_16_16(step.velocity_x)); // velocity_x
        push_le(&mut payload, fixed_16_16(0.0)); // velocity_y
        push_le(&mut payload, 0i32); // velocity_z
    }
    payload
}

/// 16.16 fixed-point, keeping the measured construction's guard against a
/// non-zero `f64` collapsing to a signless zero.
fn fixed_16_16(value: f64) -> i32 {
    let fixed = (value * 65536.0) as i64 as i32;
    if fixed == 0 && value != 0.0 {
        if value > 0.0 { 1 } else { -1 }
    } else {
        fixed
    }
}

fn push_le(bytes: &mut Vec<u8>, value: impl LeBytes) {
    value.push_le(bytes);
}

/// The integer widths the IOHID payload packs, all little-endian.
trait LeBytes {
    fn push_le(self, bytes: &mut Vec<u8>);
}

impl LeBytes for u16 {
    fn push_le(self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.to_le_bytes());
    }
}

impl LeBytes for u32 {
    fn push_le(self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.to_le_bytes());
    }
}

impl LeBytes for u64 {
    fn push_le(self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.to_le_bytes());
    }
}

impl LeBytes for i32 {
    fn push_le(self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.to_le_bytes());
    }
}

/// The animated transport's key chord for one step.
fn space_shortcut(delta: isize) -> Option<(u16, CGEventFlags)> {
    if delta == 0 {
        return None;
    }
    let keycode = if delta > 0 {
        RIGHT_ARROW_KEYCODE
    } else {
        LEFT_ARROW_KEYCODE
    };
    Some((
        keycode,
        CGEventFlags::MaskControl | CGEventFlags::MaskSecondaryFn,
    ))
}

/// The `system` transport: one Ctrl+Fn+arrow down/up pair per Space on the HID
/// tap. Flags are replaced, never merged, so a held `alt` from `switchSpace`
/// cannot ride along. `delta > 1` is left to the system to merge into one
/// animation; it is not split into separate posts with pauses.
fn post_animated_space_shortcut(delta: isize) -> bool {
    let Some((keycode, flags)) = space_shortcut(delta) else {
        return true;
    };
    for _ in 0..delta.unsigned_abs() {
        for key_down in [true, false] {
            let Some(event) = CGEvent::new_keyboard_event(None, keycode, key_down) else {
                return false;
            };
            // Replace, never merge: a held `alt` from the space hotkey must
            // not ride along into the synthetic chord.
            CGEvent::set_flags(Some(&event), flags);
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
        }
    }
    true
}

/// Run the main run loop until this process's synthesized chord has cleared
/// every consuming session tap in front of it.
///
/// A consuming session tap (the daemon's global-hotkey tap) only delivers a
/// queued event once its run-loop source fires, and that source lives on the
/// main thread. Sleeping through the readback keeps the chord stuck at the tap
/// while the tap waits for the thread the readback is holding — the switch then
/// times out with the desktop already moved. Returning to the run loop lets the
/// tap release the chord, which is exactly what lets the switch land.
///
/// "Cleared" is observed, not assumed: a temporary listen-only tap sits just
/// downstream of the consuming tap, so seeing the chord there proves the hotkey
/// tap already let it through. That is the only fact this wait needs; whether
/// the Space actually changed is still read from the WindowServer afterwards.
fn pump_until_input_dispatched() {
    // The gesture travels between processes, so only a run loop can carry it
    // forward; off an AppKit main thread there is nothing to pump, and the
    // observe/readback path is unchanged from before this fix.
    if !is_main_thread() {
        return;
    }
    let deadline = Instant::now() + INPUT_DISPATCH_DEADLINE;
    if let Some(observer) = DispatchObserver::install() {
        while !observer.seen_any() && Instant::now() < deadline {
            pump_run_loop_for(INPUT_PUMP_INTERVAL);
        }
        return;
    }
    // Without an observer the chord cannot be shown to have cleared the tap.
    // Keep returning the thread to its run loop for the whole window anyway:
    // that is what lets the hotkey tap release the chord, and the readback
    // still decides the outcome.
    while Instant::now() < deadline {
        pump_run_loop_for(INPUT_PUMP_INTERVAL);
    }
}

/// One bounded run-loop turn. A zero timeout returns immediately instead of
/// entering the loop, which keeps a missing timer from turning this into a busy
/// spin.
fn pump_run_loop_for(duration: Duration) {
    let seconds = duration.as_secs_f64();
    if seconds <= 0.0 {
        return;
    }
    // `kCFRunLoopDefaultMode` is a common mode and carries the tap's source;
    // the second argument says to return as soon as it handles a source.
    let _ = objc2_core_foundation::CFRunLoop::run_in_mode(
        unsafe { Some(objc2_core_foundation::kCFRunLoopDefaultMode.expect("default mode is set")) },
        seconds,
        false,
    );
}

/// Whether the current thread is the process's AppKit main thread.
fn is_main_thread() -> bool {
    objc2::MainThreadMarker::new().is_some()
}

/// A listen-only session tap that records our own synthesized chord.
///
/// It is created after the chord is posted and placed at the tail of the
/// session tap chain, so it sees a key event only once every consuming tap in
/// front of it — including the daemon's global-hotkey tap — has let the event
/// through. Observing the chord here is therefore proof the hotkey tap
/// released it, which is the one fact the dispatch wait needs. It is
/// listen-only, so it never alters or consumes what it observes, and it is
/// dropped at the end of the switch.
struct DispatchObserver {
    tap: CFRetained<objc2_core_foundation::CFMachPort>,
    source: CFRetained<objc2_core_foundation::CFRunLoopSource>,
    /// Owns the tap callback's `Rc` context; dropping it frees that allocation.
    _context: DispatchObserverContext,
    seen: std::rc::Rc<std::cell::Cell<usize>>,
}

/// Reclaims the raw `Rc` context handed to the event-tap callback.
struct DispatchObserverContext(std::rc::Rc<std::cell::Cell<usize>>);

impl Drop for DispatchObserverContext {
    fn drop(&mut self) {
        let pointer = std::rc::Rc::as_ptr(&self.0);
        // The tap is invalidated and its source removed in `DispatchObserver`'s
        // drop before this field is dropped, so no callback can race this.
        unsafe { drop(std::rc::Rc::from_raw(pointer)) };
    }
}

impl DispatchObserver {
    fn install() -> Option<Self> {
        use objc2_core_foundation::CFMachPort;
        use std::ffi::c_void;

        let seen = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let context = std::rc::Rc::into_raw(std::rc::Rc::clone(&seen)) as *mut c_void;
        // KeyDown carries the chord's arrival; KeyUp trails immediately and is
        // not needed to prove the tap released the pair.
        let mask = 1_u64 << CGEventType::KeyDown.0;
        let tap = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::TailAppendEventTap,
                CGEventTapOptions::ListenOnly,
                mask,
                Some(record_key_down),
                context,
            )
        };
        let Some(tap) = tap else {
            unsafe {
                drop(std::rc::Rc::from_raw(
                    context.cast::<std::cell::Cell<usize>>(),
                ))
            };
            return None;
        };
        let Some(source) = CFMachPort::new_run_loop_source(None, Some(&tap), 0) else {
            CFMachPort::invalidate(&tap);
            unsafe {
                drop(std::rc::Rc::from_raw(
                    context.cast::<std::cell::Cell<usize>>(),
                ))
            };
            return None;
        };
        let Some(main_loop) = objc2_core_foundation::CFRunLoop::main() else {
            CFMachPort::invalidate(&tap);
            unsafe {
                drop(std::rc::Rc::from_raw(
                    context.cast::<std::cell::Cell<usize>>(),
                ))
            };
            return None;
        };
        main_loop.add_source(Some(&source), unsafe {
            objc2_core_foundation::kCFRunLoopCommonModes
        });
        CGEvent::tap_enable(&tap, true);
        Some(Self {
            tap,
            source,
            _context: DispatchObserverContext(std::rc::Rc::clone(&seen)),
            seen,
        })
    }

    fn seen_any(&self) -> bool {
        // One observed event already proves the hotkey tap released the chord;
        // waiting for every step would only add latency.
        self.seen.get() > 0
    }
}

impl Drop for DispatchObserver {
    fn drop(&mut self) {
        // Disable and detach before `_context` frees the callback's memory.
        CGEvent::tap_enable(&self.tap, false);
        if let Some(main_loop) = objc2_core_foundation::CFRunLoop::main() {
            main_loop.remove_source(Some(&self.source), unsafe {
                objc2_core_foundation::kCFRunLoopCommonModes
            });
        }
        objc2_core_foundation::CFMachPort::invalidate(&self.tap);
    }
}

unsafe extern "C-unwind" fn record_key_down(
    _proxy: objc2_core_graphics::CGEventTapProxy,
    event_type: CGEventType,
    event: NonNull<CGEvent>,
    user_info: *mut std::ffi::c_void,
) -> *mut CGEvent {
    if event_type == CGEventType::KeyDown
        && let Some(seen) = NonNull::new(user_info.cast::<std::cell::Cell<usize>>())
    {
        // SAFETY: the pointer is the `Rc` allocation the installing observer
        // keeps alive for the tap's whole lifetime.
        let seen = unsafe { seen.as_ref() };
        // Only our own synthetic HID events carry this source PID; unrelated
        // keystrokes that happen to arrive are ignored.
        let source_pid = CGEvent::integer_value_field(
            Some(unsafe { event.as_ref() }),
            objc2_core_graphics::CGEventField::EventSourceUnixProcessID,
        );
        if source_pid == std::process::id() as i64 {
            seen.set(seen.get() + 1);
        }
    }
    event.as_ptr()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompositeVerdict {
    /// Every on-screen menu bar belongs to a Space that is currently shown.
    Settled,
    /// A menu bar of a Space that is not currently shown is still on screen:
    /// the WindowServer is compositing both Spaces.
    Stale,
    /// The composite could not be read, so it cannot be called settled.
    Unreadable,
}

fn readback_settled(
    inventory: &[ManagedDisplaySpaces],
    display: &DisplayId,
    target: SpaceId,
) -> bool {
    let Some(entry) = inventory
        .iter()
        .find(|candidate| &candidate.display_id == display)
    else {
        return false;
    };
    entry.current_space == Some(target) && composite_verdict(inventory) == CompositeVerdict::Settled
}

/// Whether the WindowServer is still compositing a Space that is not currently
/// shown on any display.
///
/// The per-Space menu bar is the WindowServer's own window (`layer` 24), so its
/// presence is a fact about the composite rather than about any application.
/// A menu bar whose Space list misses every currently shown Space means the
/// departed Space is still being drawn.
fn composite_verdict(inventory: &[ManagedDisplaySpaces]) -> CompositeVerdict {
    let visible = inventory
        .iter()
        .filter_map(|display| display.current_space)
        .collect::<BTreeSet<_>>();
    if visible.is_empty() {
        return CompositeVerdict::Unreadable;
    }
    let Ok(windows) = crate::cg::enumerate_on_screen() else {
        return CompositeVerdict::Unreadable;
    };
    for window in windows {
        let is_menu_bar = window.app_name.as_deref() == Some(WINDOW_SERVER_OWNER)
            && window
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.raw_layer == MENU_BAR_LAYER);
        if !is_menu_bar {
            continue;
        }
        let Ok(spaces) = spaces_for_window(window.id) else {
            // A menu bar whose membership cannot be read is not evidence that
            // the composite is clean (ADR-0032: unreadable is not healthy).
            return CompositeVerdict::Unreadable;
        };
        if menu_bar_is_stale(&spaces, &visible) {
            return CompositeVerdict::Stale;
        }
    }
    CompositeVerdict::Settled
}

fn menu_bar_is_stale(menu_bar_spaces: &[SpaceId], visible: &BTreeSet<SpaceId>) -> bool {
    !menu_bar_spaces.is_empty() && menu_bar_spaces.iter().all(|space| !visible.contains(space))
}

fn created_array(pointer: *mut CFArray, operation: &str) -> Result<CFRetained<CFArray>, ReadError> {
    NonNull::new(pointer)
        .map(|pointer| unsafe { CFRetained::from_raw(pointer) })
        .ok_or_else(|| ReadError::Unavailable(operation.into()))
}

fn created_type(pointer: *mut CFType, operation: &str) -> Result<CFRetained<CFType>, ReadError> {
    NonNull::new(pointer)
        .map(|pointer| unsafe { CFRetained::from_raw(pointer) })
        .ok_or_else(|| ReadError::Unavailable(operation.into()))
}

fn string_value(dictionary: &CFDictionary<CFString, CFType>, key: &str) -> Option<String> {
    dictionary
        .get(&CFString::from_str(key))
        .and_then(|value| value.downcast::<CFString>().ok())
        .map(|value| value.to_string())
}

fn number_value(dictionary: &CFDictionary<CFString, CFType>, key: &str) -> Option<i64> {
    dictionary
        .get(&CFString::from_str(key))
        .and_then(|value| value.downcast::<CFNumber>().ok())
        .and_then(|value| value.as_i64())
}

fn space_id(dictionary: &CFDictionary<CFString, CFType>) -> Option<SpaceId> {
    number_value(dictionary, "id64")
        .or_else(|| number_value(dictionary, "ManagedSpaceID"))
        .map(|value| SpaceId(value as u64))
}

fn constraint_minimum(value: f64) -> (Option<f64>, bool) {
    if !value.is_finite() || value <= 0.0 {
        (None, false)
    } else {
        (Some(value), true)
    }
}

fn constraint_maximum(value: f64) -> (Option<f64>, bool) {
    if !value.is_finite() || value >= 50_000.0 {
        (None, true)
    } else if value > 0.0 {
        (Some(value), true)
    } else {
        (None, false)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DockSwipeStep, LEFT_ARROW_KEYCODE, RIGHT_ARROW_KEYCODE, STRETCH_GROUP_GAP,
        STRETCH_STEP_INTERVAL, SWIPE_PHASE_BEGAN, SWIPE_PHASE_CHANGED, SWIPE_PHASE_ENDED,
        SyntheticInputWait, dock_swipe_steps, fixed_16_16, menu_bar_is_stale,
        native_space_gesture_delta, raw_iohid_payload, readback_settled, space_shortcut,
        stretch_pacing, stretch_step_count,
    };
    use objc2_core_graphics::CGEventFlags;
    use spool_domain::{
        DisplayId, DisplayInfo, Rect, SpaceId, SpaceInfo, SpaceStep, SpaceSwitchAnimation,
        SpaceSwitchOutcome, SpaceTarget, SpaceType, resolve_space_target,
    };
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeSet;
    use std::time::{Duration, Instant};

    /// The readback's turn keeps its wall-clock budget off the main thread,
    /// where there is no run loop to pump. On the main thread the turn runs
    /// the run loop instead; servicing the tap there is only observable on a
    /// real machine (待人工验收) and has no deterministic seam.
    #[test]
    fn off_the_main_thread_the_readback_turn_is_a_plain_sleep() {
        let started_at = Instant::now();
        super::readback_sleep(Duration::from_millis(25));
        assert!(started_at.elapsed() >= Duration::from_millis(25));
    }

    /// The neighbour `resolve_space_target` picks and the gesture step count
    /// must describe the same move, including wrapping across the strip
    /// boundary. macOS 27 reported `[1, 3987, 3794]` where 3794 is a
    /// fullscreen Space.
    #[test]
    fn relative_space_target_and_gesture_delta_agree_on_the_reported_layout() {
        let order = [SpaceId(1), SpaceId(3987), SpaceId(3794)];
        let display = DisplayInfo {
            id: DisplayId("main".into()),
            frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
            visible_frame: Rect::new(0.0, 25.0, 1920.0, 1055.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![
                SpaceInfo {
                    id: SpaceId(1),
                    kind: SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(3987),
                    kind: SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(3794),
                    kind: SpaceType::FullscreenApp,
                },
            ]),
            current_space: Some(SpaceId(1)),
            name: "main".into(),
            is_active: true,
        };
        for (current, step, expected, expected_delta) in [
            (SpaceId(1), SpaceStep::Next, SpaceId(3987), 1),
            (SpaceId(3987), SpaceStep::Next, SpaceId(3794), 1),
            (SpaceId(3794), SpaceStep::Next, SpaceId(1), -2),
            (SpaceId(3794), SpaceStep::Prev, SpaceId(3987), -1),
            (SpaceId(3987), SpaceStep::Prev, SpaceId(1), -1),
            (SpaceId(1), SpaceStep::Prev, SpaceId(3794), 2),
        ] {
            let mut display = display.clone();
            display.current_space = Some(current);
            let resolved = resolve_space_target(
                &[display],
                &DisplayId("main".into()),
                &SpaceTarget::Step(step),
            )
            .unwrap();
            assert_eq!(resolved.space, expected, "{step:?} from {current:?}");
            assert_eq!(
                native_space_gesture_delta(&order, current, resolved.space),
                Some(expected_delta),
                "delta for {step:?} from {current:?}"
            );
        }
    }

    #[test]
    fn gesture_delta_follows_the_displays_own_space_order() {
        let spaces = [SpaceId(10), SpaceId(20), SpaceId(30), SpaceId(40)];
        assert_eq!(
            native_space_gesture_delta(&spaces, SpaceId(10), SpaceId(40)),
            Some(3)
        );
        assert_eq!(
            native_space_gesture_delta(&spaces, SpaceId(40), SpaceId(20)),
            Some(-2)
        );
        assert_eq!(
            native_space_gesture_delta(&spaces, SpaceId(20), SpaceId(20)),
            Some(0)
        );
    }

    /// Two displays interleave their Space IDs. The step count must come from
    /// this display's own order, never from the numeric difference between IDs.
    #[test]
    fn gesture_delta_ignores_spaces_that_live_on_another_display() {
        let display_a = [SpaceId(1), SpaceId(3), SpaceId(5)];
        let display_b = [SpaceId(2), SpaceId(4), SpaceId(6)];
        assert_eq!(
            native_space_gesture_delta(&display_a, SpaceId(1), SpaceId(5)),
            Some(2)
        );
        assert_eq!(
            native_space_gesture_delta(&display_b, SpaceId(4), SpaceId(2)),
            Some(-1)
        );
        assert_eq!(
            native_space_gesture_delta(&display_a, SpaceId(1), SpaceId(6)),
            None,
            "a target that is not on this display has no gesture delta"
        );
        assert_eq!(
            native_space_gesture_delta(&display_a, SpaceId(4), SpaceId(1)),
            None,
            "an unreadable current Space has no gesture delta"
        );
    }

    #[test]
    fn gesture_delta_is_zero_for_the_current_space() {
        let spaces = [SpaceId(7), SpaceId(8)];
        assert_eq!(
            native_space_gesture_delta(&spaces, SpaceId(8), SpaceId(8)),
            Some(0)
        );
    }

    /// `instant` is today's flat triplet, unchanged value by value. A
    /// zero-duration `stretch` degrades to the same group without switching
    /// modes; whether the Dock accepts it and where it lands are real-machine
    /// facts only (`./scripts/real-machine-regression run --suite core --json`).
    #[test]
    fn instant_swipe_keeps_the_original_flat_triplet_and_zero_stretch_matches_it() {
        use spool_domain::SpaceSwitchAnimation;
        let forward = dock_swipe_steps(2, SpaceSwitchAnimation::Instant, 250);
        assert_eq!(forward.len(), 6);
        assert_eq!(
            forward.iter().map(|step| step.phase).collect::<Vec<_>>(),
            vec![
                SWIPE_PHASE_BEGAN,
                SWIPE_PHASE_CHANGED,
                SWIPE_PHASE_ENDED,
                SWIPE_PHASE_BEGAN,
                SWIPE_PHASE_CHANGED,
                SWIPE_PHASE_ENDED,
            ]
        );
        assert!(forward.iter().all(|step| step.progress == -0.1));
        assert_eq!(forward[0].velocity_x, 0.0);
        assert_eq!(forward[1].velocity_x, 0.0);
        assert_eq!(forward[2].velocity_x, -9999.0);

        let back = dock_swipe_steps(-1, SpaceSwitchAnimation::Instant, 250);
        assert_eq!(back.len(), 3);
        assert!(back.iter().all(|step| step.progress == 0.1));
        assert_eq!(back[2].velocity_x, 9999.0);

        // A stretch duration of zero is the same one-group event sequence.
        assert_eq!(
            dock_swipe_steps(2, SpaceSwitchAnimation::Stretch, 0),
            forward
        );
        assert!(dock_swipe_steps(0, SpaceSwitchAnimation::Instant, 250).is_empty());
        assert!(dock_swipe_steps(0, SpaceSwitchAnimation::Stretch, 250).is_empty());
    }

    /// Table-driven stretch curve: T/16 rounded to 8/16/25/0 ticks; each
    /// group is began + N changing phases + ended, amplitude near 0.9, and the
    /// direction flips with the sign of delta (natural scrolling on).
    #[test]
    fn stretch_swipe_steps_follow_the_measured_duration_and_direction() {
        use spool_domain::SpaceSwitchAnimation;
        for (duration_ms, expected_steps) in [(0, 0), (120, 8), (250, 16), (400, 25)] {
            assert_eq!(stretch_step_count(duration_ms), expected_steps);
            for (delta, direction) in [(2, -1.0), (-1, 1.0)] {
                let steps = dock_swipe_steps(delta, SpaceSwitchAnimation::Stretch, duration_ms);
                if duration_ms == 0 {
                    assert_eq!(
                        steps,
                        dock_swipe_steps(delta, SpaceSwitchAnimation::Instant, 250)
                    );
                    continue;
                }
                let group_size = expected_steps + 2;
                assert_eq!(steps.len(), delta.unsigned_abs() * group_size);
                assert_eq!(steps[0].phase, SWIPE_PHASE_BEGAN);
                assert_eq!(steps[group_size - 1].phase, SWIPE_PHASE_ENDED);
                let changed = &steps[1..group_size - 1];
                assert_eq!(changed.len(), expected_steps);
                assert!(
                    changed.iter().all(|step| step.phase == SWIPE_PHASE_CHANGED),
                    "every middle event is a changed phase"
                );
                // `direction = -1` makes the signed progress decrease; the
                // magnitude must still grow monotonically every tick.
                let progresses = changed.iter().map(|step| step.progress).collect::<Vec<_>>();
                for pair in progresses.windows(2) {
                    assert!(
                        pair[0].abs() < pair[1].abs(),
                        "progress magnitude must increase each tick"
                    );
                }
                let final_progress = steps[group_size - 1].progress;
                assert!((final_progress - direction * 0.9).abs() < 1e-9);
                // The last changed tick is i = steps - 1; the ended phase uses
                // progress(steps), one cosine increment further along.
                assert!(progresses.last().unwrap().abs() < final_progress.abs());
                assert_eq!(steps[group_size - 1].velocity_x, direction * 9999.0);
                assert!(
                    steps[..group_size - 1]
                        .iter()
                        .all(|step| step.velocity_x == 0.0)
                );
                assert!(
                    progresses
                        .iter()
                        .all(|progress| progress.signum() == direction)
                );
                assert!(
                    progresses
                        .iter()
                        .any(|progress| (progress.abs() - 0.1).abs() > 1e-6),
                    "a constant 0.1 is not a stretch curve"
                );
            }
        }
    }

    /// The whole stretch switch runs inside one `T` window, so delta=2 costs
    /// about `T + 30 ms` instead of `2T`. This pins the real-machine failure
    /// where two full T-paced groups took 751–794 ms for T=250: the shared
    /// deadline is what the prototype measured at 344 ms.
    #[test]
    fn stretch_paces_one_group_per_space_inside_a_single_duration_window() {
        use std::time::Duration;
        for duration_ms in [120u32, 250, 400] {
            let single = stretch_pacing(1, duration_ms);
            let double = stretch_pacing(2, duration_ms);
            let total = |delays: &[Duration]| delays.iter().copied().sum::<Duration>();
            // Group 1 spreads the whole duration across began + ticks + ended.
            assert_eq!(
                total(&single),
                Duration::from_millis(u64::from(duration_ms))
            );
            // Group 2 waits only the inter-group gap: its ticks are not paced
            // against a second duration window.
            assert_eq!(
                total(&double),
                Duration::from_millis(u64::from(duration_ms)) + STRETCH_GROUP_GAP
            );
            assert!(
                total(&double) < total(&single) * 3 / 2,
                "delta=2 must not multiply the duration: {double:?}"
            );
            assert_eq!(
                double.len(),
                single.len() * 2,
                "still one full sequence per Space"
            );
            // Every later group starts after the gap and then bursts: only its
            // first event waits, because the shared deadline already passed.
            let per_group = single.len();
            assert_eq!(double[per_group], STRETCH_GROUP_GAP);
            assert!(
                double[per_group + 1..]
                    .iter()
                    .all(|delay| *delay == Duration::ZERO),
                "the second group is not re-paced across another duration window"
            );
        }
    }

    /// delta=2, T=250 sends two complete 18-event groups, not one sequence
    /// with double the steps or twice the duration. The 30 ms gap between
    /// groups and the single shared pacing window are delivery conventions.
    #[test]
    fn stretch_delta_two_sends_two_full_groups_with_a_thirty_millisecond_gap() {
        use spool_domain::SpaceSwitchAnimation;
        let steps = dock_swipe_steps(2, SpaceSwitchAnimation::Stretch, 250);
        assert_eq!(
            steps.len(),
            36,
            "two groups of 16 changed ticks + began/ended"
        );
        assert_eq!(steps[17].phase, SWIPE_PHASE_ENDED);
        assert_eq!(steps[18].phase, SWIPE_PHASE_BEGAN);
        assert_eq!(steps[35].phase, SWIPE_PHASE_ENDED);
        for group in steps.chunks(18) {
            assert_eq!(group[0].progress, 0.0, "each group starts at 0");
            assert!((group[17].progress + 0.9).abs() < 1e-9);
            assert_eq!(group[17].velocity_x, -9999.0);
        }
        assert_eq!(STRETCH_STEP_INTERVAL, std::time::Duration::from_millis(16));
        assert_eq!(STRETCH_GROUP_GAP, std::time::Duration::from_millis(30));
    }

    /// The queue header, the fluid-touch gesture record and the `event_count`
    /// for a phase without a velocity, at the exact measured offsets.
    #[test]
    fn raw_payload_matches_the_measured_layout_for_the_began_phase() {
        let step = DockSwipeStep {
            phase: SWIPE_PHASE_BEGAN,
            progress: -0.1,
            velocity_x: 0.0,
        };
        let payload = raw_iohid_payload(0x0102_0304_0506_0708, &step);
        assert_eq!(payload.len(), 68);
        assert_eq!(
            payload[..8],
            [8, 7, 6, 5, 4, 3, 2, 1],
            "timestamp is little-endian"
        );
        assert_eq!(le_u64(&payload, 8), 0, "sender_id");
        assert_eq!(le_u32(&payload, 16), 0, "options");
        assert_eq!(le_u32(&payload, 20), 0, "attribute_length");
        assert_eq!(le_u32(&payload, 24), 1, "event_count");
        assert_eq!(le_u32(&payload, 28), 40, "fluid-touch base.size");
        assert_eq!(le_u32(&payload, 32), 23, "fluid-touch base.type");
        assert_eq!(
            le_u32(&payload, 36),
            0x0100_0000,
            "the phase rides in the base options' high byte"
        );
        assert_eq!(le_i32(&payload, 44), 6553, "position_x 0.1");
        assert_eq!(le_i32(&payload, 48), 0, "position_y");
        assert_eq!(le_i32(&payload, 52), 0, "position_z");
        assert_eq!(le_u32(&payload, 56), 0, "swipe_mask");
        assert_eq!(le_u16(&payload, 60), 1, "gesture_motion horizontal");
        assert_eq!(le_u16(&payload, 62), 3, "gesture_flavor Dock primary");
        assert_eq!(le_i32(&payload, 64), -6553, "swipe_progress -0.1");
    }

    /// The ended phase appends the velocity record and reports two events; the
    /// measured construction is 96 bytes there and 68 bytes otherwise.
    #[test]
    fn raw_payload_appends_the_velocity_record_on_the_ended_phase() {
        let step = DockSwipeStep {
            phase: SWIPE_PHASE_ENDED,
            progress: -0.1,
            velocity_x: -9999.0,
        };
        let payload = raw_iohid_payload(1, &step);
        assert_eq!(payload.len(), 96);
        assert_eq!(le_u32(&payload, 24), 2, "event_count");
        assert_eq!(le_u32(&payload, 36), 0x0400_0000, "phase 4 options");
        assert_eq!(le_u32(&payload, 68), 28, "velocity base.size");
        assert_eq!(le_u32(&payload, 72), 9, "velocity base.type");
        assert_eq!(le_u32(&payload, 76), 0, "velocity base.options");
        assert_eq!(payload[80..84], [1, 0, 0, 0], "velocity base.depth");
        assert_eq!(le_i32(&payload, 84), -655_294_464, "velocity_x -9999");
        assert_eq!(le_i32(&payload, 88), 0, "velocity_y");
        assert_eq!(le_i32(&payload, 92), 0, "velocity_z");
    }

    #[test]
    fn fixed_16_16_preserves_the_sign_of_small_non_zero_values() {
        assert_eq!(fixed_16_16(0.1), 6553);
        assert_eq!(fixed_16_16(-0.1), -6553);
        assert_eq!(fixed_16_16(1.0), 65536);
        assert_eq!(fixed_16_16(-9999.0), -655_294_464);
        assert_eq!(fixed_16_16(0.0), 0);
        assert_eq!(fixed_16_16(1e-9), 1);
        assert_eq!(fixed_16_16(-1e-9), -1);
    }

    fn le_u16(bytes: &[u8], offset: usize) -> u16 {
        u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
    }

    fn le_u32(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    fn le_i32(bytes: &[u8], offset: usize) -> i32 {
        i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    fn le_u64(bytes: &[u8], offset: usize) -> u64 {
        u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
    }

    #[test]
    fn animated_transport_uses_control_fn_arrows() {
        let (forward, flags) = space_shortcut(2).unwrap();
        assert_eq!(forward, RIGHT_ARROW_KEYCODE);
        assert_eq!(forward, 0x7c);
        assert!(flags.contains(CGEventFlags::MaskControl));
        assert!(flags.contains(CGEventFlags::MaskSecondaryFn));
        assert_eq!(
            flags,
            CGEventFlags::MaskControl | CGEventFlags::MaskSecondaryFn,
            "flags are set, never merged with the caller's modifiers"
        );
        let (back, back_flags) = space_shortcut(-1).unwrap();
        assert_eq!(back, LEFT_ARROW_KEYCODE);
        assert_eq!(back, 0x7b);
        assert_eq!(back_flags, flags);
        assert_eq!(space_shortcut(0), None);
    }

    /// The chord and the two swipe sequences are three distinct transports.
    /// The real posts need Accessibility and a live WindowServer (ticket 04),
    /// so this table pins their observable parameters: keycode/flags for the
    /// default system chord, event curves for stretch and instant.
    #[test]
    fn each_transition_mode_selects_its_own_transport() {
        use spool_domain::SpaceSwitchAnimation;
        for (delta, keycode) in [
            (1, RIGHT_ARROW_KEYCODE),
            (-1, LEFT_ARROW_KEYCODE),
            (2, RIGHT_ARROW_KEYCODE),
        ] {
            let (chosen, flags) = space_shortcut(delta).unwrap();
            assert_eq!(chosen, keycode);
            assert_eq!(
                flags,
                CGEventFlags::MaskControl | CGEventFlags::MaskSecondaryFn,
                "flags are set, never merged with the caller's modifiers"
            );
            let stretch = dock_swipe_steps(delta, SpaceSwitchAnimation::Stretch, 250);
            let instant = dock_swipe_steps(delta, SpaceSwitchAnimation::Instant, 250);
            assert_eq!(stretch.len(), delta.unsigned_abs() * 18);
            assert_eq!(instant.len(), delta.unsigned_abs() * 3);
            assert!(stretch.iter().any(|step| step.progress.abs() > 0.5));
            assert!(instant.iter().all(|step| step.progress.abs() == 0.1));
        }
        assert_eq!(space_shortcut(0), None);
    }

    #[test]
    fn a_menu_bar_of_a_space_that_is_not_shown_is_stale() {
        let visible = BTreeSet::from([SpaceId(1)]);
        assert!(menu_bar_is_stale(&[SpaceId(3987)], &visible));
        assert!(!menu_bar_is_stale(&[SpaceId(1)], &visible));
        assert!(!menu_bar_is_stale(&[SpaceId(1), SpaceId(3987)], &visible));
        assert!(!menu_bar_is_stale(&[], &visible));
    }

    #[test]
    fn readback_requires_the_target_space_before_reading_the_composite() {
        let display = DisplayId("A".into());
        let inventory = [display_entry("A", 1, &[1, 2])];
        assert!(!readback_settled(&inventory, &display, SpaceId(2)));
        assert!(!readback_settled(
            &inventory,
            &DisplayId("B".into()),
            SpaceId(1)
        ));
    }

    fn display_entry(id: &str, current: u64, spaces: &[u64]) -> super::ManagedDisplaySpaces {
        super::ManagedDisplaySpaces {
            display_id: DisplayId(id.into()),
            spaces: spaces
                .iter()
                .map(|space| (SpaceId(*space), SpaceType::UserDesktop))
                .collect(),
            current_space: Some(SpaceId(current)),
        }
    }

    /// The deadline is a real bound and a miss is a visible failure: when the
    /// readback never reports the target, the loop drains the budget and
    /// returns `Failed` instead of silently becoming `Switched`.
    #[test]
    fn settle_reports_failure_once_the_deadline_has_elapsed() {
        let started = Instant::now();
        let clock = Cell::new(started);
        let budget = Duration::from_millis(200);
        // A read that always says "target not settled" can still be a *readable*
        // fact; the switch must not turn that into success.
        let outcome = super::settle_after_post(
            SpaceSwitchAnimation::System,
            1,
            0,
            &NoWait,
            budget,
            &|| false,
            || Some([display_entry("A", 1, &[1, 2])]),
            |inventory| readback_settled(inventory, &DisplayId("A".into()), SpaceId(2)),
            || clock.get(),
            |poll| clock.set(clock.get() + poll),
        );
        assert_eq!(outcome, SpaceSwitchOutcome::Failed);
        assert!(
            clock.get() >= started + budget,
            "the loop must consume the whole budget"
        );
    }

    /// Immediate redirection (ADR-0039 third revision): once a newer switch
    /// request is pending, the readback stops waiting for this target and
    /// reports `Superseded` so the superseding switch can chain its steps
    /// from this switch's target right away. The check precedes the read;
    /// the posted gesture itself is never truncated.
    #[test]
    fn settle_stops_waiting_once_a_newer_switch_supersedes_the_target() {
        let started = Instant::now();
        let clock = Cell::new(started);
        let reads = Cell::new(0_u32);
        let outcome = super::settle_after_post(
            SpaceSwitchAnimation::System,
            1,
            0,
            &NoWait,
            Duration::from_millis(200),
            &|| true,
            || {
                reads.set(reads.get() + 1);
                Some([display_entry("A", 1, &[1, 2])])
            },
            |_| true,
            || clock.get(),
            |poll| clock.set(clock.get() + poll),
        );
        assert_eq!(outcome, SpaceSwitchOutcome::Superseded);
        assert_eq!(
            reads.get(),
            0,
            "the interrupted wait must not read the inventory"
        );
        assert_eq!(
            clock.get(),
            started,
            "the superseded wait must not consume the readback budget"
        );
    }

    /// The interrupt is a per-turn check: a request that arrives after the
    /// first poll still cuts the remaining wait short instead of riding out
    /// the deadline.
    #[test]
    fn settle_checks_the_interrupt_on_every_readback_turn() {
        let started = Instant::now();
        let clock = Cell::new(started);
        let turns = Cell::new(0_u32);
        let outcome = super::settle_after_post(
            SpaceSwitchAnimation::System,
            1,
            0,
            &NoWait,
            Duration::from_secs(1),
            &|| turns.get() >= 1,
            || {
                turns.set(turns.get() + 1);
                Some([display_entry("A", 1, &[1, 2])])
            },
            |_| false,
            || clock.get(),
            |poll| clock.set(clock.get() + poll),
        );
        assert_eq!(outcome, SpaceSwitchOutcome::Superseded);
        assert_eq!(
            turns.get(),
            1,
            "one readback turn ran before the interrupt landed"
        );
        assert!(
            clock.get() < started + Duration::from_secs(1),
            "the wait ended before the budget elapsed"
        );
    }

    /// The v1 regression guard: an in-flight origin re-bases the step count.
    /// Counting from the live current — which mid-transition still reads as
    /// the pre-transition Space — stacks the gestures and lands past the
    /// target when the same hotkey is pressed twice.
    #[test]
    fn chained_deltas_count_from_the_in_flight_target_not_the_stale_current() {
        let order = [SpaceId(1), SpaceId(2), SpaceId(3), SpaceId(4)];
        // No origin: relative to the live current, as always.
        assert_eq!(
            super::chained_gesture_delta(&order, SpaceId(1), None, SpaceId(2)),
            Some((1, true))
        );
        // In-flight transition heading at SpaceId(2); the user redirects to
        // SpaceId(3). One more step from the in-flight target — not two from
        // the stale current (which would land on SpaceId(3) only by accident
        // of the animation racing the post, and on SpaceId(4) otherwise).
        assert_eq!(
            super::chained_gesture_delta(&order, SpaceId(1), Some(SpaceId(2)), SpaceId(3)),
            Some((1, true))
        );
        // Same hotkey pressed twice: the in-flight gesture already heads at
        // the target — zero steps, post nothing, wait for it to land.
        assert_eq!(
            super::chained_gesture_delta(&order, SpaceId(1), Some(SpaceId(2)), SpaceId(2)),
            Some((0, false))
        );
        // An origin outside the display's Space order cannot be chained.
        assert_eq!(
            super::chained_gesture_delta(&order, SpaceId(1), Some(SpaceId(9)), SpaceId(2)),
            None
        );
    }

    /// An unreadable inventory is not evidence that the target was reached:
    /// a read that returns nothing must not settle, and the switch fails.
    #[test]
    fn settle_treats_an_unreadable_inventory_as_not_settled() {
        let started = Instant::now();
        let clock = Cell::new(started);
        let outcome = super::settle_after_post(
            SpaceSwitchAnimation::System,
            1,
            0,
            &NoWait,
            Duration::from_millis(200),
            &|| false,
            || None::<[super::ManagedDisplaySpaces; 1]>,
            |_| panic!("an unreadable inventory must never be called settled"),
            || clock.get(),
            |poll| clock.set(clock.get() + poll),
        );
        assert_eq!(outcome, SpaceSwitchOutcome::Failed);
    }

    struct NoWait;

    impl SyntheticInputWait for NoWait {
        fn post(&self, _mode: SpaceSwitchAnimation, _delta: isize, _duration_ms: u32) -> bool {
            true
        }

        fn wait_until_dispatched(&self, _mode: SpaceSwitchAnimation, _delta: isize) {}
    }

    /// A paced `stretch` post spends `duration_ms` before it returns. That time
    /// must not come out of the readback budget: an animated switch must get the
    /// full `SWITCH_DEADLINE` *after* posting, exactly as before #112. If the
    /// deadline were computed before the post, `stretch`'s window would shrink
    /// by its animation length and could report a false `Failed`.
    /// The numbers separate the two orderings. Post ends at 80 ms. Budget
    /// after the post -> deadline 180 ms, and the settling poll at 130 ms fits.
    /// Budget before the post -> deadline 100 ms, and that same poll at 130 ms
    /// misses, returning a false `Failed`.
    #[test]
    fn a_paced_post_does_not_borrow_from_the_readback_budget() {
        let budget = Duration::from_millis(100);
        let animation = Duration::from_millis(80);
        let clock = Cell::new(Instant::now());
        // Advance the clock by the animation inside `post`, then leave the
        // readback one last poll of room to still switch successfully.
        let wait = SlowPost {
            animation,
            clock: &clock,
        };
        let reads = Cell::new(0_u32);
        let outcome = super::settle_after_post(
            SpaceSwitchAnimation::Stretch,
            1,
            animation.as_millis() as u32,
            &wait,
            budget,
            &|| false,
            || {
                reads.set(reads.get() + 1);
                Some([display_entry("A", 1, &[1, 2])])
            },
            |_| reads.get() >= 2,
            || clock.get(),
            |poll| clock.set(clock.get() + poll),
        );
        assert_eq!(
            outcome,
            SpaceSwitchOutcome::Switched,
            "the budget must start after the paced post, not before it"
        );
    }

    struct SlowPost<'a> {
        animation: Duration,
        clock: &'a Cell<Instant>,
    }

    impl SyntheticInputWait for SlowPost<'_> {
        fn post(&self, _mode: SpaceSwitchAnimation, _delta: isize, _duration_ms: u32) -> bool {
            self.clock.set(self.clock.get() + self.animation);
            true
        }

        fn wait_until_dispatched(&self, _mode: SpaceSwitchAnimation, _delta: isize) {}
    }

    /// The heart of #112: the switch must give its synthesized `system` chord a
    /// chance to clear this process's own consuming session tap *before* the
    /// readback starts polling. In the reported bug the main thread slept
    /// through the readback, so the chord queued behind its own tap and the
    /// switch timed out with the desktop already moved.
    #[test]
    fn system_switch_waits_for_its_own_input_to_clear_the_tap_before_readback() {
        use std::cell::RefCell;

        let log = RefCell::new(Vec::<&'static str>::new());
        let wait = FakeWait {
            log: &log,
            post_result: true,
        };
        let outcome = super::settle_after_post(
            SpaceSwitchAnimation::System,
            1,
            0,
            &wait,
            Duration::from_millis(200),
            &|| false,
            || Some([display_entry("A", 1, &[1, 2])]),
            |inventory| readback_settled(inventory, &DisplayId("A".into()), SpaceId(2)),
            Instant::now,
            std::thread::sleep,
        );
        assert_eq!(outcome, SpaceSwitchOutcome::Failed);
        // The dispatch wait must come after the post and before the first
        // readback poll: a readback before the wait re-creates the deadlock.
        assert_eq!(
            log.borrow().as_slice(),
            ["post:system", "wait:system"],
            "the system chord must be given a chance to clear the tap first"
        );
    }

    /// `stretch` and `instant` post session gestures the hotkey tap never
    /// observes, so they keep their previous behaviour: no dispatch wait is
    /// interposed before readback.
    #[test]
    fn gesture_modes_do_not_wait_for_the_hotkey_tap() {
        for mode in [SpaceSwitchAnimation::Stretch, SpaceSwitchAnimation::Instant] {
            let log = RefCell::new(Vec::<&'static str>::new());
            let wait = FakeWait {
                log: &log,
                post_result: true,
            };
            let _ = super::settle_after_post(
                mode,
                1,
                0,
                &wait,
                Duration::from_millis(100),
                &|| false,
                || Some([display_entry("A", 1, &[1, 2])]),
                |inventory| readback_settled(inventory, &DisplayId("A".into()), SpaceId(2)),
                Instant::now,
                std::thread::sleep,
            );
            // Only the post is logged: no `wait:*` entry, so the gesture modes
            // keep their pre-#112 behaviour of reading back immediately.
            let expected_post = match mode {
                SpaceSwitchAnimation::Stretch => "post:stretch",
                SpaceSwitchAnimation::Instant => "post:instant",
                SpaceSwitchAnimation::System => unreachable!("the loop excludes system"),
            };
            assert_eq!(
                log.borrow().as_slice(),
                [expected_post],
                "only the system chord needs the dispatch wait ({mode:?})"
            );
        }
    }

    /// A failed post is reported as `Unsupported` before any wait or readback:
    /// the transport could not be delivered, which is not a timeout.
    #[test]
    fn a_failed_post_reports_unsupported_without_waiting() {
        let log = RefCell::new(Vec::<&'static str>::new());
        let wait = FakeWait {
            log: &log,
            post_result: false,
        };
        let outcome = super::settle_after_post(
            SpaceSwitchAnimation::System,
            1,
            0,
            &wait,
            Duration::from_millis(100),
            &|| false,
            || Some([display_entry("A", 1, &[1, 2])]),
            |_| panic!("readback must not run after a failed post"),
            Instant::now,
            std::thread::sleep,
        );
        assert_eq!(outcome, SpaceSwitchOutcome::Unsupported);
        assert_eq!(log.borrow().as_slice(), ["post:system"]);
    }

    /// The rule that decides which transport needs the dispatch wait. Only the
    /// `system` KeyboardEvent chord can queue behind this process's consuming
    /// session tap; the two gesture modes keep their original timing.
    #[test]
    fn only_the_system_chord_needs_the_dispatch_wait() {
        assert!(super::mode_needs_dispatch_wait(
            SpaceSwitchAnimation::System
        ));
        assert!(!super::mode_needs_dispatch_wait(
            SpaceSwitchAnimation::Stretch
        ));
        assert!(!super::mode_needs_dispatch_wait(
            SpaceSwitchAnimation::Instant
        ));
    }

    struct FakeWait<'a> {
        log: &'a RefCell<Vec<&'static str>>,
        post_result: bool,
    }

    impl SyntheticInputWait for FakeWait<'_> {
        fn post(&self, mode: SpaceSwitchAnimation, _delta: isize, _duration_ms: u32) -> bool {
            let label = match mode {
                SpaceSwitchAnimation::System => "post:system",
                SpaceSwitchAnimation::Stretch => "post:stretch",
                SpaceSwitchAnimation::Instant => "post:instant",
            };
            self.log.borrow_mut().push(label);
            self.post_result
        }

        fn wait_until_dispatched(&self, mode: SpaceSwitchAnimation, _delta: isize) {
            // Mirror the production predicate; the ordering test below also
            // pins the production `mode_needs_dispatch_wait` table separately.
            if super::mode_needs_dispatch_wait(mode) {
                self.log.borrow_mut().push("wait:system");
            }
        }
    }
}
