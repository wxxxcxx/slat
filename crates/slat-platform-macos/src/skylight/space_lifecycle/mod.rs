//! Mission Control and SkyLight Space lifecycle primitives.
//!
//! Every mutation is confirmed by `SLSCopyManagedDisplaySpaces` readback; a
//! missing symbol or unreachable Accessibility tree is `Unsupported`, and a
//! readback that never confirms is `Failed`.

mod api;
mod mission_control;
mod readback;
#[cfg(test)]
mod tests;

use super::readback_wait::{ReadbackWait, WaitOutcome};
use crate::accessibility;
use slat_platform_api::legacy::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, MoveSpaceOutcome, SpaceId, WindowWriteError,
};
use std::time::{Duration, Instant};

const READBACK_DEADLINE: Duration = Duration::from_secs(3);
const READBACK_POLL: Duration = Duration::from_millis(50);

/// Sends `com.apple.expose.awake` again when dropped, so Mission Control is
/// closed even when an intermediate step returns early with an error.
pub(super) struct NotifyGuard {
    close: Box<dyn FnMut()>,
}

impl NotifyGuard {
    pub(super) fn new(close: impl FnMut() + 'static) -> Self {
        Self {
            close: Box::new(close),
        }
    }
}

impl Drop for NotifyGuard {
    fn drop(&mut self) {
        (self.close)();
    }
}

#[derive(Clone, Copy)]
enum StepFailure {
    Unsupported,
    Failed,
}

fn open_mission_control() -> Result<NotifyGuard, api::ApiError> {
    api::send_awake()?;
    Ok(NotifyGuard::new(|| {
        let _ = api::send_awake();
    }))
}

fn move_from_api_error(error: api::ApiError) -> MoveSpaceOutcome {
    match error {
        api::ApiError::Unsupported => MoveSpaceOutcome::Unsupported,
        api::ApiError::Failed => MoveSpaceOutcome::Failed,
    }
}

fn ax_failure(error: slat_platform_api::legacy::ReadError) -> StepFailure {
    match error {
        slat_platform_api::legacy::ReadError::AccessibilityDenied => StepFailure::Unsupported,
        _ => StepFailure::Failed,
    }
}

fn action_failure(error: WindowWriteError) -> StepFailure {
    match error {
        WindowWriteError::AccessibilityDenied => StepFailure::Unsupported,
        _ => StepFailure::Failed,
    }
}

fn enter_mission_control() -> Result<
    (
        NotifyGuard,
        objc2_core_foundation::CFRetained<objc2_application_services::AXUIElement>,
    ),
    StepFailure,
> {
    if !accessibility::accessibility_granted() {
        return Err(StepFailure::Unsupported);
    }
    let pid = mission_control::window_manager_pid().ok_or(StepFailure::Unsupported)?;
    let guard = open_mission_control().map_err(|error| match error {
        api::ApiError::Unsupported => StepFailure::Unsupported,
        api::ApiError::Failed => StepFailure::Failed,
    })?;
    let root = mission_control::root_element(pid);
    Ok((guard, root))
}

fn wait_for<T>(read: impl FnMut() -> Option<T>) -> Option<T> {
    let mut wait = ReadbackWait::new(Instant::now(), READBACK_DEADLINE, read);
    loop {
        match wait.poll(Instant::now()) {
            WaitOutcome::Ready(value) => return Some(value),
            WaitOutcome::TimedOut => return None,
            WaitOutcome::Pending => super::dispatch::pump_run_loop_for(READBACK_POLL),
        }
    }
}

