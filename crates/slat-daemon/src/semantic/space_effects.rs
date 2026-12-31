//! Space switching, cross-Space window movement, and Space lifecycle effect
//! execution below the semantic core boundary.

use super::executor::report_missing_surface;
use super::{EffectExecutionSummary, SemanticExecutionContext};
use crate::identity::WindowIdentityRegistry;
use slat_core::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, DisplaySpaces, LogicalWindowId,
    MoveSpaceOutcome, SpaceId, SpaceSwitchOutcome,
};
use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, SpaceSwitchAnimation, WindowSpaceMoveOutcome,
};
use std::collections::BTreeMap;

pub(super) struct SpaceEffectBatch {
    pub(super) move_to_space: Vec<(LogicalWindowId, SpaceId)>,
    pub(super) switch_space: Vec<(DisplayId, SpaceId)>,
    pub(super) create_space: Vec<DisplayId>,
    pub(super) destroy_space: Vec<SpaceId>,
    pub(super) move_space: Vec<(SpaceId, usize)>,
}

impl SpaceEffectBatch {
    pub(super) fn is_empty(&self) -> bool {
        self.move_to_space.is_empty()
            && self.switch_space.is_empty()
            && self.create_space.is_empty()
            && self.destroy_space.is_empty()
            && self.move_space.is_empty()
    }
}

pub(super) fn execute_space_effects(
    batch: SpaceEffectBatch,
    displays: &[DisplaySpaces],
    in_flight_origin: Option<SpaceId>,
    identity: &WindowIdentityRegistry,
    ctx: &mut SemanticExecutionContext<'_>,
    summary: &mut EffectExecutionSummary,
) {
    for (id, space) in batch.move_to_space {
        let Some(surface) = identity.active_surface(id) else {
            report_missing_surface(ctx.diagnostics, "moveToSpace", id);
            continue;
        };
        match ctx.space_mover {
            Some(mover) => match mover.move_windows_to_space(&[surface], space) {
                WindowSpaceMoveOutcome::Dispatched => {
                    summary.moved_to_space.push((id, space));
                }
                WindowSpaceMoveOutcome::Indeterminate => {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), surface.0.to_string());
                    fields.insert("space".into(), space.0.to_string());
                    ctx.diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Notice,
                        "semantic window Space move indeterminate; awaiting membership readback",
                        fields,
                        BTreeMap::new(),
                    ));
                    summary.indeterminate_space_moves.push((id, space));
                }
                WindowSpaceMoveOutcome::Unsupported | WindowSpaceMoveOutcome::Failed => {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), surface.0.to_string());
                    fields.insert("space".into(), space.0.to_string());
                    ctx.diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Error,
                        "semantic window Space move refused",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            },
            None => {
                ctx.diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Notice,
                    "semantic window Space move skipped: no space mover",
                    BTreeMap::new(),
                    BTreeMap::new(),
                ));
            }
        }
    }

    let mut origin_for_switch = in_flight_origin;
    for (display, target) in batch.switch_space {
        match ctx.space_switcher {
            Some(switcher) => match switcher.switch_space(
                target,
                &display,
                SpaceSwitchAnimation::Instant,
                0,
                origin_for_switch.take(),
            ) {
                SpaceSwitchOutcome::Switched | SpaceSwitchOutcome::Noop => {
                    summary.switched_spaces.push((display, target));
                }
                SpaceSwitchOutcome::Superseded => {
                    summary.superseded_space_target = Some(target);
                    origin_for_switch = Some(target);
                }
                SpaceSwitchOutcome::Unsupported | SpaceSwitchOutcome::Failed => {
                    let mut fields = BTreeMap::new();
                    fields.insert("display".into(), display.0);
                    fields.insert("space".into(), target.0.to_string());
                    ctx.diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Error,
                        "semantic Space switch refused",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            },
            None => {
                ctx.diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Notice,
                    "semantic Space switch skipped: no space switcher",
                    BTreeMap::new(),
                    BTreeMap::new(),
                ));
            }
        }
    }

    for display in batch.create_space {
        match ctx.writer.create_space_on_display(&display) {
            CreateSpaceOutcome::Created(_) => {}
            outcome @ (CreateSpaceOutcome::Unsupported | CreateSpaceOutcome::Failed) => {
                report_lifecycle_error(ctx.diagnostics, "createSpace", &display, outcome.as_str());
            }
        }
    }

    for space in batch.destroy_space {
        let Some((display, index)) = displays.iter().find_map(|d| {
            d.spaces
                .iter()
                .position(|s| s.id == space)
                .map(|idx| (d.id.clone(), idx))
        }) else {
            let mut fields = BTreeMap::new();
            fields.insert("space".into(), space.0.to_string());
            ctx.diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                "semantic destroySpace skipped: Space not in topology",
                fields,
                BTreeMap::new(),
            ));
            continue;
        };
        match ctx.writer.destroy_space_on_display(&display, space, index) {
            DestroySpaceOutcome::Destroyed(_) => {}
            outcome => {
                report_lifecycle_error(ctx.diagnostics, "destroySpace", &display, outcome.as_str());
            }
        }
    }

    for (space, target_index) in batch.move_space {
        let Some(display) = displays
            .iter()
            .find(|d| d.spaces.iter().any(|s| s.id == space))
            .map(|d| d.id.clone())
        else {
            let mut fields = BTreeMap::new();
            fields.insert("space".into(), space.0.to_string());
            ctx.diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                "semantic moveSpace skipped: Space not in topology",
                fields,
                BTreeMap::new(),
            ));
            continue;
        };
        match ctx
            .writer
            .move_space_on_display(&display, space, target_index)
        {
            MoveSpaceOutcome::Moved { .. } | MoveSpaceOutcome::NoChange(_) => {}
            outcome => {
                report_lifecycle_error(ctx.diagnostics, "moveSpace", &display, outcome.as_str());
            }
        }
    }
}

fn report_lifecycle_error(
    diagnostics: &dyn slat_platform_api::legacy::DiagnosticsReporting,
    command: &str,
    display: &DisplayId,
    outcome: &str,
) {
    let mut fields = BTreeMap::new();
    fields.insert("command".into(), command.into());
    fields.insert("display".into(), display.0.clone());
    fields.insert("outcome".into(), outcome.into());
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        "semantic Space lifecycle effect failed",
        fields,
        BTreeMap::new(),
    ));
}
