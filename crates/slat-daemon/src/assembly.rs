//! Composition-root seam: `crates/slat` assembles the platform implementation
//! package and injects it here, so the daemon never names macOS types.

use slat_platform_api::legacy::{
    BackdropPresentationSpec, Capture, DiagnosticsReporting, DisplayAndSpaceReading,
    InteractionPresentationSpec, KeyBinding, PointerEventObserving, PointerReading, PointerWriting,
    SpaceSwitching, StageManagerObserving, StandInControlsPresentationSpec,
    StandInPresentationSpec, StandInPresenter, StandInResidentChromeSpec, SystemEventObserving,
    WindowObserving, WindowReading, WindowSpaceMoving, WindowWriting,
};
use slat_platform_api::{HotkeyStartReport, SnapshotRuntime, SnapshotWake, StandInHostPort};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Push-style observation sources wired together at the composition root.
pub struct ObservationSources {
    pub window_observer: Box<dyn WindowObserving>,
    pub event_sources: Box<dyn SystemEventObserving>,
}

/// Ports and configuration supplied to the implementation package's
/// stand-in host factory.
pub struct StandInHostInit {
    pub presenter: Box<dyn StandInPresenter>,
    pub snapshots: Box<dyn SnapshotRuntime>,
    pub writer: Box<dyn WindowWriting>,
    pub window_reading: Box<dyn WindowReading>,
    pub display_reading: Box<dyn DisplayAndSpaceReading>,
    pub diagnostics: Box<dyn DiagnosticsReporting>,
    pub standin_fade_out_duration_ms: u32,
}

/// The implementation package's declaration presentation seam built at the
/// composition root (`MacosPresentation` in production).
pub struct UiPresenters {
    pub presentation: Box<dyn slat_platform_api::Presentation>,
}

/// Main-queue dispatch used by the single tick scheduler and its wake signal.
pub trait MainDispatch: Send + Sync {
    fn dispatch_async(&self, work: Box<dyn FnOnce() + Send + 'static>);
    fn dispatch_after(&self, delay: Duration, work: Box<dyn FnOnce() + Send + 'static>);
}

/// Everything the daemon needs from the platform implementation package.
///
/// `crates/slat` implements this trait over `slat-platform-macos`; the daemon
/// itself only depends on the trait and the capability ports.
pub trait PlatformAssembly: Clone + 'static {
    type Desktop: WindowReading
        + DisplayAndSpaceReading
        + PointerReading
        + PointerWriting
        + SpaceSwitching
        + WindowSpaceMoving
        + Clone
        + Send
        + Sync
        + 'static;
    type Writer: WindowWriting + Clone + Send + Sync + 'static;
    type Capture: Capture + Clone + Send + 'static;
    type Hotkeys: 'static;
    type InstanceLock: 'static;
    type ExitSignals: 'static;

    fn acquire_instance_lock(&self, path: &Path) -> Result<Self::InstanceLock, String>;
    fn run_appkit_accessory<T: 'static>(
        &self,
        before_run: impl FnOnce(&Self) -> Result<T, String>,
    ) -> Result<(), String>;
    fn install_exit_signal_sources<H: Fn(i32) + Clone + Send + 'static>(
        &self,
        handler: H,
    ) -> Result<Self::ExitSignals, String>;
    fn main_dispatch(&self) -> Arc<dyn MainDispatch>;
    /// `wake` wakes the single tick scheduler when a worker-thread event (such
    /// as a debounced focus notification) needs the next tick immediately.
    fn observation_sources(
        &self,
        diagnostics: Box<dyn DiagnosticsReporting>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> ObservationSources;
    fn pointer_input(&self) -> Box<dyn PointerEventObserving>;
    fn stage_manager_observer(&self) -> Box<dyn StageManagerObserving>;
    fn presenters(
        &self,
        backdrop: BackdropPresentationSpec,
        interaction: InteractionPresentationSpec,
        underlay_diagnostics: Box<dyn DiagnosticsReporting>,
        interaction_diagnostics: Box<dyn DiagnosticsReporting>,
    ) -> Result<UiPresenters, String>;
    /// Build the implementation package's live `Platform` primitive seam
    /// (`MacosPlatform` in production). Must run on the AppKit main thread.
    fn platform(
        &self,
        standin_host: Rc<RefCell<Box<dyn StandInHostPort>>>,
    ) -> Result<Box<dyn slat_platform_api::Platform>, String>;
    /// Build the implementation package's stand-in host over daemon-supplied
    /// runtime ports.
    fn standin_host(&self, init: StandInHostInit) -> Rc<RefCell<Box<dyn StandInHostPort>>>;
    fn snapshot_worker(
        &self,
        refresh_interval_ms: i64,
        desktop: Self::Desktop,
        capture: Self::Capture,
        diagnostics: Arc<dyn DiagnosticsReporting + Send + Sync>,
        wake: Arc<dyn SnapshotWake>,
    ) -> Box<dyn SnapshotRuntime>;
    fn standin_presenter(
        &self,
        presentation: StandInPresentationSpec,
        controls: StandInControlsPresentationSpec,
        chrome: StandInResidentChromeSpec,
    ) -> Result<Box<dyn StandInPresenter>, String>;
    fn desktop(
        &self,
        diagnostics: Option<Arc<dyn DiagnosticsReporting + Send + Sync>>,
        switch_interrupt: Option<Arc<AtomicBool>>,
    ) -> Self::Desktop;
    fn writer(&self) -> Self::Writer;
    fn capture(&self) -> Self::Capture;
    fn hotkeys(
        &self,
        bindings: Vec<KeyBinding>,
        on_action: Box<dyn Fn(KeyBinding) -> bool + 'static>,
    ) -> Self::Hotkeys;
    fn start_hotkeys(&self, hotkeys: &mut Self::Hotkeys) -> HotkeyStartReport;
    fn stop_hotkeys(&self, hotkeys: &mut Self::Hotkeys);
    fn hotkey_start_report(&self, hotkeys: &Self::Hotkeys) -> HotkeyStartReport;
    fn ensure_hotkey_session_tap(&self, hotkeys: &mut Self::Hotkeys) -> HotkeyStartReport;
}
