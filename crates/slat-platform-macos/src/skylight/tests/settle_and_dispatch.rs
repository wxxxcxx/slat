use super::super::api::ManagedDisplaySpaces;
use super::super::readback::{menu_bar_is_stale, readback_settled};
use super::super::switch::{
    SyntheticInputWait, chained_gesture_delta, mode_needs_dispatch_wait, settle_after_post,
};
use slat_core::SpaceSwitchAnimation;
use slat_platform_api::legacy::{DisplayId, SpaceId, SpaceSwitchOutcome, SpaceType};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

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

fn display_entry(id: &str, current: u64, spaces: &[u64]) -> ManagedDisplaySpaces {
    ManagedDisplaySpaces {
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
    let outcome = settle_after_post(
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
    let outcome = settle_after_post(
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
    let outcome = settle_after_post(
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
        chained_gesture_delta(&order, SpaceId(1), None, SpaceId(2)),
        Some((1, true))
    );
    // In-flight transition heading at SpaceId(2); the user redirects to
    // SpaceId(3). One more step from the in-flight target — not two from
    // the stale current (which would land on SpaceId(3) only by accident
    // of the animation racing the post, and on SpaceId(4) otherwise).
    assert_eq!(
        chained_gesture_delta(&order, SpaceId(1), Some(SpaceId(2)), SpaceId(3)),
        Some((1, true))
    );
    // Same hotkey pressed twice: the in-flight gesture already heads at
    // the target — zero steps, post nothing, wait for it to land.
    assert_eq!(
        chained_gesture_delta(&order, SpaceId(1), Some(SpaceId(2)), SpaceId(2)),
        Some((0, false))
    );
    // An origin outside the display's Space order cannot be chained.
    assert_eq!(
        chained_gesture_delta(&order, SpaceId(1), Some(SpaceId(9)), SpaceId(2)),
        None
    );
}

/// An unreadable inventory is not evidence that the target was reached:
/// a read that returns nothing must not settle, and the switch fails.
#[test]
fn settle_treats_an_unreadable_inventory_as_not_settled() {
    let started = Instant::now();
    let clock = Cell::new(started);
    let outcome = settle_after_post(
        SpaceSwitchAnimation::System,
        1,
        0,
        &NoWait,
        Duration::from_millis(200),
        &|| false,
        || None::<[ManagedDisplaySpaces; 1]>,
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
    let outcome = settle_after_post(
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
    let outcome = settle_after_post(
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
        let _ = settle_after_post(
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
    let outcome = settle_after_post(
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
    assert!(mode_needs_dispatch_wait(SpaceSwitchAnimation::System));
    assert!(!mode_needs_dispatch_wait(SpaceSwitchAnimation::Stretch));
    assert!(!mode_needs_dispatch_wait(SpaceSwitchAnimation::Instant));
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
        if mode_needs_dispatch_wait(mode) {
            self.log.borrow_mut().push("wait:system");
        }
    }
}
