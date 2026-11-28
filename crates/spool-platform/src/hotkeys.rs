//! Session-wide global hotkeys backed by a consuming `CGEventTap`.

use block2::RcBlock;
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags};
use objc2_core_foundation::{CFMachPort, CFRetained, CFRunLoop, kCFRunLoopCommonModes};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType,
};
use spool_domain::{KeyBinding, KeyBindingTable, KeyModifiers};
use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;

/// Returns whether the matched event was consumed. `false` leaves the original
/// event untouched for the foreground application.
type ActionCallback = Rc<dyn Fn(KeyBinding) -> bool>;

/// What happened when the daemon requested global-hotkey registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyStartReport {
    pub tap_created: bool,
    pub local_monitor_active: bool,
    pub tap_error: Option<String>,
    pub local_monitor_error: Option<String>,
}

/// Observable recovery state for the real CGEventTap probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeyRecoveryStatus {
    pub enabled: bool,
    pub recovery_count: u32,
}

/// Platform-neutral modifier flags captured by the real hotkey probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModifierSnapshot(pub u8);

impl ModifierSnapshot {
    pub const COMMAND: u8 = 1 << 0;
    pub const OPTION: u8 = 1 << 1;
    pub const CONTROL: u8 = 1 << 2;
    pub const SHIFT: u8 = 1 << 3;

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn from_key_modifiers(modifiers: KeyModifiers) -> Self {
        let mut bits = 0;
        if modifiers.contains(KeyModifiers::COMMAND) {
            bits |= Self::COMMAND;
        }
        if modifiers.contains(KeyModifiers::OPTION) {
            bits |= Self::OPTION;
        }
        if modifiers.contains(KeyModifiers::CONTROL) {
            bits |= Self::CONTROL;
        }
        if modifiers.contains(KeyModifiers::SHIFT) {
            bits |= Self::SHIFT;
        }
        Self(bits)
    }
}

trait SessionTapBackend {
    fn start(&mut self, table: KeyBindingTable, on_action: ActionCallback) -> Result<(), String>;
    fn stop(&mut self);
    fn is_enabled(&self) -> bool;
    fn disable_for_probe(&mut self);
    fn recover_if_disabled(&mut self) -> bool;
    fn recovery_count(&self) -> u32;
}

trait LocalMonitorBackend {
    fn start(&mut self, table: KeyBindingTable, on_action: ActionCallback) -> Result<(), String>;
    fn stop(&mut self);
}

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
        bindings: impl IntoIterator<Item = spool_domain::KeyBinding>,
        on_action: impl Fn(KeyBinding) -> bool + 'static,
    ) -> Self {
        Self::with_backends(
            KeyBindingTable::new(bindings),
            Rc::new(on_action),
            Box::new(SystemSessionTap::default()),
            Box::new(SystemLocalMonitor::default()),
        )
    }

    fn with_backends(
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

#[derive(Default)]
struct SystemSessionTap {
    event_tap: Option<CFRetained<CFMachPort>>,
    run_loop_source: Option<CFRetained<objc2_core_foundation::CFRunLoopSource>>,
    callback_context: Option<NonNull<EventTapContext>>,
    recovery_count: Rc<Cell<u32>>,
}

struct EventTapContext {
    table: KeyBindingTable,
    on_action: ActionCallback,
    tap: Cell<*mut CFMachPort>,
    recovery_count: Rc<Cell<u32>>,
}

impl SessionTapBackend for SystemSessionTap {
    fn start(&mut self, table: KeyBindingTable, on_action: ActionCallback) -> Result<(), String> {
        self.stop();

        let recovery_count = Rc::clone(&self.recovery_count);
        let context = Box::new(EventTapContext {
            table,
            on_action,
            tap: Cell::new(std::ptr::null_mut()),
            recovery_count,
        });
        let context =
            NonNull::new(Box::into_raw(context)).expect("boxed hotkey context is non-null");
        let mask = 1_u64 << CGEventType::KeyDown.0;
        let tap = match unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                mask,
                Some(event_tap_callback),
                context.as_ptr().cast::<c_void>(),
            )
        } {
            Some(tap) => tap,
            None => {
                drop(unsafe { Box::from_raw(context.as_ptr()) });
                return Err("CGEventTap creation failed".into());
            }
        };

        unsafe { context.as_ref().tap.set(CFRetained::as_ptr(&tap).as_ptr()) };
        let source = match CFMachPort::new_run_loop_source(None, Some(&tap), 0) {
            Some(source) => source,
            None => {
                CFMachPort::invalidate(&tap);
                drop(unsafe { Box::from_raw(context.as_ptr()) });
                return Err("CGEventTap run-loop source creation failed".into());
            }
        };
        if let Some(main_loop) = CFRunLoop::main() {
            main_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        } else {
            CFMachPort::invalidate(&tap);
            drop(unsafe { Box::from_raw(context.as_ptr()) });
            return Err("main CFRunLoop unavailable for CGEventTap".into());
        }
        CGEvent::tap_enable(&tap, true);
        self.event_tap = Some(tap);
        self.run_loop_source = Some(source);
        self.callback_context = Some(context);
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(tap) = self.event_tap.take() {
            CGEvent::tap_enable(&tap, false);
            if let Some(source) = self.run_loop_source.take()
                && let Some(main_loop) = CFRunLoop::main()
            {
                main_loop.remove_source(Some(&source), unsafe { kCFRunLoopCommonModes });
            }
            CFMachPort::invalidate(&tap);
        }
        self.run_loop_source = None;
        if let Some(context) = self.callback_context.take() {
            drop(unsafe { Box::from_raw(context.as_ptr()) });
        }
    }

    fn is_enabled(&self) -> bool {
        Self::is_enabled(self)
    }

    fn disable_for_probe(&mut self) {
        Self::disable_for_probe(self);
    }

    fn recover_if_disabled(&mut self) -> bool {
        Self::recover_if_disabled(self)
    }

    fn recovery_count(&self) -> u32 {
        Self::recovery_count(self)
    }
}

