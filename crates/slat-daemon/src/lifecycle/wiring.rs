#[cfg(debug_assertions)]
use super::e2e::{
    e2e_floating_tree, e2e_focus_tree, e2e_geometry_outcomes, restore_probe_target_window,
    restore_probe_window_ids,
};
use super::logging::log_event;
use crate::LifecycleConfig;
#[cfg(debug_assertions)]
use crate::debug_seam::e2e_empty_desktop;
use crate::engine_host::{
    EngineHost, EngineHostDependencies, EngineUiPorts, FileDiagnostics, ThreadedBgSpaceWorker,
};
use crate::engine_loop::{InputSender, LoopWake, MainThreadInput};
use crate::level_dispatch::{LevelDispatchBackdrop, SharedInteraction};
use crate::profile_store::SlotProfileStore;
use crate::snapshot_worker::ThreadedSnapshotWorker;
use crate::standin_host::{StandInHost, StandInHostPorts};
use serde_json::json;
use slat_domain::{
    KeyBinding, LayoutConfig, PointerEventObserving, RuleSet, StageManagerObserving,
    StandInControlsPresentationSpec, StandInPresentationSpec, SystemEventObserving,
    WindowObserving,
};
use slat_platform::{
    SystemCapture, SystemDesktop, SystemEventSources, SystemInteraction, SystemPointerInput,
    SystemStageManagerObserver, SystemStandInPresenter, SystemUnderlay, SystemWindowObserver,
    SystemWindowWriter,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

pub(crate) type ProductionEngine = EngineHost<SystemDesktop, SystemWindowWriter, FileDiagnostics>;

pub(crate) struct WiredDaemon {
    pub(crate) shared_engine: Rc<RefCell<ProductionEngine>>,
    pub(crate) call_tx: InputSender,
    pub(crate) call_rx: mpsc::Receiver<MainThreadInput>,
    pub(crate) hotkey_bindings: Vec<KeyBinding>,
    pub(crate) loop_hz: u32,
    pub(crate) switch_override: Rc<RefCell<Option<KeyBinding>>>,
    pub(crate) switch_step_delta: Rc<RefCell<isize>>,
    pub(crate) switch_pending: Arc<AtomicBool>,
}

pub(crate) fn wire_daemon(
    run_config: &LifecycleConfig,
    engine_config: LayoutConfig,
    rule_set: RuleSet,
    profile_path: PathBuf,
) -> Result<WiredDaemon, String> {
    let (call_tx, call_rx) = mpsc::channel();
    let wake = LoopWake::new();
    let call_tx = InputSender::new(call_tx, Arc::clone(&wake));
    let mut observer = SystemWindowObserver::new();
    let observer_tx = call_tx.clone();
    observer.set_on_change(Some(Box::new(move |change| {
        let _ = observer_tx.send(MainThreadInput::WindowFact(change));
    })));
    let mut events = SystemEventSources::new_with_diagnostics(Box::new(FileDiagnostics::new(
        run_config.log_path.clone(),
        slat_domain::DiagnosticCategory::Desktop,
    )));
    let event_tx = call_tx.clone();
    events.set_on_event(Some(Box::new(move |event| {
        let _ = event_tx.send(MainThreadInput::SystemEvent(event));
    })));
    let handover_tx = call_tx.clone();
    events.set_on_handover_event(Some(Box::new(move |event| {
        let _ = handover_tx.send(MainThreadInput::SystemEvent(event));
    })));
    // `AXFocusedWindowChanged` arrives on the Accessibility worker's thread;
    // the signal only schedules the debounced main-thread read that becomes
    // `SystemEvent::FocusChanged` (ticket 03). The workspace activation
    // notification feeds the same drain inside the event source.
    let focus_change = events.focus_change_signal();
    observer.set_on_focus_change(Some(Box::new(move || focus_change.notify())));
    let mut pointer = SystemPointerInput::new();
    let pointer_tx = call_tx.clone();
    let pointer_log_path = run_config.log_path.clone();
    let pointer_version = run_config.version.clone();
    let debug_pointer = crate::debug_seam::pointer_debug_enabled();
    pointer.set_on_pointer_event(Some(Box::new(move |event| {
        if debug_pointer {
            let fields = match &event {
                slat_domain::PointerEvent::MouseDown { origin, point, .. } => {
                    json!({"kind": "down", "origin": format!("{origin:?}"), "x": point.x, "y": point.y})
                }
                slat_domain::PointerEvent::MouseDragged { origin, point } => {
                    json!({"kind": "drag", "origin": format!("{origin:?}"), "x": point.x, "y": point.y})
                }
                slat_domain::PointerEvent::MouseMoved { origin, point } => {
                    json!({"kind": "move", "origin": format!("{origin:?}"), "x": point.x, "y": point.y})
                }
                slat_domain::PointerEvent::MouseUp { origin, point, .. } => {
                    json!({"kind": "up", "origin": format!("{origin:?}"), "x": point.x, "y": point.y})
                }
            };
            log_event(&pointer_log_path, &pointer_version, "pointer_event", fields);
        }
        let _ = pointer_tx.send(MainThreadInput::Pointer(event));
    })));
    let mut stage_manager = SystemStageManagerObserver::new();
    let stage_manager_tx = call_tx.clone();
    stage_manager.set_on_change(Some(Box::new(move |observation| {
        let _ = stage_manager_tx.send(MainThreadInput::StageManager(observation));
    })));
    let backdrop_presentation =
        slat_domain::BackdropPresentationSpec::from_config(&engine_config.backdrop);
    let interaction_presentation = slat_domain::InteractionPresentationSpec::default();
    let desktop_diagnostics = || {
        FileDiagnostics::new(
            run_config.log_path.clone(),
            slat_domain::DiagnosticCategory::Desktop,
        )
    };
    // The private input shape is proven once for the process. The Underlay no
    // longer depends on it (ADR-0045) — it paints bands only — but the
    // conclusion is still recorded here so both presenters report the same
    // capability from the same composition root.
    let band = Rc::new(RefCell::new(
        SystemUnderlay::new_with_diagnostics(
            backdrop_presentation,
            Box::new(desktop_diagnostics()),
        )
        .map_err(|error| {
            log_event(
                &run_config.log_path,
                &run_config.version,
                "backdrop_failed",
                json!({"error": error}),
            );
            format!("create underlay panels: {error}")
        })?,
    ));
    let interaction = Rc::new(RefCell::new(
        SystemInteraction::new_with_diagnostics(
            interaction_presentation,
            backdrop_presentation,
            Box::new(desktop_diagnostics()),
        )
        .map_err(|error| {
            log_event(
                &run_config.log_path,
                &run_config.version,
                "interaction_overlay_failed",
                json!({"error": error}),
            );
            format!("create interaction overlays: {error}")
        })?,
    ));
    let interaction_port = Box::new(SharedInteraction::new(
        Rc::clone(&band),
        Rc::clone(&interaction),
    ));
    // The composition root owns both presenters and dispatches each
    // backdrop surface by its presentation level (D2). The daemon call
    // sites stay `present(space, surfaces)`.
    let backdrop = LevelDispatchBackdrop::new(band, interaction, backdrop_presentation);

    let standin_presentation = StandInPresentationSpec {
        corner_radius: engine_config.window_corner_radius,
        fade_duration_ms: engine_config.standin_fade_out_duration_ms,
        ..StandInPresentationSpec::default()
    };
    let standin_controls =
        StandInControlsPresentationSpec::from_config(&engine_config.standin_controls);
    let presenter = SystemStandInPresenter::new(
        SystemDesktop::new(),
        standin_presentation,
        standin_controls,
        slat_domain::StandInResidentChromeSpec::default(),
    )?;
    // The snapshot worker extracts the decoded sharp capture on its own thread,
    // so the engine loop only wraps the finished buffer in a `CGImage`.
    let snapshots = ThreadedSnapshotWorker::new(
        engine_config.snapshot_refresh_interval_ms,
        SystemDesktop::new(),
        SystemCapture::new(),
        FileDiagnostics::new(
            run_config.log_path.clone(),
            slat_domain::DiagnosticCategory::Capture,
        ),
    )
    .with_wake(Arc::clone(&wake));
    let standins = StandInHost::new(
        StandInHostPorts {
            presenter: Box::new(presenter),
            snapshots: Box::new(snapshots),
            writer: Box::new(SystemWindowWriter::new()),
            // The landing decision reads the same live facts the engine does:
            // a read failure keeps the cover up instead of exposing a hole.
            window_reading: Box::new(SystemDesktop::new()),
            display_reading: Box::new(SystemDesktop::new()),
            // Stand-in Space reconciliation and suppression decisions live in
            // the `standin-space` diagnostic category owned by `StandInHost`.
            diagnostics: Box::new(FileDiagnostics::new(
                run_config.log_path.clone(),
                slat_domain::DiagnosticCategory::StandinSpace,
            )),
        },
        engine_config.standin_fade_out_duration_ms,
    );
    let hotkey_bindings = engine_config.key_bindings.clone();
    let loop_hz = engine_config.loop_hz;
    // Latest target wins for Space-switch hotkeys (ADR-0039 third
    // revision): a press that lands while another switch is still in its
    // readback parks the newest binding here instead of the input channel
    // (rapid presses collapse to the last target) and raises
    // `switch_pending`, which the in-flight switch's readback watches so
    // it stops waiting and hands its target to the superseding switch as
    // the gesture origin. The superseding dispatch then chains its steps
    // from that target — immediately, not after the previous transition
    // lands — which is what keeps redirection instant without stacking
    // steps. The flag must stay in sync with the slot: true exactly while
    // the slot holds an unprocessed switch request.
    let switch_override: Rc<RefCell<Option<KeyBinding>>> = Rc::new(RefCell::new(None));
    let switch_step_delta: Rc<RefCell<isize>> = Rc::new(RefCell::new(0));
    let switch_pending = Arc::new(AtomicBool::new(false));
    let mut engine_desktop = SystemDesktop::with_diagnostics(Arc::new(FileDiagnostics::new(
        run_config.log_path.clone(),
        slat_domain::DiagnosticCategory::Desktop,
    )));
    engine_desktop.set_switch_interrupt(Some(Arc::clone(&switch_pending)));
    let mut engine = EngineHost::new(
        engine_config,
        EngineHostDependencies {
            // The engine's desktop reads every snapshot generation, so it
            // is the one that records applications `AXWindows` left
            // unenumerated because their windows are on another Space.
            desktop: engine_desktop,
            writer: SystemWindowWriter::new(),
            diagnostics: FileDiagnostics::new(
                run_config.log_path.clone(),
                slat_domain::DiagnosticCategory::Engine,
            ),
            desktop_diagnostics: FileDiagnostics::new(
                run_config.log_path.clone(),
                slat_domain::DiagnosticCategory::Desktop,
            ),
            observer: Box::new(observer),
            events: Box::new(events),
            pointer: Box::new(pointer),
            stage_manager: Box::new(stage_manager),
            ui: EngineUiPorts::new(standins, Box::new(backdrop), interaction_port),
            profile_store: SlotProfileStore::at(profile_path),
        },
    );
    engine.set_rule_set(rule_set);
    engine.set_pending_switch_slot(Rc::clone(&switch_override));
    engine = engine.with_bg_worker(Box::new(ThreadedBgSpaceWorker::new_with_wake(
        SystemDesktop::new(),
        SystemWindowWriter::new(),
        Arc::clone(&wake),
    )));
    // Shutdown restore moves different applications concurrently: each
    // Accessibility request is answered on its owner's main thread, so a
    // pid is the unit that can overlap. Unit tests and probes keep the
    // sequential path by never installing this runner.
    engine.enable_parallel_restore();
    // Every e2e / system-probe seed below is debug-only: the gates and the
    // seeds they drive do not exist in a release build, so the whole branch —
    // including the restore-probe chain — carries one gate. Release starts the
    // engine the way a desktop with no fixture does.
    #[cfg(debug_assertions)]
    {
        if e2e_empty_desktop()
            || e2e_focus_tree()
            || e2e_floating_tree()
            || crate::debug_seam::focus_display_probe()
        {
            engine.disable_desktop_io_for_e2e();
        }
        if e2e_empty_desktop() {
            engine.start_stage_manager_for_e2e();
        }
        if let Some(window_ids) = restore_probe_window_ids() {
            engine.seed_restore_probe_windows(&window_ids);
            if let Some((space, window_id)) = restore_probe_target_window() {
                engine.seed_restore_probe_window_in_space(space, window_id);
            }
        } else if e2e_focus_tree() {
            engine.seed_focus_tree_for_e2e();
        } else if e2e_floating_tree() {
            engine.set_e2e_geometry_outcomes(e2e_geometry_outcomes());
            engine.seed_floating_tree_for_e2e();
        } else if !e2e_empty_desktop() {
            engine.start();
        }
    }
    #[cfg(not(debug_assertions))]
    engine.start();

    Ok(WiredDaemon {
        shared_engine: Rc::new(RefCell::new(engine)),
        call_tx,
        call_rx,
        hotkey_bindings,
        loop_hz,
        switch_override,
        switch_step_delta,
        switch_pending,
    })
}
