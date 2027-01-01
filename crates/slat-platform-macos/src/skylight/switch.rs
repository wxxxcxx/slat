use super::api::managed_display_spaces;
use super::dispatch::{is_main_thread, pump_run_loop_for, pump_until_input_dispatched};
use super::gesture::{
    post_animated_space_shortcut, post_native_space_gesture, post_native_space_gesture_instant,
};
use super::readback::readback_settled;
use slat_core::SpaceSwitchAnimation;
use slat_platform_api::legacy::{DisplayId, SpaceId, SpaceSwitchOutcome};
use std::time::{Duration, Instant};

/// How long the readback waits for the WindowServer composite to settle after
/// the gesture. A non-animated switch lands in a few frames; the budget only
/// absorbs a slow display and the composite readback that follows.
const SWITCH_DEADLINE: Duration = Duration::from_secs(2);
const SWITCH_POLL: Duration = Duration::from_millis(16);

/// How long the `system` transport waits for its own chord to clear this
/// process's consuming session tap before handing over to the readback.
///
/// The tap callback only runs when the main thread returns to its run loop, and
/// a synthetic HID chord normally passes it in a few milliseconds. This is a
/// bound on *dispatching* the input, not on the Space transition ("must have
/// happened", never "waited for"); the two-criterion readback still decides
/// success. A chord that has not been observed by then is left to the
/// readback's own deadline rather than reported as success.
pub(super) const INPUT_DISPATCH_DEADLINE: Duration = Duration::from_millis(100);
/// One run-loop turn while waiting for the chord to clear the tap.
pub(super) const INPUT_PUMP_INTERVAL: Duration = Duration::from_millis(2);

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
    mode: SpaceSwitchAnimation,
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
    mode: SpaceSwitchAnimation,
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
pub(super) trait SyntheticInputWait {
    /// Post the transition events; `false` means construction or posting
    /// failed, which is reported as `Unsupported`, not a silent success.
    fn post(&self, mode: SpaceSwitchAnimation, delta: isize, duration_ms: u32) -> bool;
    /// Block until the posted input may have left this process's event path, or
    /// return without waiting when it will not for this mode.
    fn wait_until_dispatched(&self, mode: SpaceSwitchAnimation, delta: isize);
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
    fn post(&self, _mode: SpaceSwitchAnimation, _delta: isize, _duration_ms: u32) -> bool {
        true
    }

    fn wait_until_dispatched(&self, _mode: SpaceSwitchAnimation, _delta: isize) {}
}

impl SyntheticInputWait for SystemSyntheticInputWait {
    fn post(&self, mode: SpaceSwitchAnimation, delta: isize, duration_ms: u32) -> bool {
        match mode {
            SpaceSwitchAnimation::System => post_animated_space_shortcut(delta),
            SpaceSwitchAnimation::Stretch => post_native_space_gesture(delta, duration_ms),
            SpaceSwitchAnimation::Instant => post_native_space_gesture_instant(delta),
        }
    }

