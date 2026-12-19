//! Window reading layer for background pre-layout: overlays hydrated
//! off-Space AX facts on top of the ordinary registry reader.

use spool_domain::{
    DisplayId, LiveWindow, LogicalWindowId, OffSpaceWindowFacts, Point, ProcessId, ReadError, Rect,
    Window, WindowFilterOptions, WindowId, WindowLayer, WindowLimits, WindowReading,
};
use std::collections::BTreeMap;

/// Window reading layer that overlays Ticket 02's hydrated off-Space AX facts
/// (notably `min_size` and the live frame) on top of the ordinary reader.
pub(super) struct BackgroundReader<R> {
    inner: R,
    facts: BTreeMap<LogicalWindowId, OffSpaceWindowFacts>,
    allow_inner_size_limits: bool,
}

impl<R: WindowReading> BackgroundReader<R> {
    pub(super) fn new(
        inner: R,
        facts: BTreeMap<LogicalWindowId, OffSpaceWindowFacts>,
        allow_inner_size_limits: bool,
    ) -> Self {
        Self {
            inner,
            facts,
            allow_inner_size_limits,
        }
    }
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
            if !self.allow_inner_size_limits {
                // Hydrated facts already merged AX min/max with the
                // WindowServer constraints on the background worker; a missing
                // max_size is a legitimate unbounded fact, so never fall back
                // to the inner read on the engine thread.
                return Ok(WindowLimits::from_sizes(facts.min_size, facts.max_size));
            }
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
