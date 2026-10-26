#![allow(
    clippy::needless_pass_by_value,
    reason = "Bevy system and mlua callback signatures are by-value by contract"
)]

#[cfg(feature = "lua")]
use clap::Args;
#[cfg(feature = "lua")]
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use tracing::{error, warn};
use tracing_subscriber::{EnvFilter, fmt, prelude::*};

mod accessibility_prompt;
mod axis_fit;
mod bar;
mod cli;
mod client;
#[cfg(feature = "lua")]
mod client_script;
mod column_tabs;
mod column_tabs_input;
mod commands;
mod config;
mod ecs;
mod errors;
mod events;
mod inspection;
mod lifecycle;
mod log_store;
mod logs;
#[cfg(feature = "lua")]
mod lua;
mod manager;
mod menubar;
mod overlay;
mod platform;
mod position;
mod presentation;
mod reader;
mod tiling_core;
mod util;
mod window_policy;

#[cfg(test)]
mod tests;

embed_plist::embed_info_plist!("../assets/Info.plist");

use events::{Event, EventSender};

use crate::ecs::setup_bevy_app;
use crate::manager::{check_ax_privilege, request_ax_privilege};
use crate::menubar::MenuBarManager;
use crate::platform::PlatformCallbacks;
use accessibility_prompt::{AccessibilitySetupAction, show_accessibility_setup};
use errors::Result;
use platform::service;
use reader::RequestReader;

#[cfg(feature = "lua")]
pub const VERSION_STRING: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    " (",
    env!("SPOOL_LUA_VERSION"),
    ")"
);
#[cfg(not(feature = "lua"))]
pub const VERSION_STRING: &str = concat!(env!("CARGO_PKG_VERSION"));

#[cfg(feature = "lua")]
#[derive(Clone, Debug, Args)]
pub struct ScriptCmd {
    /// Executes the supplied Lua source instead of reading a file.
    #[arg(short = 'e', long, value_name = "CODE", conflicts_with = "file")]
    eval: Option<String>,

    /// Lua file to execute; use `-` to read the script from standard input.
    #[arg(value_name = "FILE", required_unless_present = "eval")]
    file: Option<PathBuf>,

    /// Values exposed to Lua as `arg[1]`, `arg[2]`, and so on.
    #[arg(last = true, value_name = "ARG")]
    args: Vec<String>,
}

