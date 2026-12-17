use super::*;
use crate::identity_bridge::legacy_logical_to_surface;

#[derive(Debug, Clone, Copy, PartialEq)]
enum FloatingMoveObservation {
    Observed(Rect),
    Unchanged,
    Unreadable,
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

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn move_floating_by(&mut self, dx: f64, dy: f64) -> FloatingMoveOutcome {
        if !dx.is_finite() || !dy.is_finite() {
            return FloatingMoveOutcome::Failed;
        }
        if self.floating_geometry_settling {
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
        let live = match self
            .desktop
            .live_window(legacy_logical_to_surface(window_id))
        {
            Ok(Some(live)) => live,
            Ok(None) => {
                self.report_window_error(
                    "floating move target unreadable",
                    legacy_logical_to_surface(window_id),
                    "window no longer exists".into(),
                );
                return FloatingMoveOutcome::Failed;
            }
            Err(error) => {
                self.report_window_error(
                    "floating move target unreadable",
                    legacy_logical_to_surface(window_id),
                    error.to_string(),
                );
                return FloatingMoveOutcome::Failed;
            }
        };
        let Some(before) = live.frame else {
            self.report_window_error(
                "floating move target unreadable",
                legacy_logical_to_surface(window_id),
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
                legacy_logical_to_surface(window_id),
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
                legacy_logical_to_surface(window_id),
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

        let write_result =
            self.write_floating_frame(legacy_logical_to_surface(window_id), before, requested);
        let observed = if write_result.is_ok() {
            self.await_floating_move(legacy_logical_to_surface(window_id), before)
        } else {
            FloatingMoveObservation::Unchanged
        };

        if let Err(error) = write_result {
            self.report_window_error(
                "floating move write refused",
                legacy_logical_to_surface(window_id),
                error.to_string(),
            );
            return FloatingMoveOutcome::Refused;
        }
        self.echo_ledger.arm_floating_move(
            Instant::now(),
            legacy_logical_to_surface(window_id),
            requested,
        );
        let observed = match observed {
            FloatingMoveObservation::Observed(observed) => observed,
            FloatingMoveObservation::Unchanged => return FloatingMoveOutcome::Refused,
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
        if self.floating_geometry_settling {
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
        let live = self
            .desktop
            .live_window(legacy_logical_to_surface(window_id))
            .ok()
            .flatten()?;
        if (resize && !live.is_resizable) || (!resize && !live.is_movable) {
            return Some(GeometryOutcome::Refused);
        }
        let before = live.frame?;
        let requested = if resize {
            FloatingGeometry::resize_target(before, direction)
        } else {
            FloatingGeometry::move_target(before, direction)
        };

        let write_result =
            self.write_floating_frame(legacy_logical_to_surface(window_id), before, requested);
        let observed = self.await_floating_geometry(legacy_logical_to_surface(window_id), before);

        if let Err(error) = write_result {
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), window_id.0.to_string());
            fields.insert("reason".into(), error.to_string());
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Error,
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
        _before: Rect,
        requested: Rect,
    ) -> Result<(), WindowWriteError> {
        // A Floating write supersedes any frame timeline an earlier layout
        // write started for this window: the gesture owns its frame from here.
        self.forget_frame_animation(window_id);
        self.floating_geometry_settling = true;
        self.scheduler.set_gate(ReconcileGate::Settling, false);
        // Floating Move has no stand-in, so it is the one path that still
        // consults `windowFrameAnimation`. The bounded settle readback below
        // observes the frame the application actually applied.
        //
        // A Floating Move has no stand-in, so it is the one direct-write
        // path that is not a layout pass. It keeps its single whole-frame
        // animation-intent write (and its synchronous observed-frame contract
        // for clamp reporting); the engine-driven per-frame timeline covers
        // the layout passes (ticket 02). A both-axes Floating write therefore
        // sends the whole-frame `size → position → size` protocol, never a
        // narrowed per-frame axis write.
        let result = if self.window_frame_animation {
            self.writer.write(
                window_id,
                WriteIntent {
                    frame: requested,
                    kind: WriteKind::Place {
                        transition: TransitionKind::Animated,
                        reach: Reach::Visible,
                        clamping: false,
                        pid: None,
                        interactive: false,
                        axes: spool_domain::WriteAxes::Full,
                    },
                },
            )
        } else {
            self.writer
                .write(window_id, WriteIntent::place(requested, false))
        };
        self.scheduler.set_gate(ReconcileGate::Settling, true);
        self.floating_geometry_settling = false;
        result
    }

    fn await_floating_geometry(&self, window_id: WindowId, before: Rect) -> Option<Rect> {
        let deadline = Instant::now() + Duration::from_millis(spool_domain::SETTLE_TIMEOUT_MILLIS);
        loop {
            if let Ok(Some(live)) = self.desktop.live_window(window_id)
                && let Some(current) = live.frame
                && !FloatingGeometry::rects_equal(current, before)
            {
                return Some(current);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(
                spool_domain::SETTLE_POLL_INTERVAL_MILLIS,
            ));
        }
    }

    fn await_floating_move(&self, window_id: WindowId, before: Rect) -> FloatingMoveObservation {
        let deadline = Instant::now() + Duration::from_millis(spool_domain::SETTLE_TIMEOUT_MILLIS);
        loop {
            match self.desktop.live_window(window_id) {
                Ok(Some(live)) => {
                    let Some(current) = live.frame else {
                        return FloatingMoveObservation::Unreadable;
                    };
                    if !FloatingGeometry::rects_identical(current, before) {
                        return FloatingMoveObservation::Observed(current);
                    }
                }
                Ok(None) | Err(_) => return FloatingMoveObservation::Unreadable,
            }
            if Instant::now() >= deadline {
                return FloatingMoveObservation::Unchanged;
            }
            std::thread::sleep(Duration::from_millis(
                spool_domain::SETTLE_POLL_INTERVAL_MILLIS,
            ));
        }
    }

    pub(crate) fn is_floating_geometry_settling(&self) -> bool {
        self.floating_geometry_settling
    }

    #[cfg(test)]
    pub(crate) fn set_floating_geometry_settling_for_test(&mut self, settling: bool) {
        self.floating_geometry_settling = settling;
    }
}
