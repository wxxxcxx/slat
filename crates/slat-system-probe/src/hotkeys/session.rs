use super::daemon::probe_daemon_only_hotkeys;
use crate::*;
use slat_core::HotkeyCommand;
use slat_platform_api::legacy::{FocusCommand, FocusDirection, SpaceStep, SpaceTarget};

static ALL_HOTKEYS_PROBE_ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn probe_global_hotkeys(root: &Path) -> Result<(), ProbeFailure> {
    let reconcile_chord = KeyChord::parse("ctrl+alt+grave").unwrap();
    let focus_chord = KeyChord::parse("ctrl+alt+minus").unwrap();
    let toggle_chord = KeyChord::parse("ctrl+alt+equal").unwrap();
    let wrong_chord = KeyChord::parse("ctrl+alt+slash").unwrap();
    let actions = Rc::new(RefCell::new(Vec::<HotkeyAction>::new()));
    let seen = Rc::clone(&actions);
    let mut manager = GlobalHotkeyManager::new(
        [
            KeyBinding {
                chord: reconcile_chord,
                command: HotkeyCommand::Reconcile,
            },
            KeyBinding {
                chord: focus_chord,
                command: HotkeyCommand::Focus(FocusCommand::Left),
            },
            KeyBinding {
                chord: toggle_chord,
                command: HotkeyCommand::ToggleTiling,
            },
        ],
        move |binding| {
            seen.borrow_mut().push(binding.command.action());
            true
        },
    );
    let report = manager.start();
    if !report.tap_created {
        return Err(ProbeFailure::Permission(format!(
            "CGEventTap creation failed: {:?}",
            report.tap_error
        )));
    }
    if !report.local_monitor_active {
        return Err(ProbeFailure::Failed(format!(
            "local monitor fallback was not registered: {:?}",
            report.local_monitor_error
        )));
    }

    let (downstream_tap, downstream_source) = start_downstream_hotkey_tap()?;
    DOWNSTREAM_HOTKEY_KEY_DOWNS.store(0, Ordering::SeqCst);
    // Let the session tap chain settle after the taps this probe just created
    // and the synthetic pointer events that preceded it. A key-down posted in
    // the same turn as tap creation is not guaranteed to reach the tail tap,
    // which this case reads as "the miss escaped the consuming tap".
    pump_main_loop(Duration::from_millis(300));
    let exact_modifiers = ModifierSnapshot(ModifierSnapshot::CONTROL | ModifierSnapshot::OPTION);

    post_probe_hotkey(reconcile_chord.key_code, exact_modifiers)?;
    pump_main_loop(Duration::from_millis(250));
    if actions.borrow().as_slice() != [HotkeyAction::Reconcile] {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "exact hotkey did not dispatch one reconcile action: {:?}",
            actions.borrow()
        )));
    }
    if DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 0 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(
            "matched CGEventTap key-down reached a downstream listen-only tap".into(),
        ));
    }

    let extra_modifier = ModifierSnapshot(
        ModifierSnapshot::CONTROL | ModifierSnapshot::OPTION | ModifierSnapshot::SHIFT,
    );
    post_probe_hotkey(reconcile_chord.key_code, extra_modifier)?;
    pump_main_loop(Duration::from_millis(200));
    if actions.borrow().len() != 1 || DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 1 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "extra modifier was not an exact-match miss: actions={:?} downstream={}",
            actions.borrow(),
            DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst)
        )));
    }

    let missing_modifier = ModifierSnapshot(ModifierSnapshot::CONTROL);
    post_probe_hotkey(reconcile_chord.key_code, missing_modifier)?;
    pump_main_loop(Duration::from_millis(200));
    if actions.borrow().len() != 1 || DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 2 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "missing modifier was not an exact-match miss: actions={:?} downstream={}",
            actions.borrow(),
            DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst)
        )));
    }

    post_probe_hotkey(wrong_chord.key_code, exact_modifiers)?;
    pump_main_loop(Duration::from_millis(200));
    if actions.borrow().len() != 1 || DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 3 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "wrong key code was not an exact-match miss: actions={:?} downstream={}",
            actions.borrow(),
            DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst)
        )));
    }

    post_probe_hotkey(focus_chord.key_code, exact_modifiers)?;
    post_probe_hotkey(toggle_chord.key_code, exact_modifiers)?;
    pump_main_loop(Duration::from_millis(250));
    if actions.borrow().as_slice()
        != [
            HotkeyAction::Reconcile,
            HotkeyAction::FocusLeft,
            HotkeyAction::ToggleTiling,
        ]
    {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "configured focus/toggle actions did not dispatch: {:?}",
            actions.borrow()
        )));
    }
    if DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 3 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(
            "a matched focus/toggle key-down escaped the consuming tap".into(),
        ));
    }

    manager.disable_session_tap_for_probe();
    if manager.recovery_status().enabled {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(
            "probe could not place the real CGEventTap in disabled state".into(),
        ));
    }
    let recovered = manager.recover_session_tap();
    if !recovered.enabled || recovered.recovery_count == 0 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "disabled CGEventTap did not recover: {recovered:?}"
        )));
    }

    post_probe_hotkey(reconcile_chord.key_code, exact_modifiers)?;
    pump_main_loop(Duration::from_millis(250));
    if actions.borrow().len() != 4 || DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 3 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(
            "re-enabled tap did not consume the next matched event".into(),
        ));
    }

    probe_log!(
        "global_hotkey_tap=created consume=pass exact_modifiers=pass recovery=disabled->enabled:{}",
        recovered.recovery_count
    );
    manager.stop();
    stop_downstream_hotkey_tap(downstream_tap, downstream_source);

    probe_all_default_hotkeys()?;

    probe_daemon_only_hotkeys(root)
}