/// The main entry point of the `spool` application.
/// It sets up logging and handles the selected subcommand.
///
/// # Returns
///
/// `Ok(())` if the application runs successfully, otherwise `Err(Error)`.
fn main() -> std::process::ExitCode {
    match run() {
        Ok(code) => std::process::ExitCode::from(code),
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}
/// Whether the daemon's stderr is a terminal, which is the only case a console
/// layer has an audience.
fn terminal_on_stderr() -> bool {
    unsafe { libc::isatty(libc::STDERR_FILENO) == 1 }
}

/// Opens the sink and its writer thread, naming the path on failure.
///
/// The two failures are kept apart because they say different things: an
/// unresolvable state directory means the environment is missing `HOME`, while
/// an unopenable directory means a path that exists cannot be written.
fn open_sink() -> std::result::Result<
    (
        std::sync::Arc<log_store::LogStore>,
        std::sync::Arc<log_store::LogStoreWriter>,
    ),
    String,
> {
    let directory = log_store::state_directory()
        .map_err(|error| format!("the log sink directory could not be resolved: {error}"))?;
    let store = log_store::LogStore::open(&directory).map_err(|error| {
        format!(
            "the log sink at {} could not be opened: {error}",
            directory.display()
        )
    })?;
    let store = std::sync::Arc::new(store);
    let writer = store.spawn_writer().map_err(|error| {
        format!(
            "the log sink writer for {} could not start: {error}",
            directory.display()
        )
    })?;
    Ok((store, std::sync::Arc::new(writer)))
}

#[allow(
    clippy::too_many_lines,
    reason = "exhaustive command/source branches share one admission or capture boundary"
)]
fn run() -> Result<u8> {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == inspection::WORKER_ARGUMENT)
    {
        inspection::worker_main()?;
        return Ok(0);
    }
    let invocation = cli::parse_from(std::env::args_os()).unwrap_or_else(|error| error.exit());
    // The console layer is for a human watching a foreground run. Under launchd
    // there is no terminal, and writing to stderr there only produces a file that
    // duplicates the sink — so the console appears only when there is one.
    let console = terminal_on_stderr();
    let subscriber = tracing_subscriber::registry()
        .with(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .with(console.then(|| {
            fmt::layer()
                .with_level(true)
                .with_line_number(true)
                .with_file(true)
                .with_target(true)
                .with_thread_ids(false)
                .with_writer(std::io::stderr)
                .compact()
        }));

    // The sink is where the records go; a daemon that cannot write it cannot be
    // diagnosed, and an undiagnosable window manager is worse than a stopped one.
    // The panic names the path and the system error, so the trace that lands in
    // the launchd capture says what to fix. launchd's KeepAlive restarts on a
    // crash, so this is a loud retry rather than an outage.
    let (store, line_sink) = match open_sink() {
        Ok(sink) => sink,
        Err(message) => panic!("{message}"),
    };
    subscriber
        .with(
            fmt::layer()
                .with_level(true)
                .with_line_number(true)
                .with_file(true)
                .with_target(true)
                .with_thread_ids(false)
                // A fresh buffer per event, sharing the sink: the formatter
                // finishes each event by dropping its writer, which is when the
                // line is queued.
                .with_writer(move || log_store::LineBuffer::new(line_sink.clone()))
                // The sink stores records as JSON with a schema version written
                // by the formatter, so a reader can filter and re-shape them; the
                // console above keeps the compact human form.
                .event_format(log_store::SchemaJson::new()),
        )
        .init();
    // The sink's counters are readable while the daemon runs, so a queue that
    // filled or a disk that refused is visible in the log itself.
    let overflow = store.overflow();
    tracing::info!(
        directory = %store.directory().display(),
        console,
        max_file_bytes = log_store::MAX_FILE_BYTES,
        retained_files = log_store::RETAINED_FILES,
        retained = store.retained_files().len(),
        dropped = overflow.dropped,
        write_errors = overflow.write_errors,
        "log sink active"
    );

    let service = || service::Service::try_new(service::ID);

    match invocation {
        cli::Invocation::Service(cli::ServiceCommand::Run) => {
            let started = std::time::Instant::now();
            let (sender, receiver) = EventSender::new();
            let sender_c = sender.clone();
            // The worker's startup handshake polls the phase, so a Ctrl-C that
            // arrives while the script is still loading can abandon that wait
            // instead of leaving the process stuck inside `setup_bevy_app`.
            // This mirrors the IPC stop path, which also sets `Stopping`
            // before queueing the exit, so both stopping paths agree.
            let lifecycle = lifecycle::Lifecycle::starting();
            let run_id = lifecycle.run_id().clone();
            lifecycle::run_starting(&run_id, VERSION_STRING);
            let stopping_on_signal = lifecycle.clone();
            // Whether the stop came from a terminal interrupt or from a request
            // the daemon answered, so the exit summary can say which.
            let interrupted = Arc::new(AtomicBool::new(false));
            let interrupted_on_signal = interrupted.clone();
            // bevy's `TerminalCtrlCHandlerPlugin` was not fast enough. maybe because of its use of `Relaxed` atomic variable?
            ctrlc::set_handler(move || {
                interrupted_on_signal.store(true, Ordering::Release);
                stopping_on_signal.set(lifecycle::Phase::Stopping);
                let _ = sender_c.send(events::Event::Exit); // just drop the err. we are exiting anyway.
            })
            .expect("setting Ctrl-C handler should succeed");
            let _command_reader =
                RequestReader::with_lifecycle(sender.clone(), lifecycle.clone()).start()?;
            if lifecycle.phase() == lifecycle::Phase::Stopping {
                conclude(&run_id, "stop_requested", started);
                return Ok(0);
            }
            if !check_ax_privilege() {
                lifecycle.set(lifecycle::Phase::WaitingForPermission);
                if !wait_for_accessibility(sender.clone(), &receiver) {
                    conclude(&run_id, "accessibility_denied", started);
                    return Ok(0);
                }
            }
            match setup_bevy_app(sender, receiver, lifecycle.clone()) {
                Ok(mut app) => {
                    app.insert_resource(lifecycle.clone());
                    lifecycle.set(lifecycle::Phase::Running);
                    lifecycle::run_ready(&run_id, started.elapsed().as_millis());
                    if lifecycle.phase() != lifecycle::Phase::Stopping {
                        app.run();
                    }
                    lifecycle.set(lifecycle::Phase::Stopping);
                }
                Err(err) => {
                    lifecycle::run_setup_failed(&run_id, &err);
                    error!(
                        "Error launching Spool: {err}.\nStopping the service for now. You can restart it again with 'spool service restart'."
                    );
                    service()?.stop()?;
                }
            }
            let reason = if interrupted.load(Ordering::Acquire) {
                "interrupt"
            } else {
                "stop_requested"
            };
            conclude(&run_id, reason, started);
        }
        cli::Invocation::Help(help) => print!("{help}"),
        cli::Invocation::Service(command) => match command {
            cli::ServiceCommand::Run => unreachable!(),
            cli::ServiceCommand::Install => service()?.install()?,
            cli::ServiceCommand::Uninstall => service()?.uninstall()?,
            cli::ServiceCommand::Reinstall => service()?.reinstall()?,
            cli::ServiceCommand::Start => service()?.start()?,
            cli::ServiceCommand::Stop => service()?.stop()?,
            cli::ServiceCommand::Restart => service()?.restart()?,
            cli::ServiceCommand::Logs(args) => logs::run(&service()?, &args)?,
        },
        cli::Invocation::Launcher { install } => {
            let launcher = platform::app_launcher::AppLauncher::try_new()?;
            if install {
                launcher.install()?;
            } else {
                launcher.uninstall()?;
            }
        }
        cli::Invocation::Action {
            action,
            timeout_ms,
            json,
        } => return client::checked_action(action, timeout_ms, json),
        cli::Invocation::Read { request, json } => {
            let report = if request.source == spool_shared_types::inspection::Source::Native {
                let cancelled = Arc::new(AtomicBool::new(false));
                let signal = cancelled.clone();
                ctrlc::set_handler(move || {
                    signal.store(true, Ordering::Release);
                })
                .map_err(|error| errors::Error::Generic(error.to_string()))?;
                inspection::native::collect(request, &cancelled)
            } else {
                client::inspect(request)
            };
            client::print_report(&report, json)?;
            return Ok(report.exit_code());
        }
        cli::Invocation::Watch {
            json,
            raw,
            timeout_ms,
        } => client::subscribe(client::OutputFormat::from_json(json), raw, timeout_ms)?,
        #[cfg(feature = "lua")]
        cli::Invocation::Script(script) => {
            let (source, args) = script.request();
            client_script::run(source, args)?;
        }
    }
    Ok(0)
}

