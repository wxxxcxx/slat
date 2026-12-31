use super::*;
use slat_platform_api::legacy::{
    CreateSpaceOutcome, DestroySpaceOutcome, DestroySpaceTarget, MoveSpaceOutcome, MoveSpaceTarget,
    plan_destroy_space, plan_move_space,
};

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Create a desktop Space on the focused display.
    pub(crate) fn create_space(&mut self) -> CreateSpaceOutcome {
        let outcome = self.create_space_inner();
        self.announce_space_create_outcome(outcome)
    }

    fn create_space_inner(&mut self) -> CreateSpaceOutcome {
        if !self.desktop_io_enabled {
            return CreateSpaceOutcome::Unsupported;
        }
        let Some(display) = self.lifecycle_display() else {
            return CreateSpaceOutcome::Failed;
        };
        let outcome = self.writer.create_space_on_display(&display.id);
        if matches!(
            outcome,
            CreateSpaceOutcome::Failed | CreateSpaceOutcome::Unsupported
        ) {
            self.report_space_failure("createSpace", &display, outcome.as_str());
        }
        if matches!(outcome, CreateSpaceOutcome::Created(_)) {
            self.scheduler
                .mark_dirty(slat_engine::DirtyReason::SpaceChanged);
        }
        outcome
    }

    /// Destroy the requested desktop Space on the focused display.
    pub(crate) fn destroy_space(&mut self, target: DestroySpaceTarget) -> DestroySpaceOutcome {
        let outcome = self.destroy_space_inner(target);
        self.announce_space_destroy_outcome(outcome)
    }

    fn destroy_space_inner(&mut self, target: DestroySpaceTarget) -> DestroySpaceOutcome {
        if !self.desktop_io_enabled {
            return DestroySpaceOutcome::Unsupported;
        }
        let Some(display) = self.lifecycle_display() else {
            return DestroySpaceOutcome::Failed;
        };
        let Some(spaces) = display.spaces.clone() else {
            return DestroySpaceOutcome::Failed;
        };
        let (space_id, index) = match plan_destroy_space(&spaces, display.current_space, target) {
            Ok(resolved) => resolved,
            Err(outcome) => {
                if matches!(
                    outcome,
                    DestroySpaceOutcome::Failed | DestroySpaceOutcome::Unsupported
                ) {
                    self.report_space_failure("destroySpace", &display, outcome.as_str());
                }
                return outcome;
            }
        };
        let outcome = self
            .writer
            .destroy_space_on_display(&display.id, space_id, index);
        if matches!(
            outcome,
            DestroySpaceOutcome::Failed | DestroySpaceOutcome::Unsupported
        ) {
            self.report_space_failure("destroySpace", &display, outcome.as_str());
        }
        if matches!(outcome, DestroySpaceOutcome::Destroyed(_)) {
            self.scheduler
                .mark_dirty(slat_engine::DirtyReason::SpaceChanged);
        }
        outcome
    }

    /// Reorder the current desktop Space on the focused display.
    pub(crate) fn move_space(&mut self, target: MoveSpaceTarget) -> MoveSpaceOutcome {
        let outcome = self.move_space_inner(target);
        self.announce_space_move_outcome(outcome)
    }

    fn move_space_inner(&mut self, target: MoveSpaceTarget) -> MoveSpaceOutcome {
        if !self.desktop_io_enabled {
            return MoveSpaceOutcome::Unsupported;
        }
        let Some(display) = self.lifecycle_display() else {
            return MoveSpaceOutcome::Failed;
        };
        let Some(spaces) = display.spaces.clone() else {
            return MoveSpaceOutcome::Failed;
        };
        let (space_id, target_index) = match plan_move_space(&spaces, display.current_space, target)
        {
            Ok(resolved) => resolved,
            Err(outcome) => {
                if matches!(
                    outcome,
                    MoveSpaceOutcome::Failed | MoveSpaceOutcome::Unsupported
                ) {
                    self.report_space_failure("moveSpace", &display, outcome.as_str());
                }
                return outcome;
            }
        };
        let outcome = self
            .writer
            .move_space_on_display(&display.id, space_id, target_index);
        if matches!(
            outcome,
            MoveSpaceOutcome::Failed | MoveSpaceOutcome::Unsupported
        ) {
            self.report_space_failure("moveSpace", &display, outcome.as_str());
        }
        if matches!(outcome, MoveSpaceOutcome::Moved { .. }) {
            self.scheduler
                .mark_dirty(slat_engine::DirtyReason::SpaceChanged);
        }
        outcome
    }

    fn lifecycle_display(&self) -> Option<DisplayInfo> {
        match self.desktop.displays() {
            Ok(displays) => self.focus_display(&displays),
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                None
            }
        }
    }

    /// Leave at most one diagnostic per failed or unsupported command.
    fn report_space_failure(&self, command: &str, display: &DisplayInfo, outcome: &str) {
        let mut fields = BTreeMap::new();
        fields.insert("command".into(), command.into());
        fields.insert("display".into(), display.id.0.clone());
        fields.insert("outcome".into(), outcome.into());
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            slat_platform_api::legacy::DiagnosticLevel::Error,
            "Space lifecycle command did not complete",
            fields,
            BTreeMap::new(),
        ));
    }
}
