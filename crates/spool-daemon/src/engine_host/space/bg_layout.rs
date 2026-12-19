//! Instant, zero-animation pre-layout for background `UserDesktop` Spaces
//! (Item 213 ticket 03).
//!
//! One dirty background Space is laid out per tick after background AX
//! hydration, always yielding to any foreground transition or drag. The pass
//! addresses the named Space directly, never touches `current_space()` or
//! focus, writes through the off-Space instant path and never raises or
//! activates a window.

use super::bg_discovery::{BackgroundSpaceDiscovery, BackgroundSpaceLookup};
use super::bg_settle::{format_rect, origin_off};
use super::*;
use crate::engine_host::registry_ports::RegistryReader;
use crate::standin_host::EngineStandIns;
use spool_domain::{
    InstantPresentation, LayoutWindowStatus, LiveWindow, LogicalWindowId, OffSpaceWindowFacts,
    PassFacts, PassOrigin, Point, Reach, ReadError, SnapshotTarget, SpaceId, StandIn,
    StandInContent, StandInMode, StandInPresenter, TransitionKind, WindowId, WindowLayer,
    WindowLimits, WindowReading, WindowWriting, WriteAxes, WriteIntent, WriteKind,
    apply_settled_layout_with_transitions,
};
use std::cell::RefCell;
use std::rc::Rc;

impl BackgroundSpaceDiscovery {
    /// Seed AX facts for a window already admitted into a background Space so
    /// the instant pass does not depend on a later discovery read.
    pub(in crate::engine_host) fn seed_hydrated_facts(
        &mut self,
        space: SpaceId,
        window: WindowId,
        facts: OffSpaceWindowFacts,
    ) {
        if self.hydrated_facts.len() >= super::bg_discovery::BG_DISCOVERY_QUEUE_LIMIT {
            self.hydrated_facts.clear();
        }
        self.hydrated_facts.insert((space, window), facts);
    }
}

/// Shared success/failure gate between the stand-in layer and the park writer.
type BackgroundPresentationGate = Rc<RefCell<BTreeMap<WindowId, bool>>>;

