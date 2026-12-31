use super::accept_loop::accept_loop;
use super::event_loop::{install_hotkeys, start_engine_loop};
use super::logging::{ensure_parent, log_event};
use super::wiring::wire_daemon;
use crate::LifecycleConfig;
use crate::assembly::PlatformAssembly;
use crate::engine_loop::MainThreadInput;
use crate::profile_store::production_path;
use serde_json::json;
use slat_config::{discover_user, load_startup_document, report_discovery};
use slat_ipc::RpcServer;
use std::path::PathBuf;
use std::rc::Rc;
use std::thread;

pub(crate) fn run<A: PlatformAssembly>(config: LifecycleConfig, assembly: A) -> Result<(), String> {
    ensure_parent(&config.socket_path)?;
    ensure_parent(&config.log_path)?;
    let config_path = match std::env::var_os("SLAT_CONFIG_PATH") {
        Some(path) => PathBuf::from(path),
        None => {
            let discovery = discover_user();
            report_discovery(&discovery);
            discovery.selected_path().to_path_buf()
        }
    };
    let document = load_startup_document(&config_path);
    let layout_config: slat_platform_api::legacy::LayoutConfig = document.layout;
    let rule_set = document.rule_set;
    let profile_path = std::env::var_os("SLAT_PROFILE_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| production_path(&config_path));
    log_event(
        &config.log_path,
        &config.version,
        "start",
        json!({
            "socket": config.socket_path,
            "log": config.log_path,
            "config": config_path,
            "profiles": profile_path,
            "configSpacePadding": {
                "top": layout_config.space_padding.top,
                "bottom": layout_config.space_padding.bottom,
                "left": layout_config.space_padding.left,
                "right": layout_config.space_padding.right,
            },
            "configContainerPadding": layout_config.container_padding,
            "keyBindings": layout_config.key_bindings.len(),
            "windowRules": rule_set.rules.len(),
            "windowRulesEnabled": rule_set.enabled,
        }),
    );

    let lock_path = PathBuf::from(format!("{}.lock", config.socket_path.display()));
    let _instance_lock = assembly
        .acquire_instance_lock(&lock_path)
        .map_err(|error| {
            log_event(
                &config.log_path,
                &config.version,
                "duplicate_rejected",
                json!({"reason": error}),
            );
            error
        })?;

    let run_config = config.clone();
    let engine_config = layout_config.clone();
    assembly.run_appkit_accessory(move |assembly| {
        log_event(
            &run_config.log_path,
            &run_config.version,
            "appkit_ready",
            json!({"activationPolicy": "accessory"}),
        );

        let server = RpcServer::bind(&run_config.socket_path).map_err(|error| {
            log_event(
                &run_config.log_path,
                &run_config.version,
                "bind_failed",
                json!({"socket": run_config.socket_path, "error": error.to_string()}),
            );
            format!(
                "bind Local IPC socket {}: {error}",
                run_config.socket_path.display()
            )
        })?;

        // Bind the socket before touching any real window: a fatal IPC setup
        // failure must not leave the desktop half-retiled by a daemon that can
        // never serve commands. The accept loop starts only after engine setup.
        let wired = wire_daemon(assembly, &run_config, engine_config, rule_set, profile_path)?;
        let hotkeys = install_hotkeys(
            assembly,
            wired.hotkey_bindings.clone(),
            wired.call_tx.clone(),
            &wired.shared_engine,
            &wired.switch_override,
            &wired.switch_step_delta,
            &wired.switch_pending,
        );
        let listener_tx = wired.call_tx.clone();
        let signal_tx = wired.call_tx.clone();
        start_engine_loop(assembly, wired, &run_config, &hotkeys);

        let hotkey_report = assembly.start_hotkeys(&mut hotkeys.borrow_mut());
        log_event(
            &run_config.log_path,
            &run_config.version,
            "hotkeys_started",
            json!({
                "tapCreated": hotkey_report.tap_created,
                "localMonitorActive": hotkey_report.local_monitor_active,
                "tapError": hotkey_report.tap_error,
                "localMonitorError": hotkey_report.local_monitor_error,
            }),
        );

        let signal_sources = assembly.install_exit_signal_sources(move |signal| {
            let _ = signal_tx.send(MainThreadInput::ExitSignal(signal));
        })?;
        log_event(
            &run_config.log_path,
            &run_config.version,
            "ipc_ready",
            json!({"socket": run_config.socket_path}),
        );
        let listener_log = run_config.log_path.clone();
        let listener_version = run_config.version.clone();
        thread::spawn(move || accept_loop(server, listener_tx, listener_log, listener_version));
        log_event(
            &run_config.log_path,
            &run_config.version,
            "run_loop_enter",
            json!({}),
        );
        Ok((signal_sources, Rc::clone(&hotkeys)))
    })
}