pub(crate) fn create_space_on_display(display_id: &DisplayId) -> CreateSpaceOutcome {
    let Some(before) = readback::display_spaces(display_id) else {
        return CreateSpaceOutcome::Failed;
    };
    let (guard, root) = match enter_mission_control() {
        Ok(started) => started,
        Err(StepFailure::Unsupported) => return CreateSpaceOutcome::Unsupported,
        Err(StepFailure::Failed) => return CreateSpaceOutcome::Failed,
    };
    let button = match mission_control::find_element(&root, "AXButton", "mc.spaces.add") {
        Ok(Some(button)) => button,
        Ok(None) => return CreateSpaceOutcome::Unsupported,
        Err(error) => return create_from_step(ax_failure(error)),
    };
    if !mission_control::supports_action(&button, "AXPress") {
        return CreateSpaceOutcome::Unsupported;
    }
    if let Err(error) = accessibility::perform_action(&button, "AXPress") {
        return create_from_step(action_failure(error));
    }
    let created = wait_for(|| {
        let after = readback::display_spaces(display_id)?;
        readback::new_space_id(&before, &after)
    });
    drop(guard);
    match created {
        Some(space_id) => CreateSpaceOutcome::Created(space_id),
        None => CreateSpaceOutcome::Failed,
    }
}

fn create_from_step(failure: StepFailure) -> CreateSpaceOutcome {
    match failure {
        StepFailure::Unsupported => CreateSpaceOutcome::Unsupported,
        StepFailure::Failed => CreateSpaceOutcome::Failed,
    }
}

pub(crate) fn destroy_space_on_display(
    display_id: &DisplayId,
    space_id: SpaceId,
    space_index: usize,
) -> DestroySpaceOutcome {
    let Some(before) = readback::display_spaces(display_id) else {
        return DestroySpaceOutcome::Failed;
    };
    if !before.contains(&space_id) {
        return DestroySpaceOutcome::NotFound;
    }
    let (guard, root) = match enter_mission_control() {
        Ok(started) => started,
        Err(StepFailure::Unsupported) => return DestroySpaceOutcome::Unsupported,
        Err(StepFailure::Failed) => return DestroySpaceOutcome::Failed,
    };
    let list = match mission_control::find_element(&root, "AXList", "mc.spaces.list") {
        Ok(Some(list)) => list,
        Ok(None) => return DestroySpaceOutcome::Unsupported,
        Err(error) => return destroy_from_step(ax_failure(error)),
    };
    let buttons = match mission_control::list_buttons(&list) {
        Ok(buttons) => buttons,
        Err(error) => return destroy_from_step(ax_failure(error)),
    };
    let Some(button) = buttons.get(space_index) else {
        return DestroySpaceOutcome::Unsupported;
    };
    if !mission_control::supports_action(button, "AXRemoveDesktop") {
        return DestroySpaceOutcome::Unsupported;
    }
    if let Err(error) = accessibility::perform_action(button, "AXRemoveDesktop") {
        return destroy_from_step(action_failure(error));
    }
    let destroyed = wait_for(|| {
        let after = readback::display_spaces(display_id)?;
        readback::destroy_landed(&after, space_id).then_some(())
    });
    drop(guard);
    match destroyed {
        Some(()) => DestroySpaceOutcome::Destroyed(space_id),
        None => DestroySpaceOutcome::Failed,
    }
}

fn destroy_from_step(failure: StepFailure) -> DestroySpaceOutcome {
    match failure {
        StepFailure::Unsupported => DestroySpaceOutcome::Unsupported,
        StepFailure::Failed => DestroySpaceOutcome::Failed,
    }
}

pub(crate) fn move_space_on_display(
    display_id: &DisplayId,
    space_id: SpaceId,
    target_index: usize,
) -> MoveSpaceOutcome {
    if let Err(error) = api::move_space(display_id, space_id, target_index) {
        return move_from_api_error(error);
    }
    let moved = wait_for(|| {
        let after = readback::display_spaces(display_id)?;
        readback::move_landed(&after, space_id, target_index).then_some(())
    });
    match moved {
        Some(()) => MoveSpaceOutcome::Moved {
            space_id,
            index: target_index + 1,
        },
        None => MoveSpaceOutcome::Failed,
    }
}