    fn wait_until_dispatched(&self, mode: SpaceSwitchAnimation, _delta: isize) {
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
pub(super) fn mode_needs_dispatch_wait(mode: SpaceSwitchAnimation) -> bool {
    mode == SpaceSwitchAnimation::System
}

pub(super) fn switch_space_with_transport_and_wait(
    space: SpaceId,
    display: &DisplayId,
    mode: SpaceSwitchAnimation,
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

    // If a chained `system` chord (`Ctrl+Arrow`) was posted while a previous
    // macOS Space-switch animation was still running, macOS Dock can ignore the
    // mid-flight chord and land on `origin` instead. Watching for `origin`
    // settling lets us immediately re-post the remaining delta the moment
    // `origin` lands instead of waiting out the 2-second deadline.
    let retry_origin = (mode == SpaceSwitchAnimation::System)
        .then_some(origin)
        .flatten()
        .filter(|orig| *orig != space);
    settle_after_post_with_retry(
        mode,
        delta,
        duration_ms,
        wait,
        SWITCH_DEADLINE,
        interrupted,
        || managed_display_spaces().ok(),
        |inventory| readback_settled(inventory, display, space),
        |inventory| {
            retry_origin.and_then(|orig| {
                if !readback_settled(inventory, display, orig) {
                    return None;
                }
                let entry = inventory.iter().find(|c| &c.display_id == display)?;
                let order: Vec<SpaceId> = entry.spaces.iter().map(|(s, _)| *s).collect();
                native_space_gesture_delta(&order, orig, space).filter(|d| *d != 0)
            })
        },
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
pub(super) fn chained_gesture_delta(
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
/// A blocking sleep leaves the thread off the run loop for the whole
/// readback, so a keystroke queued at the consuming tap during the switch can
/// wait past the system's tap timeout. The tap is then reported disabled and
/// that keystroke reaches the foreground application unintercepted — the
/// "sometimes a character appears" residue of the switch failure path. On the
/// main thread the turn runs the run loop instead, same wall-clock budget,
/// which keeps the tap serviced; off the main thread there is no run loop to
/// pump, so the plain sleep is kept.
pub(super) fn readback_sleep(duration: Duration) {
    if is_main_thread() {
        pump_run_loop_for(duration);
    } else {
        std::thread::park_timeout(duration);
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
pub(super) fn settle_after_post<Inventory, Read, Settled, Now, Sleep>(
    mode: SpaceSwitchAnimation,
    delta: isize,
    duration_ms: u32,
    wait: &dyn SyntheticInputWait,
    budget: Duration,
    interrupted: &dyn Fn() -> bool,
    read_inventory: Read,
    settled: Settled,
    now: Now,
    sleep: Sleep,
) -> SpaceSwitchOutcome
where
    Read: FnMut() -> Option<Inventory>,
    Settled: Fn(&Inventory) -> bool,
    Now: FnMut() -> Instant,
    Sleep: FnMut(Duration),
{
    settle_after_post_with_retry(
        mode,
        delta,
        duration_ms,
        wait,
        budget,
        interrupted,
        read_inventory,
        settled,
        |_| None,
        now,
        sleep,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn settle_after_post_with_retry<Inventory, Read, Settled, RetryDelta, Now, Sleep>(
    mode: SpaceSwitchAnimation,
    delta: isize,
    duration_ms: u32,
    wait: &dyn SyntheticInputWait,
    budget: Duration,
    interrupted: &dyn Fn() -> bool,
    mut read_inventory: Read,
    settled: Settled,
    mut retry_delta: RetryDelta,
    mut now: Now,
    mut sleep: Sleep,
) -> SpaceSwitchOutcome
where
    Read: FnMut() -> Option<Inventory>,
    Settled: Fn(&Inventory) -> bool,
    RetryDelta: FnMut(&Inventory) -> Option<isize>,
    Now: FnMut() -> Instant,
    Sleep: FnMut(Duration),
{
    if !wait.post(mode, delta, duration_ms) {
        return SpaceSwitchOutcome::Unsupported;
    }
    let mut deadline = now() + budget;
    wait.wait_until_dispatched(mode, delta);
    let mut reposted = false;
    while now() < deadline {
        if interrupted() {
            return SpaceSwitchOutcome::Superseded;
        }
        if let Some(inventory) = read_inventory() {
            if settled(&inventory) {
                return SpaceSwitchOutcome::Switched;
            }
            if !reposted && let Some(remaining_delta) = retry_delta(&inventory) {
                reposted = true;
                if !wait.post(mode, remaining_delta, duration_ms) {
                    return SpaceSwitchOutcome::Unsupported;
                }
                deadline = now() + budget;
                wait.wait_until_dispatched(mode, remaining_delta);
                continue;
            }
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
pub(super) fn native_space_gesture_delta(
    spaces: &[SpaceId],
    current: SpaceId,
    target: SpaceId,
) -> Option<isize> {
    let current = spaces.iter().position(|space| *space == current)?;
    let target = spaces.iter().position(|space| *space == target)?;
    Some(target as isize - current as isize)
}
