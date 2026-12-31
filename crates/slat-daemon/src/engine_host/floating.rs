use super::*;

#[derive(Debug, Clone, Copy, PartialEq)]
enum FloatingMoveObservation {
    Observed(Rect),
    Unchanged,
    Unreadable,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum FloatingSettleKind {
    Move,
    Geometry,
}

/// One floating geometry write whose observed frame has not changed yet.
/// The tick boundary polls it against the injected clock until the frame
/// changes or the settle timeout expires; the command itself never sleeps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::engine_host) struct FloatingSettle {
    window_id: WindowId,
    before: Rect,
    kind: FloatingSettleKind,
    deadline: Instant,
}

impl FloatingSettle {
    pub(in crate::engine_host) fn deadline(&self) -> Instant {
        self.deadline
    }
}

fn valid_frame(frame: Rect) -> bool {
    frame.origin.x.is_finite()
        && frame.origin.y.is_finite()
        && frame.size.width.is_finite()
        && frame.size.height.is_finite()
        && frame.size.width >= 0.0
        && frame.size.height >= 0.0
}

fn display_owning_frame(displays: &[DisplayInfo], frame: Rect) -> Option<DisplayInfo> {
    displays
        .iter()
        .filter_map(|display| {
            let width = (frame.origin.x + frame.size.width)
                .min(display.frame.origin.x + display.frame.size.width)
                - frame.origin.x.max(display.frame.origin.x);
            let height = (frame.origin.y + frame.size.height)
                .min(display.frame.origin.y + display.frame.size.height)
                - frame.origin.y.max(display.frame.origin.y);
            (width > 0.0 && height > 0.0).then_some((display, width * height))
        })
        .max_by(|(_, left), (_, right)| left.total_cmp(right))
        .map(|(display, _)| display.clone())
}

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(crate) fn move_floating_by(&mut self, dx: f64, dy: f64) -> FloatingMoveOutcome {
        self.move_floating_by_at(Instant::now(), dx, dy)
    }

    pub(crate) fn move_floating_by_at(
        &mut self,
        now: Instant,
        dx: f64,
        dy: f64,
    ) -> FloatingMoveOutcome {
        if !dx.is_finite() || !dy.is_finite() {
            return FloatingMoveOutcome::Failed;
        }
        if self.is_floating_geometry_settling() {
            return FloatingMoveOutcome::Failed;
        }
        #[cfg(debug_assertions)]
        if !self.desktop_io_enabled {
            return self
                .e2e_geometry_outcomes
                .pop_front()
                .map(FloatingMoveOutcome::from)
                .unwrap_or(FloatingMoveOutcome::Failed);
        }
        if !self.desktop_io_enabled {
            return FloatingMoveOutcome::Failed;
        }
        // A floating move is a command: it acts on the Focus Owner a live read
        // resolves now, never on a remembered one.
        let Some(window_id) = self
            .resolve_command_focus(&EngineCommand::Swap(FocusDirection::Right))
            .and_then(FocusOwner::floating_window_id)
        else {
            return FloatingMoveOutcome::NoFloatingFocus;
        };
        if dx == 0.0 && dy == 0.0 {
            return FloatingMoveOutcome::Applied;
        }
        let Some(surface) = self.active_surface(window_id) else {
            return FloatingMoveOutcome::Failed;
        };
        let live = match self.desktop.live_window(surface) {
            Ok(Some(live)) => live,
            Ok(None) => {
                self.report_window_error(
                    "floating move target unreadable",
                    surface,
                    "window no longer exists".into(),
                );
                return FloatingMoveOutcome::Failed;
            }
            Err(error) => {
                self.report_window_error(
                    "floating move target unreadable",
                    surface,
                    error.to_string(),
                );
                return FloatingMoveOutcome::Failed;
            }
        };
        let Some(before) = live.frame else {
            self.report_window_error(
                "floating move target unreadable",
                surface,
                "window frame is unavailable".into(),
            );
            return FloatingMoveOutcome::Failed;
        };
        if !live.is_movable {
            return FloatingMoveOutcome::Refused;
        }
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error(
                    "floating move display inventory unreadable",
                    error.to_string(),
                );
                return FloatingMoveOutcome::Failed;
            }
        };
        let Some(display) = display_owning_frame(&displays, before) else {
            self.report_window_error(
                "floating move display unreadable",
                surface,
                "no display owns the current frame".into(),
            );
            return FloatingMoveOutcome::Failed;
        };
        if !valid_frame(before)
            || !valid_frame(display.frame)
            || !valid_frame(display.visible_frame)
        {
            self.report_window_error(
                "floating move geometry unreadable",
                surface,
                "frame or display bounds are not finite".into(),
            );
            return FloatingMoveOutcome::Failed;
        }
        let raw_target = Rect::new(
            before.origin.x + dx,
            before.origin.y + dy,
            before.size.width,
            before.size.height,
        );
        let requested =
            FloatingGeometry::clamped_move_target(before, dx, dy, display.visible_frame);
        if FloatingGeometry::rects_identical(requested, before) {
            return if FloatingGeometry::rects_identical(raw_target, requested) {
                FloatingMoveOutcome::Applied
            } else {
                FloatingMoveOutcome::Clamped(before)
            };
        }

        let write_result = self.write_floating_frame(surface, before, requested);
        if write_result.is_ok() {
            self.converge_desired_geometry_at(now);
        }
        let observed = if write_result.is_ok() {
            self.observe_floating_move(surface, before)
        } else {
            FloatingMoveObservation::Unchanged
        };

        if let Err(error) = write_result {
            self.report_window_error("floating move write refused", surface, error.to_string());
            return FloatingMoveOutcome::Refused;
        }
        self.submit_desired_writes(&[(
            surface,
            Some(before),
            requested,
            slat_engine::LedgerWindowKind::Floating,
            false,
        )]);
        let observed = match observed {
            FloatingMoveObservation::Observed(observed) => observed,
            FloatingMoveObservation::Unchanged => {
                self.start_floating_settle(now, surface, before, FloatingSettleKind::Move);
                return FloatingMoveOutcome::Refused;
            }
            FloatingMoveObservation::Unreadable => return FloatingMoveOutcome::Failed,
        };
        if FloatingGeometry::rects_identical(observed, before) {
            return FloatingMoveOutcome::Refused;
        }
        if !FloatingGeometry::rects_identical(observed, requested) {
            FloatingMoveOutcome::Clamped(observed)
        } else if !FloatingGeometry::rects_identical(raw_target, requested) {
            FloatingMoveOutcome::Clamped(requested)
        } else {
            FloatingMoveOutcome::Applied
        }
    }

    pub(super) fn apply_floating_geometry(
        &mut self,
        direction: FocusDirection,
        resize: bool,
    ) -> Option<GeometryOutcome> {
        self.apply_floating_geometry_at(Instant::now(), direction, resize)
    }

    pub(super) fn apply_floating_geometry_at(
        &mut self,
        now: Instant,
        direction: FocusDirection,
        resize: bool,
    ) -> Option<GeometryOutcome> {
        if self.is_floating_geometry_settling() {
            return None;
        }
        #[cfg(debug_assertions)]
        if !self.desktop_io_enabled {
            return self.e2e_geometry_outcomes.pop_front();
        }
        if !self.desktop_io_enabled {
            return None;
        }
        let window_id = self
            .resolve_command_focus(&EngineCommand::Swap(FocusDirection::Right))
            .and_then(FocusOwner::floating_window_id)?;
        let surface = self.active_surface(window_id)?;
        let live = self.desktop.live_window(surface).ok().flatten()?;
        if (resize && !live.is_resizable) || (!resize && !live.is_movable) {
            return Some(GeometryOutcome::Refused);
        }
        let before = live.frame?;
        let requested = if resize {
            FloatingGeometry::resize_target(before, direction)
        } else {
            FloatingGeometry::move_target(before, direction)
        };

        let write_result = self.write_floating_frame(surface, before, requested);
        if write_result.is_ok() {
            self.converge_desired_geometry_at(now);
        }
        let observed = if write_result.is_ok() {
            self.observe_floating_geometry(surface, before)
        } else {
            None
        };
        if write_result.is_ok() && observed.is_none() {
            self.start_floating_settle(now, surface, before, FloatingSettleKind::Geometry);
        }

        if let Err(error) = write_result {
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), self.window_label(window_id).to_string());
            fields.insert("reason".into(), error.to_string());
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                slat_platform_api::legacy::DiagnosticLevel::Error,
                "floating geometry write refused",
                fields,
                BTreeMap::new(),
            ));
        }
        Some(FloatingGeometry::outcome(
            before,
            requested,
            observed.unwrap_or(before),
        ))
    }

    fn write_floating_frame(
        &mut self,
        window_id: WindowId,
        before: Rect,
        requested: Rect,
    ) -> Result<(), WindowWriteError> {
        // A Floating write supersedes any frame timeline an earlier layout
        // write started for this window: the gesture owns its frame from here.
        self.forget_stand_in_animation_for_surface(window_id);
        // Item #196: resizing or moving a Floating window while it is parked
        // offscreen is a Park write (EUI suppressed); an on-screen move or
        // resize stays an ordinary Place and never turns EUI off.
        let screens = self
            .desktop
            .displays()
            .map(|displays| {
                displays
                    .into_iter()
                    .map(|display| display.visible_frame)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let parked =
            !screens.is_empty() && !slat_platform_api::legacy::frame_is_visible(before, &screens);
        let intent = if parked {
            WriteIntent::park(requested)
        } else {
            WriteIntent::place(requested, false)
        };
        self.floating_geometry_settling = true;
        self.scheduler.set_gate(ReconcileGate::Settling, false);
        let result = self.writer.write(window_id, intent);
        self.scheduler.set_gate(ReconcileGate::Settling, true);
        self.floating_geometry_settling = false;
        result
    }

    fn observe_floating_geometry(&self, window_id: WindowId, before: Rect) -> Option<Rect> {
        let Ok(Some(live)) = self.desktop.live_window(window_id) else {
            return None;
        };
        let current = live.frame?;
        (!FloatingGeometry::rects_equal(current, before)).then_some(current)
    }

    fn observe_floating_move(&self, window_id: WindowId, before: Rect) -> FloatingMoveObservation {
        match self.desktop.live_window(window_id) {
            Ok(Some(live)) => {
                let Some(current) = live.frame else {
                    return FloatingMoveObservation::Unreadable;
                };
                if FloatingGeometry::rects_identical(current, before) {
                    FloatingMoveObservation::Unchanged
                } else {
                    FloatingMoveObservation::Observed(current)
                }
            }
            Ok(None) | Err(_) => FloatingMoveObservation::Unreadable,
        }
    }

    fn start_floating_settle(
        &mut self,
        now: Instant,
        window_id: WindowId,
        before: Rect,
        kind: FloatingSettleKind,
    ) {
        self.floating_settle = Some(FloatingSettle {
            window_id,
            before,
            kind,
            deadline: now + Duration::from_millis(slat_platform_api::legacy::SETTLE_TIMEOUT_MILLIS),
        });
    }

    /// Cross-frame settle poll: resolve a pending floating write as soon as its
    /// observed frame moves, or drop it at the settle timeout.
    pub(in crate::engine_host) fn advance_floating_settle(&mut self, now: Instant) {
        let Some(settle) = self.floating_settle else {
            return;
        };
        if now >= settle.deadline {
            self.floating_settle = None;
            return;
        }
        let changed = match settle.kind {
            FloatingSettleKind::Move => matches!(
                self.observe_floating_move(settle.window_id, settle.before),
                FloatingMoveObservation::Observed(_)
            ),
            FloatingSettleKind::Geometry => self
                .observe_floating_geometry(settle.window_id, settle.before)
                .is_some(),
        };
        if changed {
            self.floating_settle = None;
        }
    }

    pub(in crate::engine_host) fn floating_settle_deadline(&self) -> Option<Instant> {
        self.floating_settle.map(|settle| settle.deadline())
    }

    pub(crate) fn is_floating_geometry_settling(&self) -> bool {
        self.floating_geometry_settling || self.floating_settle.is_some()
    }

    #[cfg(test)]
    pub(crate) fn set_floating_geometry_settling_for_test(&mut self, settling: bool) {
        self.floating_geometry_settling = settling;
    }
}
