use super::super::{
    AXWindowFacts, ApplicationResponsiveness, FocusedWindowSnapshot, GenerationBudget,
    GenerationReads, WindowSnapshot, capture_generation,
};
use slat_platform_api::legacy::{ProcessId, ReadError, Window, WindowId};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// A window element the fake reads back without Accessibility.
#[derive(Clone)]
pub(super) struct FakeElement {
    pub(super) window_id: WindowId,
    pub(super) facts: AXWindowFacts,
}

/// Deterministic stand-in for the real Accessibility reads.
///
/// A PID in `unresponsive` burns exactly the budget it is handed and times
/// out, which is what the real long tail costs; the clock advances by the
/// simulated read instead of sleeping, so a 1.1 s generation is proven in
/// microseconds and the elapsed generation time is an assertion.
pub(super) struct FakeReads {
    pub(super) clock: Rc<Cell<Instant>>,
    pub(super) unresponsive: HashSet<ProcessId>,
    /// How long `AXHidden` takes when the application answers. A delay
    /// longer than the handed timeout times out instead.
    pub(super) hidden_delay: HashMap<ProcessId, Duration>,
    /// How long `AXWindows` takes when the application answers.
    pub(super) window_delay: HashMap<ProcessId, Duration>,
    pub(super) elements: HashMap<ProcessId, Vec<FakeElement>>,
    pub(super) window_reads: HashMap<ProcessId, usize>,
    pub(super) hidden_reads: HashMap<ProcessId, usize>,
    /// The timeout each `AXWindows` call was handed.
    pub(super) element_timeouts: HashMap<ProcessId, Duration>,
    pub(super) read_order: Vec<ProcessId>,
}

impl FakeReads {
    pub(super) fn new(clock: Rc<Cell<Instant>>) -> Self {
        Self {
            clock,
            unresponsive: HashSet::new(),
            hidden_delay: HashMap::new(),
            window_delay: HashMap::new(),
            elements: HashMap::new(),
            window_reads: HashMap::new(),
            hidden_reads: HashMap::new(),
            element_timeouts: HashMap::new(),
            read_order: Vec::new(),
        }
    }

    fn advance(&self, duration: Duration) {
        self.clock.set(self.clock.get() + duration);
    }

    fn timed_read(&self, delay: Option<Duration>, timeout: Duration, default: Duration) -> bool {
        match delay {
            Some(delay) => {
                self.advance(delay.min(timeout));
                delay > timeout
            }
            None => {
                self.advance(default);
                false
            }
        }
    }
}

impl GenerationReads for FakeReads {
    type Window = FakeElement;

    fn app_is_hidden(&mut self, _pid: ProcessId) -> bool {
        false
    }

    fn bundle_identifier(&mut self, _pid: ProcessId) -> Result<Option<String>, ReadError> {
        Ok(None)
    }

    fn application_is_hidden(&mut self, pid: ProcessId, timeout: Duration) -> Option<bool> {
        *self.hidden_reads.entry(pid).or_default() += 1;
        if self.unresponsive.contains(&pid) {
            self.advance(timeout);
            None
        } else {
            let timed_out = self.timed_read(
                self.hidden_delay.get(&pid).copied(),
                timeout,
                Duration::from_micros(100),
            );
            (!timed_out).then_some(false)
        }
    }

    fn window_elements(
        &mut self,
        pid: ProcessId,
        timeout: Duration,
    ) -> Result<Vec<Self::Window>, ReadError> {
        *self.window_reads.entry(pid).or_default() += 1;
        self.element_timeouts.insert(pid, timeout);
        self.read_order.push(pid);
        if self.unresponsive.contains(&pid) {
            self.advance(timeout);
            return Err(ReadError::Timeout("AXWindows".into()));
        }
        let timed_out = self.timed_read(
            self.window_delay.get(&pid).copied(),
            timeout,
            Duration::from_micros(300),
        );
        if timed_out {
            return Err(ReadError::Timeout("AXWindows".into()));
        }
        Ok(self.elements.get(&pid).cloned().unwrap_or_default())
    }

    fn window_id(
        &mut self,
        window: &Self::Window,
        _timeout: Duration,
    ) -> Result<Option<WindowId>, ReadError> {
        self.advance(Duration::from_micros(100));
        Ok(Some(window.window_id))
    }

    fn read_facts(
        &mut self,
        window: &Self::Window,
        _timeout: Duration,
    ) -> Result<AXWindowFacts, ReadError> {
        self.advance(Duration::from_micros(300));
        Ok(window.facts.clone())
    }

    fn focused(&mut self, _timeout: Duration) -> Result<Option<FocusedWindowSnapshot>, ReadError> {
        self.advance(Duration::from_micros(100));
        Ok(None)
    }
}

/// One inventory window with the Normal layer and real extent the capture
/// counts as layout-writable.
pub(super) fn real_inventory_window(
    window_id: WindowId,
    pid: ProcessId,
    is_on_screen: bool,
) -> Window {
    Window {
        id: window_id,
        pid,
        app_name: Some("App".into()),
        layer: slat_platform_api::legacy::WindowLayer::Normal,
        is_on_screen,
        snapshot: None,
        cg_bounds: Some(slat_platform_api::legacy::Rect::new(0.0, 0.0, 300.0, 200.0)),
    }
}

pub(super) fn fake_element(window_id: WindowId) -> FakeElement {
    FakeElement {
        window_id,
        facts: AXWindowFacts::default(),
    }
}

pub(super) fn run_generation(
    reads: &mut FakeReads,
    responsiveness: &mut ApplicationResponsiveness,
    windows: Vec<Window>,
) -> WindowSnapshot {
    run_generation_resuming(reads, responsiveness, &mut None, windows)
}

pub(super) fn run_generation_resuming(
    reads: &mut FakeReads,
    responsiveness: &mut ApplicationResponsiveness,
    resume_at: &mut Option<ProcessId>,
    windows: Vec<Window>,
) -> WindowSnapshot {
    let clock = Rc::clone(&reads.clock);
    let now = move || clock.get();
    let seq = || 0_u64;
    let budget = GenerationBudget::new(now());
    capture_generation(
        windows,
        reads,
        &now,
        &seq,
        responsiveness,
        resume_at,
        budget,
    )
    .expect("the fake reads never fail the whole generation")
}