fn probe_all_default_hotkeys() -> Result<(), ProbeFailure> {
    let bindings = expected_default_hotkey_oracle();
    let expected = bindings
        .iter()
        .map(|binding| binding.command.action())
        .collect::<Vec<_>>();
    let actions = Rc::new(RefCell::new(Vec::<HotkeyAction>::new()));
    let seen = Rc::clone(&actions);
    let mut manager = GlobalHotkeyManager::new(bindings.clone(), move |binding| {
        seen.borrow_mut().push(binding.command.action());
        true
    });
    let report = manager.start();
    if !report.tap_created {
        return Err(ProbeFailure::Permission(format!(
            "CGEventTap creation failed for default hotkeys: {:?}",
            report.tap_error
        )));
    }

    let (downstream_tap, downstream_source) = start_downstream_hotkey_tap()?;
    DOWNSTREAM_HOTKEY_KEY_DOWNS.store(0, Ordering::SeqCst);
    ALL_HOTKEYS_PROBE_ACTIVE.store(true, Ordering::SeqCst);
    for binding in &bindings {
        post_probe_hotkey(
            binding.chord.key_code,
            ModifierSnapshot::from_key_modifiers(binding.chord.modifiers),
        )?;
        pump_main_loop(Duration::from_millis(40));
    }
    ALL_HOTKEYS_PROBE_ACTIVE.store(false, Ordering::SeqCst);
    pump_main_loop(Duration::from_millis(100));

    let observed = actions.borrow().clone();
    let downstream = DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst);
    manager.stop();
    stop_downstream_hotkey_tap(downstream_tap, downstream_source);
    if observed != expected {
        return Err(ProbeFailure::Failed(format!(
            "default hotkey dispatch mismatch: expected {expected:?}, observed {observed:?}"
        )));
    }
    if downstream != 0 {
        return Err(ProbeFailure::Failed(format!(
            "{downstream} matched default hotkey events escaped the consuming tap"
        )));
    }
    probe_log!("global_hotkeys_default_47=dispatched_and_consumed");
    Ok(())
}

