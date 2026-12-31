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
mod level_dispatch;
mod overlay;
mod platform;
mod presentation;
mod presentation_host;
mod presentation_specs;
mod proxy;
mod skylight;
mod slot_grip;
mod snapshot_image;
mod snapshot_worker;
mod standin_controls;
mod standin_host;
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
mod tick;
#[cfg(test)]
mod tick_tests;
mod toast;
mod underlay;
mod window_snapshot;
mod window_space_worker;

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
pub use platform::MacosPlatform;
pub use presentation_host::MacosPresentation;
pub use presentation_specs::{
    BACKDROP_BACKGROUND_ALPHA, BACKDROP_FOCUSED_BACKGROUND_ALPHA, BACKDROP_FOCUSED_BORDER_ALPHA,
    BACKDROP_FOCUSED_BORDER_WIDTH, BACKDROP_FOCUSED_TRANSITION_DURATION_MS,
    BACKDROP_MAXIMIZED_BORDER_ALPHA, BACKDROP_MAXIMIZED_BORDER_WIDTH,
    BACKDROP_MAXIMIZED_GLOW_OPACITY, BACKDROP_MAXIMIZED_GLOW_RADIUS, BAND_VEIL_PLATEAU_TRANSITION,
    BackdropOverlayPaint, BackdropPaint, BackdropPresentationSpec, BackdropStateStyle,
    BackdropStyle, PresentationBlending, PresentationCollectionBehavior, PresentationMaterial,
    PresentationState, PresentationWindowLevel, STANDIN_FLIGHT_EASING_CONTROL_POINTS,
    STANDIN_SHEEN_STOP_COUNT, SWAP_BADGE, StandInControlsPresentationSpec, StandInPresentationSpec,
    StandInResidentChromeLayout, StandInResidentChromeSpec, StandInSheenStop, SwapBadgePaint,
    TOAST_APPEAR_DURATION_MS, TOAST_BACKGROUND_ALPHA, TOAST_CORNER_RADIUS, TOAST_DETAIL_FONT_SIZE,
    TOAST_EDGE_INSET, TOAST_FADE_DURATION_MS, TOAST_FONT_SIZE_RATIO, TOAST_ICON_BADGE_SIZE,
    TOAST_ICON_TEXT_GAP, TOAST_LINE_HEIGHT_RATIO, TOAST_MAX_STACK, TOAST_MAX_WIDTH,
    TOAST_MIN_FONT_SIZE, TOAST_MIN_WIDTH, TOAST_PADDING_X, TOAST_PADDING_Y, TOAST_SHADOW_COLOR,
    TOAST_SHADOW_OFFSET_Y, TOAST_SHADOW_OPACITY, TOAST_SHADOW_RADIUS, TOAST_SINGLE_LINE_HEIGHT,
    TOAST_SLIDE_DISTANCE_RATIO, TOAST_SLIDE_TRAVEL, TOAST_STACK_GAP, TOAST_STROKE_COLOR,
    TOAST_STROKE_WIDTH_OFF, TOAST_TITLE_FONT_SIZE, TOAST_TOP_INSET, TOAST_TWO_LINE_HEIGHT,
    TOAST_WIDTH_RATIO, ToastEasing, ToastPresentationSpec, ToastShadowSpec, ToastStrokeSpec,
    ToastWindowPresentationSpec, standin_resident_chrome_layout,
};
pub use standin_controls::geometry::StandInControlClusterLayout;
pub use standin_controls::layout::{
    standin_control_band, standin_control_cluster, standin_control_plateau_size,
};
pub use standin_host::{StandInHost, StandInHostPorts, StandInPresenterBridge};
pub use tick::MacosTickHub;

/// Build the implementation package's `Platform` seam with its stand-in
/// carrier attached (must run on the AppKit main thread). `tick` is the shared
/// hub the composition root also handed to the presentation/observation
/// objects, so `Platform::advance(now)` drives every implementation-owned
/// time state machine.
pub fn build_platform(
    tick: MacosTickHub,
    standin_host: std::rc::Rc<std::cell::RefCell<Box<dyn slat_platform_api::StandInHostPort>>>,
) -> Result<MacosPlatform, String> {
    let carrier = presentation::StandInProxyCarrier::with_host(standin_host);
    Ok(MacosPlatform::new()
        .with_tick_hub(tick)
        .with_proxy_carrier(Box::new(carrier)))
}
pub use snapshot_worker::ThreadedSnapshotWorker;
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

/// Route the hidden one-shot WindowServer worker before any AppKit or CLI startup.
pub fn run_window_space_worker_if_requested() -> Option<u8> {
    window_space_worker::run_if_requested().map(
        |code| {
            if code == ExitCode::SUCCESS { 0 } else { 1 }
        },
    )
}

/// Build the implementation package's presentation ports: the Underlay keeps
/// the resident bands and the Floating Overlay keeps the interactive members.
/// The level split stays inside the implementation package.
pub fn build_presenters(
    backdrop_presentation: crate::presentation_specs::BackdropPresentationSpec,
    interaction_presentation: slat_platform_api::legacy::InteractionPresentationSpec,
    underlay_diagnostics: Box<dyn slat_platform_api::legacy::DiagnosticsReporting>,
    interaction_diagnostics: Box<dyn slat_platform_api::legacy::DiagnosticsReporting>,
) -> Result<
    (
        Box<dyn slat_platform_api::legacy::BackdropPresenting>,
        Box<dyn slat_platform_api::legacy::InteractionPresenting>,
    ),
    String,
> {
    use std::cell::RefCell;
    use std::rc::Rc;
    let band = Rc::new(RefCell::new(SystemUnderlay::new_with_diagnostics(
        backdrop_presentation,
        underlay_diagnostics,
    )?));
    let interaction = Rc::new(RefCell::new(SystemInteraction::new_with_diagnostics(
        interaction_presentation,
        backdrop_presentation,
        interaction_diagnostics,
    )?));
    let interaction_port: Box<dyn slat_platform_api::legacy::InteractionPresenting> = Box::new(
        level_dispatch::SharedInteraction::new(Rc::clone(&band), Rc::clone(&interaction)),
    );
    let backdrop: Box<dyn slat_platform_api::legacy::BackdropPresenting> = Box::new(
        level_dispatch::LevelDispatchBackdrop::new(band, interaction, backdrop_presentation),
    );
    Ok((backdrop, interaction_port))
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
