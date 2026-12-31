mod backend;
mod macho;
mod supervisor;

use backend::{PrepareFailure, prepare_dispatch};
use slat_platform_api::legacy::{SpaceId, WindowId, WindowSpaceMoveOutcome};
use slat_window_space_worker_protocol::{
    MAX_PROTOCOL_BYTES, WORKER_ARGUMENT, WorkerEvent, WorkerReply, WorkerRequest,
};
use std::io::{Read, Write};
use std::process::{Command, ExitCode};
use std::time::Duration;

const WORKER_TIMEOUT: Duration = Duration::from_secs(3);

pub(crate) fn move_windows_to_space(
    window_ids: &[WindowId],
    space: SpaceId,
) -> WindowSpaceMoveOutcome {
    let Ok(request) = WorkerRequest::new(space.0, window_ids.iter().map(|id| id.0).collect())
        .and_then(|request| request.encode())
    else {
        return WindowSpaceMoveOutcome::Failed;
    };
    let Ok(executable) = std::env::current_exe() else {
        return WindowSpaceMoveOutcome::Failed;
    };
    let mut command = Command::new(executable);
    command.arg(WORKER_ARGUMENT);
    supervisor::supervise_command(&mut command, &request, WORKER_TIMEOUT)
}

pub(super) fn run_if_requested() -> Option<ExitCode> {
    let mut arguments = std::env::args_os();
    let _executable = arguments.next();
    if arguments.next().as_deref() != Some(std::ffi::OsStr::new(WORKER_ARGUMENT)) {
        return None;
    }
    if arguments.next().is_some() {
        return Some(ExitCode::FAILURE);
    }
    Some(run_worker())
}

fn run_worker() -> ExitCode {
    let mut input = Vec::new();
    let read_result = std::io::stdin()
        .take((MAX_PROTOCOL_BYTES + 1) as u64)
        .read_to_end(&mut input);
    if read_result.is_err() || input.len() > MAX_PROTOCOL_BYTES {
        let _ = emit_event(WorkerEvent::Failed {
            reason: Some("worker request exceeds protocol limit".into()),
        });
        return ExitCode::FAILURE;
    }
    let request = match WorkerRequest::decode(&input) {
        Ok(request) => request,
        Err(reason) => {
            let _ = emit_event(WorkerEvent::Failed {
                reason: Some(reason),
            });
            return ExitCode::FAILURE;
        }
    };

    let dispatch = match prepare_dispatch(&request) {
        Ok(dispatch) => dispatch,
        Err(PrepareFailure::Unsupported(reason)) => {
            let _ = emit_event(WorkerEvent::Unsupported {
                reason: Some(reason),
            });
            return ExitCode::SUCCESS;
        }
        Err(PrepareFailure::Failed(reason)) => {
            let _ = emit_event(WorkerEvent::Failed {
                reason: Some(reason),
            });
            return ExitCode::FAILURE;
        }
    };
    if emit_event(WorkerEvent::Started).is_err() {
        return ExitCode::FAILURE;
    }
    let linger = dispatch.dispatch();
    if emit_event(WorkerEvent::Dispatched).is_err() {
        return ExitCode::FAILURE;
    }
    linger.linger();
    ExitCode::SUCCESS
}

fn emit_event(event: WorkerEvent) -> std::io::Result<()> {
    let frame = WorkerReply::new(event)
        .encode()
        .map_err(std::io::Error::other)?;
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(&frame)?;
    stdout.flush()
}