/// Independent expected table for the real event-tap probe. The default-file
/// contract test separately parses `bundled_default.toml` and proves the same
/// 47 routes, so neither source can drift without failing one of the pair.
fn expected_default_hotkey_oracle() -> Vec<KeyBinding> {
    let mut bindings = Vec::with_capacity(47);
    let mut bind = |chord: &str, command: HotkeyCommand| {
        bindings.push(KeyBinding {
            chord: KeyChord::parse(chord).unwrap(),
            command,
        });
    };
    bind("alt+r", HotkeyCommand::Reconcile);
    bind("alt+h", HotkeyCommand::Focus(FocusCommand::Left));
    bind("alt+l", HotkeyCommand::Focus(FocusCommand::Right));
    bind("alt+k", HotkeyCommand::Focus(FocusCommand::Up));
    bind("alt+j", HotkeyCommand::Focus(FocusCommand::Down));
    bind("alt+home", HotkeyCommand::Focus(FocusCommand::First));
    bind("alt+end", HotkeyCommand::Focus(FocusCommand::Last));
    bind("alt+f", HotkeyCommand::ToggleWindowLayer);
    bind("alt+g", HotkeyCommand::Focus(FocusCommand::ToggleLayer));
    bind("alt+enter", HotkeyCommand::Maximize);
    bind("alt+shift+h", HotkeyCommand::Swap(FocusDirection::Left));
    bind("alt+shift+l", HotkeyCommand::Swap(FocusDirection::Right));
    bind("alt+shift+k", HotkeyCommand::Swap(FocusDirection::Up));
    bind("alt+shift+j", HotkeyCommand::Swap(FocusDirection::Down));
    bind("alt+shift+home", HotkeyCommand::InsertFirst);
    bind("alt+shift+end", HotkeyCommand::InsertLast);
    bind(
        "alt+[",
        HotkeyCommand::SwitchSpace(SpaceTarget::Step(SpaceStep::Prev)),
    );
    bind(
        "alt+]",
        HotkeyCommand::SwitchSpace(SpaceTarget::Step(SpaceStep::Next)),
    );
    bind(
        "alt+shift+[",
        HotkeyCommand::MoveContainerToSpace {
            target: SpaceTarget::Step(SpaceStep::Prev),
            follow: false,
        },
    );
    bind(
        "alt+shift+]",
        HotkeyCommand::MoveContainerToSpace {
            target: SpaceTarget::Step(SpaceStep::Next),
            follow: false,
        },
    );
    for slot in 1..=9 {
        bind(
            &format!("alt+{slot}"),
            HotkeyCommand::SwitchSpace(SpaceTarget::Id(slat_platform_api::legacy::SpaceId(slot))),
        );
    }
    for slot in 1..=9 {
        bind(
            &format!("alt+shift+{slot}"),
            HotkeyCommand::MoveContainerToSpace {
                target: SpaceTarget::Id(slat_platform_api::legacy::SpaceId(slot)),
                follow: false,
            },
        );
    }
    for (chord, direction) in [
        ("ctrl+alt+h", FocusDirection::Left),
        ("ctrl+alt+l", FocusDirection::Right),
        ("ctrl+alt+k", FocusDirection::Up),
        ("ctrl+alt+j", FocusDirection::Down),
    ] {
        bind(
            chord,
            HotkeyCommand::FocusDisplay(slat_platform_api::legacy::DisplayTarget::Direction(
                direction,
            )),
        );
    }
    for (chord, direction) in [
        ("ctrl+alt+shift+h", FocusDirection::Left),
        ("ctrl+alt+shift+l", FocusDirection::Right),
        ("ctrl+alt+shift+k", FocusDirection::Up),
        ("ctrl+alt+shift+j", FocusDirection::Down),
    ] {
        bind(
            chord,
            HotkeyCommand::MoveContainerToDisplay {
                target: slat_platform_api::legacy::DisplayTarget::Direction(direction),
                follow: false,
            },
        );
    }
    bind("ctrl+alt+shift+cmd+q", HotkeyCommand::Quit);
    assert_eq!(bindings.len(), 47);
    bindings
}

