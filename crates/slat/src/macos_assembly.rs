//! Composition root: assemble the macOS implementation package for the daemon.

use slat_core::{BackdropConfig, KeyBinding};
use slat_daemon::{
    MainDispatch, ObservationSources, PlatformAssembly, StandInHostInit, UiPresenters,
};
use slat_platform_api::HotkeyStartReport;
use slat_platform_api::legacy::{
    DiagnosticsReporting, InteractionPresentationSpec, PointerEventObserving,
    StageManagerObserving, StandInPresenter, WindowObserving,
};
use slat_platform_macos::{
    ExitSignalSources, GlobalHotkeyManager, InstanceLock, SystemCapture, SystemDesktop,
    SystemEventSources, SystemPointerInput, SystemStageManagerObserver, SystemStandInPresenter,
    SystemWindowObserver, SystemWindowWriter,
};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[derive(Clone, Default)]
pub(crate) struct MacosAssembly {
    tick: slat_platform_macos::MacosTickHub,
}

impl PlatformAssembly for MacosAssembly {
    type Desktop = SystemDesktop;
    type Writer = SystemWindowWriter;
    type Capture = SystemCapture;
    type Hotkeys = GlobalHotkeyManager;
    type InstanceLock = InstanceLock;
    type ExitSignals = ExitSignalSources;

    fn acquire_instance_lock(&self, path: &Path) -> Result<Self::InstanceLock, String> {
        InstanceLock::acquire(path)
    }

