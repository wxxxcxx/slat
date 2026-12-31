use slat_ipc::RPCMethod;
use std::time::Duration;

const MAIN_THREAD_RPC_TIMEOUT: Duration = Duration::from_secs(3);
const LONG_MAIN_THREAD_RPC_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) fn rpc_response_timeout(method: Option<RPCMethod>) -> Duration {
    match method {
        // Fullscreen stays on the normal main-thread budget; the explicit
        // arm documents the contract even though `_` also uses this timeout.
        Some(
            RPCMethod::Maximize
            | RPCMethod::EnterFullscreen
            | RPCMethod::ExitFullscreen
            | RPCMethod::ToggleFullscreen
            | RPCMethod::CloseWindow
            | RPCMethod::QuitApp,
        ) => MAIN_THREAD_RPC_TIMEOUT,
        Some(
            RPCMethod::Reconcile
            | RPCMethod::Rescue
            | RPCMethod::SwitchSpace
            | RPCMethod::MoveContainerToSpace
            | RPCMethod::CreateSpace
            | RPCMethod::DestroySpace
            | RPCMethod::MoveSpace
            | RPCMethod::MoveContainerToDisplay
            | RPCMethod::RulesUndo
            | RPCMethod::Quit,
        ) => LONG_MAIN_THREAD_RPC_TIMEOUT,
        _ => MAIN_THREAD_RPC_TIMEOUT,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RpcAdmission {
    Handle,
    Busy,
    GeometryBusy,
    Paused(slat_platform_api::legacy::PauseReason),
    Unknown,
}

fn rpc_blocked_while_paused(method: RPCMethod) -> bool {
    matches!(
        method,
        RPCMethod::Maximize
            | RPCMethod::Reconcile
            | RPCMethod::Focus
            | RPCMethod::Swap
            | RPCMethod::Layout
            | RPCMethod::MoveWindow
            | RPCMethod::FloatingMove
            | RPCMethod::ResizeWindow
            | RPCMethod::ToggleFloating
            | RPCMethod::SwitchSpace
            | RPCMethod::MoveContainerToSpace
            | RPCMethod::CreateSpace
            | RPCMethod::DestroySpace
            | RPCMethod::MoveSpace
            | RPCMethod::FocusDisplay
            | RPCMethod::MoveContainerToDisplay
            | RPCMethod::RulesUndo
    )
}

pub(crate) fn rpc_admission(
    method: Option<RPCMethod>,
    settling: bool,
    pause_reason: Option<slat_platform_api::legacy::PauseReason>,
) -> RpcAdmission {
    let Some(method) = method else {
        return RpcAdmission::Unknown;
    };
    if let Some(reason) = pause_reason
        && rpc_blocked_while_paused(method)
    {
        return RpcAdmission::Paused(reason);
    }
    if !settling
        || matches!(
            method,
            RPCMethod::Status
                | RPCMethod::Reconcile
                | RPCMethod::Rescue
                | RPCMethod::Dump
                | RPCMethod::RulesExplain
                | RPCMethod::EnterFullscreen
                | RPCMethod::ExitFullscreen
                | RPCMethod::ToggleFullscreen
                | RPCMethod::CloseWindow
                | RPCMethod::QuitApp
        )
    {
        return RpcAdmission::Handle;
    }
    if matches!(
        method,
        RPCMethod::MoveWindow | RPCMethod::FloatingMove | RPCMethod::ResizeWindow
    ) {
        return RpcAdmission::GeometryBusy;
    }
    RpcAdmission::Busy
}