/// Closes a run with its two exit records.
///
/// They are emitted together on purpose: a run left with a stopping intent and
/// no ending cannot be told apart from one still going, and `run_stopped` is
/// the last record either way.
fn conclude(run_id: &lifecycle::RunId, reason: &'static str, started: std::time::Instant) {
    lifecycle::run_stopping(run_id, reason);
    lifecycle::run_stopped(run_id, reason, started.elapsed().as_millis());
}

fn wait_for_accessibility(sender: EventSender, receiver: &Receiver<Event>) -> bool {
    let mut platform_callbacks = PlatformCallbacks::new(sender.clone());
    let _menu_bar =
        MenuBarManager::new_accessibility_required(platform_callbacks.main_thread_marker, sender);

    if show_accessibility_setup(platform_callbacks.main_thread_marker)
        == AccessibilitySetupAction::Continue
    {
        request_ax_privilege();
    }

    warn!(
        "Accessibility access is required. Spool will remain in the menu bar and start automatically once access is granted."
    );

    loop {
        platform_callbacks.pump_cocoa_event_loop(1.0);

        if check_ax_privilege() {
            return true;
        }

        match receiver.try_recv() {
            Ok(
                Event::Exit
                | Event::ActionRequested {
                    action: commands::Action::Quit,
                },
            )
            | Err(TryRecvError::Disconnected) => return false,
            Ok(event) => warn!(
                ?event,
                "ignoring event while waiting for Accessibility access"
            ),
            Err(TryRecvError::Empty) => {}
        }
    }
}

#[cfg(feature = "lua")]
impl ScriptCmd {
    fn request(self) -> (client_script::ScriptSource, Vec<String>) {
        let source = match (self.eval, self.file) {
            (Some(source), None) => client_script::ScriptSource::Inline(source),
            (None, Some(path)) if path.as_os_str() == "-" => client_script::ScriptSource::Stdin,
            (None, Some(path)) => client_script::ScriptSource::File(path),
            // Clap enforces exactly one source before this point.
            _ => unreachable!("script source must be validated by clap"),
        };
        (source, self.args)
    }
}