    fn run_appkit_accessory<T: 'static>(
        &self,
        before_run: impl FnOnce(&Self) -> Result<T, String>,
    ) -> Result<(), String> {
        slat_platform_macos::run_appkit_accessory(|| before_run(self))
    }

    fn install_exit_signal_sources<H: Fn(i32) + Clone + Send + 'static>(
        &self,
        handler: H,
    ) -> Result<Self::ExitSignals, String> {
        slat_platform_macos::install_exit_signal_sources(handler)
    }

    fn main_dispatch(&self) -> Arc<dyn MainDispatch> {
        Arc::new(MacosMainDispatch)
    }

    fn observation_sources(
        &self,
        diagnostics: Box<dyn DiagnosticsReporting>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> ObservationSources {
        let mut observer = SystemWindowObserver::new();
        let events = SystemEventSources::new_with_tick(diagnostics, Some(&self.tick), Some(wake));
        let focus_change = events.focus_change_signal();
        observer.set_on_focus_change(Some(Box::new(move || focus_change.notify())));
        ObservationSources {
            window_observer: Box::new(observer),
            event_sources: Box::new(events),
        }
    }

    fn pointer_input(&self) -> Box<dyn PointerEventObserving> {
        Box::new(SystemPointerInput::new())
    }

    fn stage_manager_observer(&self) -> Box<dyn StageManagerObserving> {
        Box::new(SystemStageManagerObserver::new())
    }

    fn presenters(
        &self,
        backdrop: BackdropConfig,
        interaction: InteractionPresentationSpec,
        underlay_diagnostics: Box<dyn DiagnosticsReporting>,
        interaction_diagnostics: Box<dyn DiagnosticsReporting>,
    ) -> Result<UiPresenters, String> {
        let backdrop = slat_platform_macos::BackdropPresentationSpec::from_config(&backdrop);
        let (backdrop, interaction) = slat_platform_macos::build_presenters(
            backdrop,
            interaction,
            underlay_diagnostics,
            interaction_diagnostics,
        )?;
        let presentation = slat_platform_macos::MacosPresentation::new_with_tick(
            self.tick.clone(),
            backdrop,
            interaction,
        );
        Ok(UiPresenters {
            presentation: Box::new(presentation),
        })
    }

    fn platform(
        &self,
        standin_host: std::rc::Rc<std::cell::RefCell<Box<dyn slat_platform_api::StandInHostPort>>>,
    ) -> Result<Box<dyn slat_platform_api::Platform>, String> {
        let platform = slat_platform_macos::build_platform(self.tick.clone(), standin_host)?;
        Ok(Box::new(platform))
    }

    fn standin_presenter(
        &self,
        corner_radius: f64,
        fade_out_duration_ms: u32,
        controls_enabled: bool,
    ) -> Result<Box<dyn StandInPresenter>, String> {
        let presentation = slat_platform_macos::StandInPresentationSpec {
            corner_radius,
            fade_duration_ms: fade_out_duration_ms,
            ..slat_platform_macos::StandInPresentationSpec::default()
        };
        let controls = slat_platform_macos::StandInControlsPresentationSpec {
            enabled: controls_enabled,
            ..slat_platform_macos::StandInControlsPresentationSpec::default()
        };
        let presenter = SystemStandInPresenter::new(
            SystemDesktop::new(),
            presentation,
            controls,
            slat_platform_macos::StandInResidentChromeSpec::default(),
        )?;
        Ok(Box::new(presenter))
    }

    fn snapshot_worker(
        &self,
        refresh_interval_ms: i64,
        desktop: Self::Desktop,
        capture: Self::Capture,
        diagnostics: std::sync::Arc<dyn DiagnosticsReporting + Send + Sync>,
        wake: std::sync::Arc<dyn slat_platform_api::SnapshotWake>,
    ) -> Box<dyn slat_platform_api::SnapshotRuntime> {
        Box::new(
            slat_platform_macos::ThreadedSnapshotWorker::new(
                refresh_interval_ms,
                desktop,
                capture,
                diagnostics,
            )
            .with_wake(wake),
        )
    }

    fn standin_host(
        &self,
        init: StandInHostInit,
    ) -> std::rc::Rc<std::cell::RefCell<Box<dyn slat_platform_api::StandInHostPort>>> {
        let host = slat_platform_macos::StandInHost::new(
            slat_platform_macos::StandInHostPorts {
                presenter: init.presenter,
                snapshots: init.snapshots,
                writer: init.writer,
                window_reading: init.window_reading,
                display_reading: init.display_reading,
                diagnostics: init.diagnostics,
            },
            init.standin_fade_out_duration_ms,
        );
        std::rc::Rc::new(std::cell::RefCell::new(
            Box::new(host) as Box<dyn slat_platform_api::StandInHostPort>
        ))
    }

    fn desktop(
        &self,
        diagnostics: Option<Arc<dyn DiagnosticsReporting + Send + Sync>>,
        switch_interrupt: Option<Arc<AtomicBool>>,
    ) -> Self::Desktop {
        let mut desktop = match diagnostics {
            Some(diagnostics) => SystemDesktop::with_diagnostics(diagnostics),
            None => SystemDesktop::new(),
        };
        desktop.set_switch_interrupt(switch_interrupt);
        desktop
    }

    fn writer(&self) -> Self::Writer {
        SystemWindowWriter::new()
    }

    fn capture(&self) -> Self::Capture {
        SystemCapture::new()
    }

    fn hotkeys(
        &self,
        bindings: Vec<KeyBinding>,
        on_action: Box<dyn Fn(KeyBinding) -> bool + 'static>,
    ) -> Self::Hotkeys {
        GlobalHotkeyManager::new(bindings, on_action)
    }

    fn start_hotkeys(&self, hotkeys: &mut Self::Hotkeys) -> HotkeyStartReport {
        hotkeys.start()
    }

    fn stop_hotkeys(&self, hotkeys: &mut Self::Hotkeys) {
        hotkeys.stop();
    }

    fn hotkey_start_report(&self, hotkeys: &Self::Hotkeys) -> HotkeyStartReport {
        hotkeys.start_report()
    }

    fn ensure_hotkey_session_tap(&self, hotkeys: &mut Self::Hotkeys) -> HotkeyStartReport {
        hotkeys.ensure_session_tap()
    }
}

struct MacosMainDispatch;

impl MainDispatch for MacosMainDispatch {
    fn dispatch_async(&self, work: Box<dyn FnOnce() + Send + 'static>) {
        slat_platform_macos::dispatch_async_to_main(work);
    }

    fn dispatch_after(&self, delay: Duration, work: Box<dyn FnOnce() + Send + 'static>) {
        slat_platform_macos::dispatch_after_to_main(delay, work);
    }
}