impl SystemSessionTap {
    fn is_enabled(&self) -> bool {
        self.event_tap
            .as_ref()
            .is_some_and(|tap| CGEvent::tap_is_enabled(tap))
    }

    fn disable_for_probe(&mut self) {
        if let Some(tap) = &self.event_tap {
            CGEvent::tap_enable(tap, false);
        }
    }

    fn recover_if_disabled(&mut self) -> bool {
        let Some(tap) = &self.event_tap else {
            return false;
        };
        recover_tap(tap, &self.recovery_count)
    }

    fn recovery_count(&self) -> u32 {
        self.recovery_count.get()
    }
}

unsafe extern "C-unwind" fn event_tap_callback(
    _proxy: CGEventTapProxy,
    event_type: CGEventType,
    event: NonNull<CGEvent>,
    user_info: *mut c_void,
) -> *mut CGEvent {
    let Some(context) = NonNull::new(user_info.cast::<EventTapContext>()) else {
        return event.as_ptr();
    };
    let context = unsafe { context.as_ref() };

    if event_type == CGEventType::TapDisabledByTimeout
        || event_type == CGEventType::TapDisabledByUserInput
    {
        let tap = context.tap.get();
        if !tap.is_null() {
            let tap = unsafe { &*tap };
            let _ = recover_tap(tap, &context.recovery_count);
        }
        return event.as_ptr();
    }

    if event_type != CGEventType::KeyDown {
        return event.as_ptr();
    }

    let modifiers = modifiers_from_cg_flags(CGEvent::flags(Some(unsafe { event.as_ref() })));
    let key_code = CGEvent::integer_value_field(
        Some(unsafe { event.as_ref() }),
        CGEventField::KeyboardEventKeycode,
    ) as u16;
    if let Some(command) = context.table.command(modifiers, key_code) {
        return if (context.on_action)(command) {
            std::ptr::null_mut()
        } else {
            event.as_ptr()
        };
    }
    event.as_ptr()
}

fn recover_tap(tap: &CFMachPort, recovery_count: &Cell<u32>) -> bool {
    if !CGEvent::tap_is_enabled(tap) {
        CGEvent::tap_enable(tap, true);
        recovery_count.set(recovery_count.get() + 1);
    }
    CGEvent::tap_is_enabled(tap)
}

#[derive(Default)]
struct SystemLocalMonitor {
    monitor: Option<Retained<AnyObject>>,
}

impl LocalMonitorBackend for SystemLocalMonitor {
    fn start(&mut self, table: KeyBindingTable, on_action: ActionCallback) -> Result<(), String> {
        self.stop();
        let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            let event_ref = unsafe { event.as_ref() };
            let modifiers = modifiers_from_ns_flags(event_ref.modifierFlags());
            if let Some(command) = table.command(modifiers, event_ref.keyCode()) {
                if on_action(command) {
                    std::ptr::null_mut()
                } else {
                    event.as_ptr()
                }
            } else {
                event.as_ptr()
            }
        });
        let monitor = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block)
        };
        self.monitor = monitor;
        if self.monitor.is_some() {
            Ok(())
        } else {
            Err("NSEvent local monitor creation failed".into())
        }
    }

    fn stop(&mut self) {
        if let Some(monitor) = self.monitor.take() {
            unsafe { NSEvent::removeMonitor(&monitor) };
        }
    }
}

fn modifiers_from_cg_flags(flags: CGEventFlags) -> KeyModifiers {
    let mut modifiers = KeyModifiers::empty();
    if flags.contains(CGEventFlags::MaskCommand) {
        modifiers.insert(KeyModifiers::COMMAND);
    }
    if flags.contains(CGEventFlags::MaskAlternate) {
        modifiers.insert(KeyModifiers::OPTION);
    }
    if flags.contains(CGEventFlags::MaskControl) {
        modifiers.insert(KeyModifiers::CONTROL);
    }
    if flags.contains(CGEventFlags::MaskShift) {
        modifiers.insert(KeyModifiers::SHIFT);
    }
    modifiers
}

fn modifiers_from_ns_flags(flags: NSEventModifierFlags) -> KeyModifiers {
    let mut modifiers = KeyModifiers::empty();
    if flags.contains(NSEventModifierFlags::Command) {
        modifiers.insert(KeyModifiers::COMMAND);
    }
    if flags.contains(NSEventModifierFlags::Option) {
        modifiers.insert(KeyModifiers::OPTION);
    }
    if flags.contains(NSEventModifierFlags::Control) {
        modifiers.insert(KeyModifiers::CONTROL);
    }
    if flags.contains(NSEventModifierFlags::Shift) {
        modifiers.insert(KeyModifiers::SHIFT);
    }
    modifiers
}

#[cfg(test)]
mod tests {
    use super::{GlobalHotkeyManager, LocalMonitorBackend, SessionTapBackend};
    use spool_domain::{HotkeyCommand, KeyBinding, KeyBindingTable, KeyChord, KeyModifiers};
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
        let modifiers = super::modifiers_from_cg_flags(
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
}