fn start_downstream_hotkey_tap()
-> Result<(CFRetained<CFMachPort>, CFRetained<CFRunLoopSource>), ProbeFailure> {
    let mask = 1_u64 << CGEventType::KeyDown.0;
    let tap = unsafe {
        CGEvent::tap_create(
            CGEventTapLocation::SessionEventTap,
            CGEventTapPlacement::TailAppendEventTap,
            CGEventTapOptions::ListenOnly,
            mask,
            Some(downstream_hotkey_callback),
            std::ptr::null_mut(),
        )
    }
    .ok_or_else(|| ProbeFailure::Failed("downstream CGEventTap creation failed".into()))?;
    let source = CFMachPort::new_run_loop_source(None, Some(&tap), 0).ok_or_else(|| {
        ProbeFailure::Failed("downstream CGEventTap run-loop source failed".into())
    })?;
    let main_loop = CFRunLoop::main()
        .ok_or_else(|| ProbeFailure::Failed("main CFRunLoop unavailable".into()))?;
    main_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
    CGEvent::tap_enable(&tap, true);
    Ok((tap, source))
}

fn stop_downstream_hotkey_tap(tap: CFRetained<CFMachPort>, source: CFRetained<CFRunLoopSource>) {
    CGEvent::tap_enable(&tap, false);
    if let Some(main_loop) = CFRunLoop::main() {
        main_loop.remove_source(Some(&source), unsafe { kCFRunLoopCommonModes });
    }
    CFMachPort::invalidate(&tap);
}

unsafe extern "C-unwind" fn downstream_hotkey_callback(
    _proxy: CGEventTapProxy,
    event_type: CGEventType,
    event: NonNull<CGEvent>,
    _user_info: *mut std::ffi::c_void,
) -> *mut CGEvent {
    if event_type == CGEventType::KeyDown {
        let key_code = CGEvent::integer_value_field(
            Some(unsafe { event.as_ref() }),
            CGEventField::KeyboardEventKeycode,
        );
        if ALL_HOTKEYS_PROBE_ACTIVE.load(Ordering::SeqCst)
            || [50, 27, 24, 44, 30].contains(&key_code)
        {
            DOWNSTREAM_HOTKEY_KEY_DOWNS.fetch_add(1, Ordering::SeqCst);
        }
    }
    event.as_ptr()
}

pub(super) fn post_probe_hotkey(
    key_code: u16,
    modifiers: ModifierSnapshot,
) -> Result<(), ProbeFailure> {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState)
        .ok_or_else(|| ProbeFailure::Failed("create CGEventSource for hotkey probe".into()))?;
    let flags = cg_flags(modifiers);
    for key_down in [true, false] {
        let event = CGEvent::new_keyboard_event(Some(&source), key_code, key_down)
            .ok_or_else(|| ProbeFailure::Failed("create synthetic keyboard event".into()))?;
        CGEvent::set_flags(Some(&event), flags);
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
    }
    Ok(())
}

fn cg_flags(modifiers: ModifierSnapshot) -> CGEventFlags {
    let mut flags = CGEventFlags::empty();
    if modifiers.0 & ModifierSnapshot::COMMAND != 0 {
        flags |= CGEventFlags::MaskCommand;
    }
    if modifiers.0 & ModifierSnapshot::OPTION != 0 {
        flags |= CGEventFlags::MaskAlternate;
    }
    if modifiers.0 & ModifierSnapshot::CONTROL != 0 {
        flags |= CGEventFlags::MaskControl;
    }
    if modifiers.0 & ModifierSnapshot::SHIFT != 0 {
        flags |= CGEventFlags::MaskShift;
    }
    flags
}
