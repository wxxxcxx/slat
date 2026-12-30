#![cfg_attr(test, allow(clippy::unwrap_used, clippy::panic))]
// Apple adapter layer: the remaining `expect` calls assert AppKit/CoreFoundation
// contracts that cannot be threaded through the capability ports without a
// dedicated refactor ticket (main-thread marker, CFRunLoop presence on worker
// threads, non-null boxed contexts, symbols already checked above, fixed
// dispatch delays). Everything else in this crate keeps the strict tiers.
#![allow(clippy::expect_used)]
//! Apple platform adapters implementing Slat domain capability ports.

mod accessibility;
mod appkit;
mod cg;
mod hotkeys;
mod identity_bridge;
mod input_shape;
mod interaction_input;
mod layers;
mod learned_constraints;
mod overlay;
mod presentation;
mod proxy;
mod skylight;
mod slot_grip;
mod snapshot_image;
mod standin_controls;
mod system_capture;
mod system_desktop;
mod system_event_sources;
mod system_focus_source;
mod system_handover_events;
mod system_interaction;
mod system_observation;
mod system_stage_manager;
mod system_standin;
mod system_window_writer;
mod toast;
mod underlay;
mod window_snapshot;
mod window_space_worker;
mod write_settlement;

use dispatch2::{DispatchQueue, DispatchTime};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

pub use appkit::{ExitSignalSources, install_exit_signal_sources};
pub use hotkeys::{GlobalHotkeyManager, HotkeyRecoveryStatus, HotkeyStartReport, ModifierSnapshot};
pub use layers::{
    ExpectedMembers, LayerFacts, LayerRule, LayerViolation, SpaceLayerFacts, layer_violations,
};
pub use overlay::OverlaySplitDividerFacts;
pub use overlay::{OverlayLayerFacts, OverlayPanelFacts, OverlaySlotHandleFacts};
pub use system_capture::SystemCapture;
pub use system_desktop::SystemDesktop;
pub use system_event_sources::{SystemEventSources, SystemPointerInput};
pub use system_focus_source::FocusChangeSignal;
pub use system_interaction::{InteractionWindowAttributes, SystemInteraction};
pub use system_observation::SystemWindowObserver;
pub use system_stage_manager::SystemStageManagerObserver;
pub use system_standin::{
    StandInBadgeAttributes, StandInBandAttributes, StandInWindowAttributes, SystemStandInPresenter,
};
pub use system_window_writer::SystemWindowWriter;
pub use toast::ToastWindowFacts;
pub use underlay::{SystemUnderlay, UnderlayLayerFacts, UnderlayPanelAttributes};
pub use write_settlement::{
    DEFAULT_MAX_SETTLE_ROUNDS, PendingWrite, WriteOutcome, WriteSettlement,
    WriteSettlementConfirmer,
};

/// Route the hidden one-shot WindowServer worker before any AppKit or CLI startup.
pub fn run_window_space_worker_if_requested() -> Option<u8> {
    window_space_worker::run_if_requested().map(
        |code| {
            if code == ExitCode::SUCCESS { 0 } else { 1 }
        },
    )
}

/// Cross-process daemon ownership lock. Closing the file descriptor releases
/// the lock, including after SIGKILL, so a crash cannot permanently prevent the
/// next launch.
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    pub fn acquire(path: &Path) -> Result<Self, String> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .map_err(|error| format!("open instance lock {}: {error}", path.display()))?;

        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(format!(
                "instance lock busy at {}: {}",
                path.display(),
                std::io::Error::last_os_error()
            ));
        }

        Ok(Self { _file: file })
    }
}

/// Schedule a value-only task on the AppKit main queue.
pub fn dispatch_async_to_main(work: impl FnOnce() + Send + 'static) {
    DispatchQueue::main().exec_async(work);
}

/// Schedule a follow-up on the AppKit main queue after a short drain interval.
pub fn dispatch_after_to_main(delay: Duration, work: impl FnOnce() + Send + 'static) {
    let deadline = DispatchTime::try_from(delay).expect("dispatch delay fits in DispatchTime");
    DispatchQueue::main()
        .after(deadline, work)
        .expect("main queue accepts dispatch time");
}

/// Configure the process as an AppKit accessory, run the listener setup callback,
/// then enter the AppKit main loop on the calling main thread.
pub fn run_appkit_accessory<T: 'static>(
    before_run: impl FnOnce() -> Result<T, String>,
) -> Result<(), String> {
    let marker = MainThreadMarker::new().ok_or("Rust daemon must start on the main thread")?;
    let application = NSApplication::sharedApplication(marker);
    if !application.setActivationPolicy(NSApplicationActivationPolicy::Accessory) {
        return Err("AppKit rejected the accessory activation policy".into());
    }
    application.finishLaunching();
    let _keep_alive = before_run()?;
    application.run();
    Ok(())
}
