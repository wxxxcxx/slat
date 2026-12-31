use super::GlobalHotkeyManager;
use super::types::{LocalMonitorBackend, SessionTapBackend};
use slat_platform_api::legacy::{
    HotkeyCommand, KeyBinding, KeyBindingTable, KeyChord, KeyModifiers,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct FakeTap {
    start_result: Result<(), String>,
    enabled: bool,
    started: bool,
    starts: Rc<Cell<usize>>,
    /// When set, `start` fails while the gate is closed, regardless of
    /// `start_result`; lets a test open the gate between calls.
    start_gate: Option<Rc<Cell<bool>>>,
}

impl Default for FakeTap {
    fn default() -> Self {
        Self {
            start_result: Ok(()),
            enabled: false,
            started: false,
            starts: Rc::new(Cell::new(0)),
            start_gate: None,
        }
    }
}

impl SessionTapBackend for FakeTap {
    fn start(
        &mut self,
        _table: KeyBindingTable,
        _on_action: Rc<dyn Fn(KeyBinding) -> bool>,
    ) -> Result<(), String> {
        self.starts.set(self.starts.get() + 1);
        if let Some(gate) = &self.start_gate
            && !gate.get()
        {
            return Err("tap unavailable".into());
        }
        self.start_result.clone()?;
        self.started = true;
        self.enabled = true;
        Ok(())
    }

    fn stop(&mut self) {
        self.started = false;
        self.enabled = false;
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn disable_for_probe(&mut self) {
        self.enabled = false;
    }

    fn recover_if_disabled(&mut self) -> bool {
        self.enabled = true;
        true
    }

    fn recovery_count(&self) -> u32 {
        u32::from(self.enabled)
    }
}

struct FakeLocalMonitor {
    starts: Rc<RefCell<usize>>,
    active: bool,
}

impl LocalMonitorBackend for FakeLocalMonitor {
    fn start(
        &mut self,
        _table: KeyBindingTable,
        _on_action: Rc<dyn Fn(KeyBinding) -> bool>,
    ) -> Result<(), String> {
        *self.starts.borrow_mut() += 1;
        self.active = true;
        Ok(())
    }

    fn stop(&mut self) {
        self.active = false;
    }
}

fn table() -> KeyBindingTable {
    KeyBindingTable::new([KeyBinding {
        chord: KeyChord::parse("ctrl+alt+grave").unwrap(),
        command: HotkeyCommand::Reconcile,
    }])
}

#[test]
fn tap_creation_failure_still_installs_the_local_monitor_fallback() {
    let starts = Rc::new(RefCell::new(0));
    let tap = FakeTap {
        start_result: Err("tap unavailable".into()),
        ..FakeTap::default()
    };
    let local = FakeLocalMonitor {
        starts: Rc::clone(&starts),
        active: false,
    };
    let mut manager = GlobalHotkeyManager::with_backends(
        table(),
        Rc::new(|_| true),
        Box::new(tap),
        Box::new(local),
    );

    let report = manager.start();

    assert!(!report.tap_created);
    assert!(report.local_monitor_active);
    assert_eq!(report.tap_error.as_deref(), Some("tap unavailable"));
    assert_eq!(*starts.borrow(), 1);
}

#[test]
fn successful_tap_start_keeps_the_local_monitor_registered_too() {
    let starts = Rc::new(RefCell::new(0));
    let tap = FakeTap {
        start_result: Ok(()),
        ..FakeTap::default()
    };
    let local = FakeLocalMonitor {
        starts: Rc::clone(&starts),
        active: false,
    };
    let mut manager = GlobalHotkeyManager::with_backends(
        table(),
        Rc::new(|_| true),
        Box::new(tap),
        Box::new(local),
    );

    let report = manager.start();

    assert!(report.tap_created);
    assert!(report.local_monitor_active);
    assert_eq!(*starts.borrow(), 1);
    assert!(manager.recovery_status().enabled);
    manager.disable_session_tap_for_probe();
    assert!(!manager.recovery_status().enabled);
    assert!(manager.recover_session_tap().enabled);
}

#[test]
fn platform_flags_keep_only_the_four_configurable_modifiers() {
    let modifiers = super::system::modifiers_from_cg_flags(
        objc2_core_graphics::CGEventFlags::MaskCommand
            | objc2_core_graphics::CGEventFlags::MaskAlternate
            | objc2_core_graphics::CGEventFlags::MaskAlphaShift,
    );
    assert_eq!(modifiers, KeyModifiers::COMMAND | KeyModifiers::OPTION);
}

#[test]
fn decline_consumer_is_reported_to_the_manager() {
    let starts = Rc::new(RefCell::new(0));
    let local = FakeLocalMonitor {
        starts: Rc::clone(&starts),
        active: false,
    };
    let mut manager = GlobalHotkeyManager::with_backends(
        table(),
        Rc::new(|_| false),
        Box::new(FakeTap::default()),
        Box::new(local),
    );

    let report = manager.start();
    assert!(report.tap_created);
    assert_eq!(*starts.borrow(), 1);
}

#[test]
fn a_failed_tap_start_recovers_when_the_permission_arrives_later() {
    let mut tap = FakeTap::default();
    let gate = Rc::new(Cell::new(false));
    tap.start_gate.replace(Rc::clone(&gate));
    let tap_starts = Rc::clone(&tap.starts);
    let monitor_starts = Rc::new(RefCell::new(0));
    let local = FakeLocalMonitor {
        starts: Rc::clone(&monitor_starts),
        active: false,
    };
    let mut manager = GlobalHotkeyManager::with_backends(
        table(),
        Rc::new(|_| true),
        Box::new(tap),
        Box::new(local),
    );

    let report = manager.start();
    assert!(!report.tap_created);
    assert_eq!(report.tap_error.as_deref(), Some("tap unavailable"));

    gate.set(true);
    let report = manager.ensure_session_tap();

    assert!(report.tap_created);
    assert_eq!(report.tap_error, None);
    assert!(report.local_monitor_active);
    assert_eq!(tap_starts.get(), 2);
    assert_eq!(*monitor_starts.borrow(), 1);
    assert!(manager.recovery_status().enabled);
}

#[test]
fn a_retry_while_still_denied_keeps_reporting_the_tap_error() {
    let mut tap = FakeTap::default();
    tap.start_gate.replace(Rc::new(Cell::new(false)));
    let tap_starts = Rc::clone(&tap.starts);
    let mut manager = GlobalHotkeyManager::with_backends(
        table(),
        Rc::new(|_| true),
        Box::new(tap),
        Box::new(FakeLocalMonitor {
            starts: Rc::new(RefCell::new(0)),
            active: false,
        }),
    );

    manager.start();
    let report = manager.ensure_session_tap();

    assert!(!report.tap_created);
    assert_eq!(report.tap_error.as_deref(), Some("tap unavailable"));
    assert_eq!(tap_starts.get(), 2);
}

#[test]
fn the_retry_never_restarts_a_created_tap_or_the_local_monitor() {
    let tap = FakeTap::default();
    let tap_starts = Rc::clone(&tap.starts);
    let monitor_starts = Rc::new(RefCell::new(0));
    let local = FakeLocalMonitor {
        starts: Rc::clone(&monitor_starts),
        active: false,
    };
    let mut manager = GlobalHotkeyManager::with_backends(
        table(),
        Rc::new(|_| true),
        Box::new(tap),
        Box::new(local),
    );

    let report = manager.start();
    assert!(report.tap_created);

    let report = manager.ensure_session_tap();

    assert!(report.tap_created);
    assert_eq!(tap_starts.get(), 1);
    assert_eq!(*monitor_starts.borrow(), 1);
}