fn legacy_key(logical: LogicalWindowId) -> WindowId {
    WindowId(u32::try_from(logical.0).unwrap_or(u32::MAX))
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Advance at most one dirty background `UserDesktop` Space. A live
    /// foreground transition, frame animation or drag yields the whole tick
    /// without consuming the dirty mark.
    pub(in crate::engine_host) fn drain_background_space_layout(&mut self) {
        self.drain_background_space_layout_at(Instant::now());
    }

    pub(in crate::engine_host) fn drain_background_space_layout_at(&mut self, now: Instant) {
        if self.background_space_discovery.bg_layout_dirty.is_empty()
            || !self.desktop_io_enabled
            || !self.facts.effective_tiling_enabled()
            || self.foreground_owns_tick()
        {
            return;
        }
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(_) => return,
        };
        let mut deferred = Vec::new();
        let mut target = None;
        while let Some(space) = self.background_space_discovery.take_next_dirty_space(now) {
            match crate::engine_host::space::bg_discovery::classify_background_user_desktop_space(
                &displays, space,
            ) {
                BackgroundSpaceLookup::Target(screen_bounds) => {
                    target = Some((space, screen_bounds));
                    break;
                }
                BackgroundSpaceLookup::Skip => {
                    // Strictly skip fullscreen, other and visible Spaces.
                }
                BackgroundSpaceLookup::Unknown => {
                    // The Space strip is not readable yet: keep the mark and
                    // surface the deferral instead of silently dropping work.
                    deferred.push(space);
                    let mut fields = BTreeMap::new();
                    fields.insert("space".into(), space.0.to_string());
                    self.desktop_diagnostics.report(DiagnosticEvent::new(
                        spool_domain::DiagnosticLevel::Notice,
                        "background Space pre-layout deferred: Space inventory unreadable",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
        }
        for space in deferred {
            self.background_space_discovery
                .bg_layout_dirty
                .insert(space);
        }
        if let Some((space, screen_bounds)) = target {
            self.run_background_space_layout(space, screen_bounds, now);
        }
    }

    fn run_background_space_layout(&mut self, space: SpaceId, screen_bounds: Rect, now: Instant) {
        let config = self.spaces.config().clone();
        let facts = self.collect_background_facts(space);
        let grace = self.control_grace();
        let registry_reader = RegistryReader::new(&self.desktop, &self.identity);
        let reader = BackgroundReader {
            inner: registry_reader,
            facts,
        };
        let inner_writer = control_grace_writer(&self.writer, &self.identity, grace);
        let gate: BackgroundPresentationGate = Rc::new(RefCell::new(BTreeMap::new()));
        let place_targets: Rc<RefCell<BTreeMap<WindowId, Rect>>> =
            Rc::new(RefCell::new(BTreeMap::new()));
        let writer = BackgroundWindowWriter {
            inner: inner_writer,
            gate: gate.clone(),
            place_targets: place_targets.clone(),
        };
        let pass_facts = PassFacts {
            origin: PassOrigin::Background,
            screen_bounds,
            offscreen_corner: config.offscreen_corner,
            standin_fade_out_duration_ms: config.standin_fade_out_duration_ms,
        };
        let (report, begins, contents) = {
            let Some((tree, memory)) = self.spaces.layout_pass_state(Some(space), FocusOwner::None)
            else {
                return;
            };
            let already_presented = self.standins.presented_windows();
            let mut contents = BTreeMap::new();
            for (_, window_id) in tree.all_leaves() {
                let content = self
                    .standins
                    .standin_content(window_id)
                    .unwrap_or(StandInContent::Snapshot(None));
                // The stand-in query has no Space identity; the target
                // Space's SnapshotProxy memory confirms this cover belongs
                // to the window the unpark arm is about to park.
                if already_presented.contains(&window_id) && memory.has_standin_proxy(window_id) {
                    gate.borrow_mut().insert(legacy_key(window_id), true);
                }
                contents.insert(window_id, content);
            }
            let mut standins = BackgroundStandIns {
                inner: &mut *self.standins,
                target_space: space,
                presented: gate.clone(),
                contents,
            };
            let mut presentation = InstantPresentation;
            let (report, begins) = apply_settled_layout_with_transitions(
                &tree,
                pass_facts,
                &reader,
                &writer,
                &self.desktop_diagnostics,
                &mut standins,
                memory,
                &mut presentation,
                now,
            );
            let contents = standins.contents;
            (report, begins, contents)
        };
        if !begins.is_empty() {
            self.report_error(
                "background Space layout began an animation",
                format!("Space {} began {} transitions", space.0, begins.len()),
            );
        }
        let mut settle_deviations = Vec::new();
        let mut unverified = false;
        {
            let targets = place_targets.borrow();
            for result in &report.window_results {
                if !matches!(result.status, LayoutWindowStatus::Written(_)) {
                    continue;
                }
                let surface = legacy_key(result.window_id);
                let Some(target) = targets.get(&surface).copied() else {
                    continue;
                };
                let Some(observed) = self.desktop.window_server_frame(surface) else {
                    unverified = true;
                    continue;
                };
                if origin_off(target, observed) {
                    settle_deviations.push((result.window_id, target, observed));
                }
            }
        }
        let needs_settle_retry = !settle_deviations.is_empty();
        if needs_settle_retry {
            let scheduled = self
                .background_space_discovery
                .bg_layout_settle
                .schedule(space, now);
            if scheduled {
                self.background_space_discovery
                    .bg_layout_dirty
                    .insert(space);
            } else {
                for (logical, target, observed) in &settle_deviations {
                    let mut fields = BTreeMap::new();
                    fields.insert("space".into(), space.0.to_string());
                    fields.insert("window".into(), logical.0.to_string());
                    fields.insert("requested".into(), format_rect(*target));
                    fields.insert("observed".into(), format_rect(*observed));
                    self.desktop_diagnostics.report(DiagnosticEvent::new(
                        spool_domain::DiagnosticLevel::Notice,
                        "background Space pre-layout origin did not settle after bounded retries",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
        } else {
            self.background_space_discovery
                .bg_layout_settle
                .clear(space);
        }
        let applied = begins.is_empty()
            && report.unreadable_windows.is_empty()
            && report.errors == 0
            && !contents.is_empty()
            && gate.borrow().values().all(|presented| *presented)
            && report
                .window_results
                .iter()
                .all(|result| !matches!(result.status, LayoutWindowStatus::Rejected { .. }))
            && !needs_settle_retry
            && !unverified;
        if applied {
            let mut fields = BTreeMap::new();
            fields.insert("space".into(), space.0.to_string());
            fields.insert("windows".into(), contents.len().to_string());
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "background Space pre-layout applied",
                fields,
                BTreeMap::new(),
            ));
        }
        if report.unreadable_windows.is_empty() && report.window_results.is_empty() {
            return;
        }
        let failed = gate
            .borrow()
            .iter()
            .filter_map(|(window_id, presented)| {
                (!presented).then_some(LogicalWindowId(u64::from(window_id.0)))
            })
            .collect::<Vec<_>>();
        for window_id in failed {
            let content = contents
                .get(&window_id)
                .cloned()
                .unwrap_or(StandInContent::Snapshot(None));
            self.queue_background_standin_rebuild(window_id, space, content);
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), self.window_label(window_id).to_string());
            fields.insert("space".into(), space.0.to_string());
            self.report_standin_space(
                spool_domain::DiagnosticLevel::Notice,
                "background stand-in could not be presented on target Space; real window left in place",
                fields,
            );
        }
    }

    fn collect_background_facts(
        &self,
        space: SpaceId,
    ) -> BTreeMap<LogicalWindowId, OffSpaceWindowFacts> {
        let mut facts = BTreeMap::new();
        for ((fact_space, surface), value) in &self.background_space_discovery.hydrated_facts {
            if *fact_space != space {
                continue;
            }
            if let Some(logical) = self.identity.logical_id_for_surface(*surface) {
                facts.insert(logical, value.clone());
            }
        }
        facts
    }
}

/// Window reading layer that overlays Ticket 02's hydrated off-Space AX facts
/// (notably `min_size` and the live frame) on top of the ordinary reader.
struct BackgroundReader<R> {
    inner: R,
    facts: BTreeMap<LogicalWindowId, OffSpaceWindowFacts>,
}

impl<R: WindowReading> WindowReading for BackgroundReader<R> {
    fn windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        self.inner.windows(filter, display)
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        let logical = LogicalWindowId(u64::from(window_id.0));
        if let Some(facts) = self.facts.get(&logical) {
            if let Ok(Some(live)) = self.inner.live_window(window_id) {
                return Ok(Some(live));
            }
            return Ok(Some(synthetic_live_window(window_id, facts)));
        }
        self.inner.live_window(window_id)
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        self.inner.focused_window()
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        if let Some(facts) = self.facts.get(&LogicalWindowId(u64::from(window_id.0))) {
            let fallback = self.inner.size_limits(window_id);
            return Ok(WindowLimits::from_off_space_facts(facts, fallback));
        }
        self.inner.size_limits(window_id)
    }

    fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
        self.inner.window_server_frame(window_id)
    }

    fn window_ids_at(&self, point: Point) -> Result<Vec<WindowId>, ReadError> {
        self.inner.window_ids_at(point)
    }
}

fn synthetic_live_window(window_id: WindowId, facts: &OffSpaceWindowFacts) -> LiveWindow {
    LiveWindow {
        window: Window {
            id: window_id,
            pid: ProcessId(0),
            app_name: None,
            layer: WindowLayer::Normal,
            is_on_screen: false,
            snapshot: None,
            cg_bounds: facts.frame,
        },
        frame: facts.frame,
        title: facts.title.clone(),
        subrole: facts.subrole.clone(),
        identifier: None,
        has_titlebar: facts.has_titlebar,
        is_movable: true,
        is_resizable: facts.is_resizable,
        is_minimized: facts.is_minimized,
        is_full_screen: facts.is_full_screen,
        is_hidden: false,
        tab_group_hash: None,
    }
}

/// Writer layer enforcing the background contract: every placement is instant
/// and reaches the off-Space locator; a park is allowed only after the proxy
/// stand-in was presented on the target Space.
struct BackgroundWindowWriter<W> {
    inner: W,
    gate: BackgroundPresentationGate,
    place_targets: Rc<RefCell<BTreeMap<WindowId, Rect>>>,
}

impl<W: WindowWriting> WindowWriting for BackgroundWindowWriter<W> {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        let frame = intent.frame;
        let kind = match intent.kind {
            WriteKind::Place {
                clamping,
                pid,
                axes,
                ..
            } => {
                self.place_targets.borrow_mut().insert(window_id, frame);
                WriteKind::Place {
                    transition: TransitionKind::Instant,
                    reach: Reach::OffSpace,
                    clamping,
                    pid,
                    interactive: false,
                    axes,
                }
            }
            WriteKind::Unpark { .. } => {
                self.place_targets.borrow_mut().insert(window_id, frame);
                WriteKind::Place {
                    transition: TransitionKind::Instant,
                    reach: Reach::OffSpace,
                    clamping: false,
                    pid: None,
                    interactive: false,
                    axes: WriteAxes::Full,
                }
            }
            WriteKind::Park { .. } => match self.gate.borrow().get(&window_id).copied() {
                Some(true) => WriteKind::Park { interactive: false },
                Some(false) | None => {
                    return Err(WindowWriteError::Platform(format!(
                        "background window #{} has no presentable stand-in; real window left untouched",
                        window_id.0
                    )));
                }
            },
        };
        self.inner.write(window_id, WriteIntent { frame, kind })
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(format!(
            "background Space layout must not raise window #{}",
            window_id.0
        )))
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(format!(
            "background Space layout must not activate window #{}",
            window_id.0
        )))
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.minimize(window_id)
    }
}

