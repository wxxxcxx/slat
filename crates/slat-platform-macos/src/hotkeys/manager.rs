use super::system::{SystemLocalMonitor, SystemSessionTap};
use super::types::{
    ActionCallback, HotkeyRecoveryStatus, HotkeyStartReport, LocalMonitorBackend, SessionTapBackend,
};
use slat_platform_api::legacy::{KeyBinding, KeyBindingTable};
use std::rc::Rc;

/// Owns the session event tap and the local-monitor fallback.
///
/// The tap callback only performs an exact table lookup and asks the supplied
/// callback whether to consume the event. Business decisions stay in the daemon.
pub struct GlobalHotkeyManager {
    table: KeyBindingTable,
    on_action: ActionCallback,
    session_tap: Box<dyn SessionTapBackend>,
    local_monitor: Box<dyn LocalMonitorBackend>,
    started: bool,
    start_report: HotkeyStartReport,
}

impl GlobalHotkeyManager {
    pub fn new(
        bindings: impl IntoIterator<Item = slat_platform_api::legacy::KeyBinding>,
        on_action: impl Fn(KeyBinding) -> bool + 'static,
    ) -> Self {
        Self::with_backends(
            KeyBindingTable::new(bindings),
            Rc::new(on_action),
            Box::new(SystemSessionTap::default()),
            Box::new(SystemLocalMonitor::default()),
        )
    }

    pub(super) fn with_backends(
        table: KeyBindingTable,
        on_action: ActionCallback,
        session_tap: Box<dyn SessionTapBackend>,
        local_monitor: Box<dyn LocalMonitorBackend>,
    ) -> Self {
        Self {
            table,
            on_action,
            session_tap,
            local_monitor,
            started: false,
            start_report: HotkeyStartReport {
                tap_created: false,
                local_monitor_active: false,
                tap_error: None,
                local_monitor_error: None,
            },
        }
    }

    pub fn start(&mut self) -> HotkeyStartReport {
        if self.started {
            return self.start_report.clone();
        }
        self.started = true;

        let tap_result = self
            .session_tap
            .start(self.table.clone(), Rc::clone(&self.on_action));
        // The local monitor is installed on both successful and failed tap
        // creation, matching the Swift oracle. It is the fallback when this
        // process cannot own a session tap.
        let local_result = self
            .local_monitor
            .start(self.table.clone(), Rc::clone(&self.on_action));

        self.start_report = HotkeyStartReport {
            tap_created: tap_result.is_ok(),
            local_monitor_active: local_result.is_ok(),
            tap_error: tap_result.err(),
            local_monitor_error: local_result.err(),
        };
        self.start_report.clone()
    }

    pub fn stop(&mut self) {
        if !self.started {
            return;
        }
        self.session_tap.stop();
        self.local_monitor.stop();
        self.started = false;
    }

    pub fn table(&self) -> &KeyBindingTable {
        &self.table
    }

    pub fn recovery_status(&self) -> HotkeyRecoveryStatus {
        HotkeyRecoveryStatus {
            enabled: self.session_tap.is_enabled(),
            recovery_count: self.session_tap.recovery_count(),
        }
    }

    pub fn start_report(&self) -> HotkeyStartReport {
        self.start_report.clone()
    }

    /// Re-attempt session tap creation after a failed `start`.
    ///
    /// `start` runs once, when the daemon boots. A tap that could not be
    /// created then — most commonly because the process was not yet trusted
    /// for Accessibility — stays missing for the daemon's whole lifetime, and
    /// global hotkeys silently stop working: every chord reaches the
    /// foreground application unintercepted. When the missing grant arrives
    /// while the daemon is running (the user flips the Accessibility switch),
    /// this seam creates the tap without a restart. The already-active local
    /// monitor is left alone; a created tap is never restarted.
    pub fn ensure_session_tap(&mut self) -> HotkeyStartReport {
        if !self.started {
            return self.start();
        }
        if self.start_report.tap_created {
            return self.start_report.clone();
        }
        if self
            .session_tap
            .start(self.table.clone(), Rc::clone(&self.on_action))
            .is_ok()
        {
            self.start_report.tap_created = true;
            self.start_report.tap_error = None;
        }
        self.start_report.clone()
    }

    /// Verifiable recovery seam used by the real system probe. The callback
    /// uses the same recovery method when macOS reports timeout/user-input
    /// disabling events.
    pub fn recover_session_tap(&mut self) -> HotkeyRecoveryStatus {
        let _ = self.session_tap.recover_if_disabled();
        self.recovery_status()
    }

    #[doc(hidden)]
    pub fn disable_session_tap_for_probe(&mut self) {
        self.session_tap.disable_for_probe();
    }
}