/// Stand-in layer redirecting proxy presentation to the background Space via
/// Ticket 01's zero-flash `present_on_space`, recording whether it succeeded.
struct BackgroundStandIns<'a> {
    inner: &'a mut dyn EngineStandIns,
    target_space: SpaceId,
    presented: BackgroundPresentationGate,
    contents: BTreeMap<LogicalWindowId, StandInContent>,
}

impl StandInPresenter for BackgroundStandIns<'_> {
    fn present(&mut self, stand_in: StandIn, rect: Rect, _content: StandInContent) {
        let content = self
            .contents
            .get(&stand_in)
            .cloned()
            .unwrap_or(StandInContent::Snapshot(None));
        let presented = EngineStandIns::present_on_space(
            self.inner,
            stand_in,
            self.target_space,
            rect,
            StandInMode::Resident,
            content,
        );
        self.presented
            .borrow_mut()
            .insert(legacy_key(stand_in), presented);
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        if self.presented.borrow().get(&legacy_key(stand_in)) == Some(&true) {
            self.inner.register_snapshot(stand_in, target);
        }
    }

    fn unregister_snapshot(&mut self, stand_in: StandIn) {
        self.inner.unregister_snapshot(stand_in);
    }

    fn set_mode(&mut self, stand_in: StandIn, mode: StandInMode) {
        if self.presented.borrow().get(&legacy_key(stand_in)) == Some(&true) {
            self.inner.set_mode(stand_in, mode);
        }
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        self.inner.dismiss(stand_in);
    }

    fn dismiss_with_fade(&mut self, stand_in: StandIn, duration_ms: u64) {
        self.inner.dismiss_with_fade(stand_in, duration_ms);
    }

    fn move_to_space(&mut self, stand_in: StandIn, target_space: SpaceId) -> bool {
        self.inner.move_to_space(stand_in, target_space)
    }
}
