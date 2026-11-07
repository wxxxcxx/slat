//! Runs the Lua interpreter on a thread of its own.
//!
//! `mlua::Lua` is `!Send`, and a handler is arbitrary script code of unbounded
//! duration, so it cannot run on the main thread without blocking window
//! management for as long as it takes. The main thread only sends
//! ([`ToLua`]) and drains ([`FromLua`]) over unbounded, non-blocking
//! channels; world reads ([`WorldRequest`]) and script-state access
//! ([`StoreRequest`]) go through their own reply channels, so a handler
//! awaiting an answer never blocks the others. Nothing crossing either
//! channel is a Lua value — only plain data ([`LuaEvent`], [`WindowSet`],
//! [`Action`], [`SpoolQueryState`]); see [`super::convert`] for the
//! marshalling.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use std::cell::RefCell;
use std::rc::Rc;

use async_channel::{Receiver, Sender, TryRecvError, bounded, unbounded};
use async_executor::LocalExecutor;
use bevy::ecs::resource::Resource;
use futures_lite::future::block_on;
use tracing::{error, info, warn};

use super::convert::{self, LuaEvent};
use super::runtime::LuaRuntime;
use super::world::{DispatchBatch, DispatchWorld, WorldAccess};
use crate::commands::Action;
use crate::config::Config;
use crate::ecs::state::SpoolQueryState;
use crate::lifecycle::{Lifecycle, Phase};
use crate::platform::input::{set_lua_keybinds, set_lua_scrollbinds};
use spool_shared_types::script_state::{ScriptState, ScriptStateWrite, WriteOutcome};
use spool_shared_types::windowset::WindowSet;

/// How long [`Drop`] waits for an in-flight dispatch to finish before giving
/// up and detaching the thread. Bounded, so a script stuck in a loop can
/// never stop the process from exiting.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(100);
const SHUTDOWN_POLL: Duration = Duration::from_millis(2);
const MAIN_BATCH_LIMIT: usize = 256;
const MAIN_BATCH_BUDGET: Duration = Duration::from_millis(4);

/// Where a runtime's script comes from — the worker builds the interpreter
/// itself, so it needs the source rather than the built runtime.
pub enum LuaSource {
    Path(PathBuf),
    /// Source given directly; only used by tests.
    #[cfg(test)]
    Inline(String),
    /// Source whose load waits for `gate` to be sent on before it starts;
    /// only used by tests that need a load they can hold open.
    #[cfg(test)]
    Gated {
        gate: Receiver<()>,
        source: String,
    },
}

/// Work for the interpreter. Unbounded and FIFO, so a reload can never
/// overtake events queued before it.
enum ToLua {
    /// One frame's worth of events, already extracted from the world.
    Events(Vec<LuaEvent>),
    /// One frame's worth of keybind ids.
    Binds {
        ids: Vec<u32>,
    },
    Reload(PathBuf),
    #[cfg(test)]
    RegisteredBinds(Sender<Vec<super::runtime::LuaKeybind>>),
    Shutdown,
}

/// A side effect a callback produced, on its way back to the action bus.
pub(super) enum FromLua {
    Action(Action),
    Flash {
        message: String,
        duration: Duration,
    },
    /// A reload installed a script that calls `spool.setup{...}`; tells the
    /// main thread to re-apply the config in [`LuaWorker::built_config`].
    ConfigChanged,
}

/// One world read, as every waiter sees it: an `Arc` so one extraction can
/// answer several waiting handlers, and a `Result` so a failed read shares
/// the same way as a successful one.
pub(super) type Shared<T> = Result<Arc<T>, String>;

/// A read of the live ECS world that a handler is waiting on, carrying only
/// the reply channel.
///
/// Kept on a separate channel from [`StoreRequest`] so each can be served by
/// a different system: Bevy grants a system static access to everything its
/// parameters mention, so one system serving both would hold read access to
/// the whole world and exclusive access to the state store on every pass.
pub(super) enum WorldRequest {
    /// The `spool.query*` documents.
    State {
        reply: Sender<Shared<SpoolQueryState>>,
    },
    /// The layout tree a handler transforms.
    WindowSet { reply: Sender<Shared<WindowSet>> },
}

/// A read or write of the script state store. See [`WorldRequest`] for why this
/// is a separate channel rather than two more variants.
pub(super) enum StoreRequest {
    /// The store, whenever the worker's cached copy is stale.
    Read {
        reply: Sender<Result<ScriptState, String>>,
    },
    /// One write against the store.
    ///
    /// Unlike an action, a write waits for its answer: the store has a
    /// second writer (a socket client), and `spool.state.mutate` needs to
    /// know whether it was overtaken while the handler can still retry.
    Write {
        write: ScriptStateWrite,
        reply: Sender<Result<WriteOutcome, String>>,
    },
}

#[cfg(test)]
impl WorldRequest {
    /// Answers a state query. Panics on a window-set request, which the tests
    /// using this never make.
    fn answer(self, state: Shared<SpoolQueryState>) {
        match self {
            WorldRequest::State { reply } => {
                let _ = reply.try_send(state);
            }
            WorldRequest::WindowSet { .. } => panic!("expected a state query"),
        }
    }
}

/// The main thread's handle on the interpreter.
///
/// Unlike the runtime it stands for, this is `Send + Sync`, so every system
/// can take it as `Res<LuaWorker>` rather than `ResMut`.
#[derive(Resource)]
pub struct LuaWorker {
    to_lua: Sender<ToLua>,
    outbox: Receiver<FromLua>,
    /// Reads of the ECS world, and store traffic, on separate channels so
    /// separate systems can serve them. See [`WorldRequest`].
    world_queries: Receiver<WorldRequest>,
    store_queries: Receiver<StoreRequest>,
    /// Mirrors the runtime's `has_event_handlers`, republished after every
    /// load and reload, so the main thread's fast path never has to ask and
    /// wait.
    has_handlers: Arc<AtomicBool>,
    /// The `Config` the loaded script declared through `spool.setup{...}`,
    /// or `None` at startup if it uses built-in defaults.
    built_config: Arc<Mutex<Option<Config>>>,
    thread: Option<JoinHandle<()>>,
}

/// How the worker learns that the script state store has moved under it: the
/// worker caches the store and only re-reads it when this stamp no longer
/// matches the one its copy was taken at.
pub type ScriptStateRevision = Arc<AtomicU64>;

/// The startup handshake's two-sided race over one word: the worker claims the
/// right to publish once its load has returned, and the starter revokes that
/// right if the session stops waiting first.
///
/// `compare_exchange` lets exactly one side win, so there is no window in which
/// a load is both abandoned and published: if the starter revoked, the worker's
/// `claim` fails and it publishes nothing; if the worker claimed, `abandon`
/// fails and the starter keeps waiting for the `ready` it is about to get.
struct Handshake(AtomicU8);

impl Handshake {
    const LOADING: u8 = 0;
    const PUBLISHED: u8 = 1;
    const ABANDONED: u8 = 2;

    fn new() -> Self {
        Self(AtomicU8::new(Self::LOADING))
    }

    /// Takes the right to publish, which is only valid once `load` has
    /// returned. `false` means the starter already gave up on this load, so
    /// whatever it produced is for nobody.
    fn claim(&self) -> bool {
        self.0
            .compare_exchange(
                Self::LOADING,
                Self::PUBLISHED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    /// Revokes the right to publish. `true` means the load's results will never
    /// be published; `false` means the worker claimed it first.
    fn abandon(&self) -> bool {
        self.0
            .compare_exchange(
                Self::LOADING,
                Self::ABANDONED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }
}

impl LuaWorker {
    /// Starts the worker and waits for its script to finish loading, so a
    /// script error is reported at startup, keybinds are published before the
    /// event tap can see a keypress, and a broken script still leaves a working
    /// (empty) runtime behind.
    ///
    /// The wait ends on either of two events: the load finishing, or `cancel`
    /// reaching [`Phase::Stopping`]. In the second case the load is abandoned —
    /// nothing it produces is published, not even if it finishes later — and
    /// the worker thread is left to [`Drop`], which detaches after a bounded
    /// grace period. A script that never finishes loading therefore delays
    /// neither startup nor shutdown.
    ///
    /// `revision` is the script state store's stamp, shared with the ECS
    /// resource that owns the store; `cancel` is the session lifecycle whose
    /// stop signal also unblocks the script-state IPC path.
    pub fn spawn(source: LuaSource, revision: ScriptStateRevision, cancel: Lifecycle) -> Self {
        let (to_lua, from_main) = unbounded();
        let (to_main, outbox) = unbounded();
        let (world_tx, world_queries) = unbounded();
        let (store_tx, store_queries) = unbounded();
        let (ready_tx, ready) = bounded(1);
        let has_handlers = Arc::new(AtomicBool::new(false));
        let built_config = Arc::new(Mutex::new(None));
        let handshake = Arc::new(Handshake::new());

        let thread = {
            let has_handlers = Arc::clone(&has_handlers);
            let built_config = Arc::clone(&built_config);
            let handshake = Arc::clone(&handshake);
            std::thread::Builder::new()
                .name("spool-lua".to_string())
                .spawn(move || {
                    run(
                        &source,
                        &from_main,
                        &to_main,
                        &world_tx,
                        &store_tx,
                        &has_handlers,
                        &built_config,
                        &revision,
                        &ready_tx,
                        &handshake,
                    );
                })
                .expect("spawning the Lua worker thread")
        };

        // Poll rather than block, so a stop signal arriving while the script
        // is still loading can end the wait. A closed `ready` means the thread
        // died before finishing the load, which `run` only does after logging
        // why — the same case `recv_blocking` used to report.
        loop {
            match ready.try_recv() {
                Ok(()) | Err(TryRecvError::Closed) => break,
                Err(TryRecvError::Empty) => {}
            }
            if cancel.phase() == Phase::Stopping && handshake.abandon() {
                warn!(
                    "Abandoning the Lua script load: the session is stopping while the script is \
                     still loading; nothing it builds will be published"
                );
                break;
            }
            std::thread::sleep(SHUTDOWN_POLL);
        }

        Self {
            to_lua,
            outbox,
            world_queries,
            store_queries,
            has_handlers,
            built_config,
            thread: Some(thread),
        }
    }

    /// The `Config` the loaded script declared via `spool.setup{...}`, or
    /// `None` if it never called it, or if its load was abandoned because the
    /// session stopped first. Safe to read as soon as [`spawn`] returns.
    ///
    /// [`spawn`]: LuaWorker::spawn
    pub fn built_config(&self) -> Option<Config> {
        self.built_config
            .lock()
            .expect("the Lua worker never panics while holding this")
            .clone()
    }

    /// Whether the loaded script registered any `spool.on` handler.
    pub(super) fn has_event_handlers(&self) -> bool {
        self.has_handlers.load(Ordering::Relaxed)
    }

    /// Queues events for dispatch. Never blocks; a send only fails once the
    /// worker is gone.
    pub(super) fn send_events(&self, events: Vec<LuaEvent>) {
        let _ = self.to_lua.try_send(ToLua::Events(events));
    }

    /// Queues keybind callbacks for dispatch.
    pub(super) fn send_binds(&self, ids: Vec<u32>) {
        let _ = self.to_lua.try_send(ToLua::Binds { ids });
    }

    /// Asks the worker to rebuild itself from `path`.
    pub(super) fn send_reload(&self, path: PathBuf) {
        let _ = self.to_lua.try_send(ToLua::Reload(path));
    }

    /// A bounded batch of side effects pending at entry; later effects wait
    /// for the next main-thread pass.
    pub(super) fn drain_outbox(&self) -> impl Iterator<Item = FromLua> + '_ {
        drain_main_batch(&self.outbox)
    }

    /// The `spool.query*` and window-set calls currently waiting on the world.
    pub(super) fn pending_world_queries(&self) -> impl Iterator<Item = WorldRequest> + '_ {
        drain_main_batch(&self.world_queries)
    }

    /// The `spool.state` calls currently waiting on the store.
    pub(super) fn pending_store_queries(&self) -> impl Iterator<Item = StoreRequest> + '_ {
        drain_main_batch(&self.store_queries)
    }
}

fn drain_main_batch<T>(receiver: &Receiver<T>) -> impl Iterator<Item = T> + '_ {
    let count = receiver.len().min(MAIN_BATCH_LIMIT);
    let mut remaining = count;
    let started = Instant::now();
    std::iter::from_fn(move || {
        // Check before receiving so an exhausted budget never discards a
        // request. Always allow the first pending item to make progress.
        if remaining == 0 || (remaining < count && started.elapsed() >= MAIN_BATCH_BUDGET) {
            remaining = 0;
            return None;
        }
        remaining -= 1;
        let Ok(message) = receiver.try_recv() else {
            remaining = 0;
            return None;
        };
        Some(message)
    })
}

impl Drop for LuaWorker {
    fn drop(&mut self) {
        let _ = self.to_lua.try_send(ToLua::Shutdown);
        let Some(thread) = self.thread.take() else {
            return;
        };
        // Dropping the query receiver unblocks a handler waiting on a reply:
        // its sender dies with the queue, so `recv` errors instead of
        // waiting forever.
        let mut waited = Duration::ZERO;
        while !thread.is_finished() && waited < SHUTDOWN_GRACE {
            std::thread::sleep(SHUTDOWN_POLL);
            waited += SHUTDOWN_POLL;
        }
        if thread.is_finished() {
            let _ = thread.join();
        } else {
            warn!("Lua worker did not stop in time; detaching it");
        }
    }
}

/// Builds the runtime for `source`, falling back to an empty one (and
/// logging) if the script errors, so a later reload can still install a fix.
///
/// Publication is deliberately *not* done here: it belongs to [`run`], behind
/// the handshake, so a load the starter abandoned can never publish.
fn load(source: &LuaSource, world: &Rc<DispatchWorld>) -> LuaRuntime {
    match source {
        LuaSource::Path(path) => match LuaRuntime::from_file(path, world) {
            Ok(runtime) => {
                info!("Loaded Lua script {}", path.display());
                runtime
            }
            Err(err) => {
                warn!("Loading Lua script '{}': {err}", path.display());
                LuaRuntime::empty(world)
            }
        },
        #[cfg(test)]
        LuaSource::Inline(source) => LuaRuntime::from_source(source, world).unwrap_or_else(|err| {
            warn!("Loading inline Lua source: {err}");
            LuaRuntime::empty(world)
        }),
        // Waits on the gate first, so a test can hold a load open without
        // spinning a core in Lua.
        #[cfg(test)]
        LuaSource::Gated { gate, source } => {
            let _ = gate.recv_blocking();
            LuaRuntime::from_source(source, world).unwrap_or_else(|err| {
                warn!("Loading gated Lua source: {err}");
                LuaRuntime::empty(world)
            })
        }
    }
}

/// Rebuilds the runtime from `path`, committing only on success so a broken
/// edit never tears down the working setup.
///
/// The new runtime is handed back rather than written through a `&mut`: a
/// dispatch suspended mid-await still holds an `Rc` to the old one, so a reload
/// swaps what *subsequent* dispatches see and lets those in flight finish
/// against the interpreter they started on.
fn reload(
    path: &Path,
    world: &Rc<DispatchWorld>,
    to_main: &Sender<FromLua>,
    built_config: &Mutex<Option<Config>>,
) -> Option<LuaRuntime> {
    match LuaRuntime::from_file(path, world) {
        Ok(runtime) => {
            set_lua_keybinds(runtime.published_keybinds());
            set_lua_scrollbinds(runtime.published_scrollbinds());
            // Each successful script replaces the entire configuration.
            // Removing setup (or one of its sections) restores the defaults.
            publish_config(
                built_config,
                &runtime.built_config().cloned().unwrap_or_default(),
            );
            let _ = to_main.try_send(FromLua::ConfigChanged);
            info!("Reloaded Lua script {}", path.display());
            flash(
                to_main,
                "Lua reloaded".to_string(),
                Duration::from_millis(1500),
            );
            Some(runtime)
        }
        Err(err) => {
            error!("Reloading Lua script '{}': {err}", path.display());
            flash(to_main, format!("Lua error: {err}"), Duration::from_secs(4));
            None
        }
    }
}

/// Publishes the config a `spool.setup{...}` built, for the main thread to read.
fn publish_config(slot: &Mutex<Option<Config>>, config: &Config) {
    *slot
        .lock()
        .expect("the main thread never panics while holding this") = Some(config.clone());
}

/// Queues an on-screen message for the main thread to show.
fn flash(to_main: &Sender<FromLua>, message: String, duration: Duration) {
    let _ = to_main.try_send(FromLua::Flash { message, duration });
}

/// The worker thread itself: load, then dispatch whatever arrives until the
/// main thread goes away.
// One parameter per channel and per shared cell, all owned by `spawn`;
// bundling them into a struct would only move the same list elsewhere.
#[allow(clippy::too_many_arguments)]
fn run(
    source: &LuaSource,
    from_main: &Receiver<ToLua>,
    to_main: &Sender<FromLua>,
    world_queries: &Sender<WorldRequest>,
    store_queries: &Sender<StoreRequest>,
    has_handlers: &AtomicBool,
    built_config: &Mutex<Option<Config>>,
    revision: &ScriptStateRevision,
    ready: &Sender<()>,
    handshake: &Handshake,
) {
    let world = DispatchWorld::new(WorldAccess::new(
        world_queries.clone(),
        store_queries.clone(),
        Arc::clone(revision),
    ));
    let loaded = load(source, &world);
    // Every side effect of a load is published behind the handshake, so a
    // starter that has already given up cannot be raced into publishing:
    // whoever wins the `compare_exchange` is the only one that acts.
    if !handshake.claim() {
        return;
    }
    set_lua_keybinds(loaded.published_keybinds());
    set_lua_scrollbinds(loaded.published_scrollbinds());
    has_handlers.store(loaded.has_event_handlers(), Ordering::Relaxed);
    if let Some(config) = loaded.built_config() {
        publish_config(built_config, config);
    }
    let _ = ready.try_send(());

    // Behind an `Rc` so a reload can replace it without disturbing a dispatch
    // suspended mid-await, and behind a `RefCell` so the replacement is
    // visible afterward. The borrow is never held across an await.
    let current = RefCell::new(Rc::new(loaded));

    // One task per handler, all on this one thread: a handler parked on a
    // world read is not holding the interpreter, so the next one runs
    // instead of queueing behind it.
    let executor = LocalExecutor::new();
    block_on(executor.run(async {
        while let Ok(message) = from_main.recv().await {
            match message {
                ToLua::Events(events) => {
                    let runtime = Rc::clone(&current.borrow());
                    let batch = DispatchBatch::new();
                    for event in &events {
                        let Some((name, table)) = convert::event_table(runtime.lua(), event) else {
                            continue;
                        };
                        for entry in runtime.event_handlers(&name) {
                            if let Some(ref filter) = entry.filter {
                                match filter.call::<bool>(&table) {
                                    Ok(true) => {}
                                    Ok(false) => continue,
                                    Err(err) => {
                                        error!("lua event filter for '{name}': {err}");
                                        continue;
                                    }
                                }
                            }
                            let task = Task {
                                runtime: Rc::clone(&runtime),
                                current: &current,
                                batch: Rc::clone(&batch),
                                to_main: to_main.clone(),
                                has_handlers,
                            };
                            let (name, table, handler) =
                                (name.clone(), table.clone(), entry.handler.clone());
                            executor
                                .spawn(async move {
                                    task.runtime
                                        .dispatch_event(&name, &table, &handler, &task.batch)
                                        .await;
                                    task.finish();
                                })
                                .detach();
                        }
                    }
                }
                ToLua::Binds { ids } => {
                    let runtime = Rc::clone(&current.borrow());
                    let batch = DispatchBatch::new();
                    for id in ids {
                        let task = Task {
                            runtime: Rc::clone(&runtime),
                            current: &current,
                            batch: Rc::clone(&batch),
                            to_main: to_main.clone(),
                            has_handlers,
                        };
                        executor
                            .spawn(async move {
                                task.runtime.dispatch_bind(id, &task.batch).await;
                                task.finish();
                            })
                            .detach();
                    }
                }
                ToLua::Reload(path) => {
                    if let Some(rebuilt) = reload(&path, &world, to_main, built_config) {
                        *current.borrow_mut() = Rc::new(rebuilt);
                    }
                    has_handlers.store(current.borrow().has_event_handlers(), Ordering::Relaxed);
                }
                #[cfg(test)]
                ToLua::RegisteredBinds(reply) => {
                    let _ = reply.try_send(current.borrow().published_keybinds());
                }
                ToLua::Shutdown => break,
            }
        }
    }));
}

/// One dispatch's share of the worker: the interpreter it runs against, and the
/// way back to the main thread once it is done.
struct Task<'a> {
    runtime: Rc<LuaRuntime>,
    current: &'a RefCell<Rc<LuaRuntime>>,
    batch: Rc<DispatchBatch>,
    to_main: Sender<FromLua>,
    has_handlers: &'a AtomicBool,
}

impl Task<'_> {
    /// Puts what this dispatch queued on its way to the action bus.
    ///
    /// The outbox is shared, so a dispatch that finishes while another is
    /// suspended may carry that one's actions out with its own — every
    /// action still reaches the bus exactly once, in order, just not
    /// necessarily via the dispatch that queued it.
    fn finish(&self) {
        // Retired callbacks may finish their actions, but only the installed
        // interpreter can publish the event fast path's registration state.
        if Rc::ptr_eq(&self.runtime, &self.current.borrow()) {
            self.has_handlers
                .store(self.runtime.has_event_handlers(), Ordering::Relaxed);
        }
        let (actions, flashes) = self.runtime.drain_outbox();
        for action in actions {
            let _ = self.to_main.try_send(FromLua::Action(action));
        }
        for (message, duration) in flashes {
            flash(&self.to_main, message, duration);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::state::{SpoolActiveState, SpoolSpaceState, SpoolWindowState};
    use crate::lua::convert::WindowSpawnPayload;
    use spool_shared_types::state::SpaceKind;
    use spool_shared_types::windowset::LayoutOp;

    /// How long a test waits for the worker before calling it wedged. Generous:
    /// it only ever elapses on failure.
    const TIMEOUT: Duration = Duration::from_secs(5);

    thread_local! {
        /// The store behind the worker under test. Thread-local because each
        /// test runs on its own thread, so a test never sees another's writes.
        static STORE: std::cell::RefCell<TestStore> =
            std::cell::RefCell::new(TestStore::new(revision()));
    }

    fn worker(source: &str) -> LuaWorker {
        spawn_with_store(LuaSource::Inline(source.to_string()))
    }

    // The event tap registry is process-global and intentionally tracks the
    // newest daemon runtime. Concurrent unit-test workers must resolve IDs
    // against their own runtime, not whichever test published most recently.
    fn registered_binds(worker: &LuaWorker) -> Vec<super::super::runtime::LuaKeybind> {
        let (reply, response) = bounded(1);
        worker
            .to_lua
            .try_send(ToLua::RegisteredBinds(reply))
            .unwrap();
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Ok(binds) = response.try_recv() {
                return binds;
            }
            assert!(
                Instant::now() < deadline,
                "timed out reading worker bindings"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn send_binds(worker: &LuaWorker, positions: &[usize]) {
        let published = registered_binds(worker);
        worker.send_binds(
            positions
                .iter()
                .map(|position| published[position - 1].2)
                .collect(),
        );
    }

    #[test]
    fn concurrent_test_workers_resolve_their_own_registered_bindings() {
        let first = worker(
            r#"
            spool.bind("alt+a", function() spool.flash("first") end)
            spool.bind("alt+b", function() spool.flash("second") end)
        "#,
        );
        let _other = worker("");
        send_binds(&first, &[2]);
        assert_eq!(
            next_flash(&first, "the first worker's second binding"),
            "second"
        );
    }

    struct MainThreadChannels {
        worker: LuaWorker,
        effects: Sender<FromLua>,
        world: Sender<WorldRequest>,
        store: Sender<StoreRequest>,
    }

    impl MainThreadChannels {
        fn new() -> Self {
            let (effects, outbox) = unbounded();
            let (world, world_queries) = unbounded();
            let (store, store_queries) = unbounded();
            Self {
                worker: LuaWorker {
                    to_lua: unbounded().0,
                    outbox,
                    world_queries,
                    store_queries,
                    has_handlers: Arc::new(AtomicBool::new(false)),
                    built_config: Arc::new(Mutex::new(None)),
                    thread: None,
                },
                effects,
                world,
                store,
            }
        }
    }

    #[test]
    fn main_thread_batches_defer_new_messages_until_the_next_pass() {
        let channels = MainThreadChannels::new();
        channels
            .store
            .try_send(StoreRequest::Read {
                reply: bounded(1).0,
            })
            .unwrap();
        let mut requests = channels.worker.pending_store_queries();
        assert!(requests.next().is_some());
        channels
            .store
            .try_send(StoreRequest::Read {
                reply: bounded(1).0,
            })
            .unwrap();
        assert!(
            requests.next().is_none(),
            "new store request joined a live batch"
        );
        drop(requests);
        assert!(channels.worker.pending_store_queries().next().is_some());

        channels
            .world
            .try_send(WorldRequest::State {
                reply: bounded(1).0,
            })
            .unwrap();
        let mut requests = channels.worker.pending_world_queries();
        assert!(requests.next().is_some());
        channels
            .world
            .try_send(WorldRequest::State {
                reply: bounded(1).0,
            })
            .unwrap();
        assert!(
            requests.next().is_none(),
            "new world request joined a live batch"
        );
        drop(requests);
        assert!(channels.worker.pending_world_queries().next().is_some());

        channels.effects.try_send(FromLua::ConfigChanged).unwrap();
        let mut effects = channels.worker.drain_outbox();
        assert!(effects.next().is_some());
        channels.effects.try_send(FromLua::ConfigChanged).unwrap();
        assert!(effects.next().is_none(), "new effect joined a live batch");
        drop(effects);
        assert!(channels.worker.drain_outbox().next().is_some());
    }

    #[test]
    fn main_thread_store_pass_yields_without_losing_writes_or_replies() {
        use crate::ecs::script_state::ScriptStateStore;
        use spool_shared_types::script_value::ScriptValue;

        const REQUESTS: i64 = 1024;
        let channels = MainThreadChannels::new();
        let mut replies = Vec::new();
        for value in 0..REQUESTS {
            let (reply, response) = bounded(1);
            channels
                .store
                .try_send(StoreRequest::Write {
                    write: ScriptStateWrite::set("counter".to_string(), ScriptValue::Int(value)),
                    reply,
                })
                .unwrap();
            replies.push(response);
        }
        let mut world = bevy::prelude::World::new();
        world.insert_resource(channels.worker);
        world.insert_resource(ScriptStateStore::default());
        world
            .run_system_cached(super::super::serve_lua_store)
            .unwrap();
        let answered = replies.iter().filter(|reply| !reply.is_empty()).count();
        assert!(answered > 0, "each pass must make progress");
        assert!(
            answered <= 256,
            "one pass answered {answered} requests without yielding"
        );
        assert!(
            !channels.store.is_empty(),
            "remaining requests must stay queued"
        );

        for _ in 0..REQUESTS {
            if channels.store.is_empty() {
                break;
            }
            world
                .run_system_cached(super::super::serve_lua_store)
                .unwrap();
        }
        assert!(channels.store.is_empty());
        for reply in replies {
            assert_eq!(
                reply.try_recv().unwrap().unwrap(),
                WriteOutcome::Applied { changed: true }
            );
        }
        assert_eq!(
            world.resource::<ScriptStateStore>().state().get("counter"),
            Some(&ScriptValue::Int(REQUESTS - 1)),
            "writes must remain FIFO across passes"
        );
    }

    #[test]
    fn main_thread_batch_stops_before_receiving_after_its_time_budget() {
        let channels = MainThreadChannels::new();
        for message in ["first", "second", "third"] {
            channels
                .effects
                .try_send(FromLua::Flash {
                    message: message.to_string(),
                    duration: Duration::ZERO,
                })
                .unwrap();
        }
        let mut effects = channels.worker.drain_outbox();
        assert!(effects.next().is_some());
        std::thread::sleep(Duration::from_millis(8));
        assert!(effects.next().is_none(), "expired batch kept receiving");
        drop(effects);
        let mut remaining = Vec::new();
        for _ in 0..3 {
            if channels.effects.is_empty() {
                break;
            }
            for effect in channels.worker.drain_outbox() {
                let FromLua::Flash { message, .. } = effect else {
                    panic!("expected fixture flash");
                };
                remaining.push(message);
            }
        }
        assert_eq!(remaining, ["second", "third"]);
    }

    #[test]
    fn default_script_loads_bar_settings() {
        let worker = worker(crate::config::DEFAULT_LUA_SCRIPT);
        let config = worker.built_config().expect("default script calls setup");
        assert_eq!(
            config.bar_preferences(),
            crate::bar::BarPreferences::default()
        );
        assert_eq!(
            config.window_width_presets(),
            crate::config::default_window_width_presets()
        );
    }

    #[test]
    fn configuration_reload_is_atomic_and_removed_sections_reset() {
        let directory =
            std::env::temp_dir().join(format!("spool-bar-lua-reload-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let script = directory.join("init.lua");
        std::fs::write(&script, "spool.setup { bar = { show_workspace_labels = false }, options = { sliver_width = 9 } }").unwrap();
        let worker = LuaWorker::spawn(
            LuaSource::Path(script.clone()),
            revision(),
            Lifecycle::default(),
        );
        assert!(
            !worker
                .built_config()
                .unwrap()
                .bar_preferences()
                .show_workspace_labels
        );

        for invalid in [
            "spool.setup { bar = { corner_radius = 'invalid' } }",
            "spool.setup { bar = { toolbar_icon_scal = 0.8 } }",
            "spool.setup { bar = { show_workspace_labels = true } }; error('abort reload')",
            "spool.setup { swipe = { sensitivity = 0/0 }, options = { sliver_width = 99 } }",
        ] {
            std::fs::write(&script, invalid).unwrap();
            worker.send_reload(script.clone());
            let error = next_flash(&worker, "invalid configuration");
            assert!(error.starts_with("Lua error:"), "{invalid}: {error}");
            if invalid.contains("toolbar_icon_scal") {
                assert!(
                    error.contains("unknown field `toolbar_icon_scal`"),
                    "{error}"
                );
            }
            let config = worker.built_config().unwrap();
            assert!(!config.bar_preferences().show_workspace_labels);
            assert!((config.bar_preferences().toolbar_icon_scale - 0.62).abs() < f64::EPSILON);
            assert_eq!(config.sliver_width(), 9);
        }

        for source in [
            "spool.setup { options = { sliver_width = 11 } }",
            "spool.setup { bar = { show_workspace_labels = false } }",
            "-- setup removed",
        ] {
            let replacement = directory.join("init.lua.new");
            std::fs::write(&replacement, source).unwrap();
            std::fs::rename(replacement, &script).unwrap();
            worker.send_reload(script.clone());
            assert!(matches!(
                next_effect(&worker, "new config"),
                FromLua::ConfigChanged
            ));
            assert_eq!(next_flash(&worker, "reload notice"), "Lua reloaded");
            let config = worker.built_config().unwrap();
            if source.contains("false") {
                assert!(!config.bar_preferences().show_workspace_labels);
            } else {
                assert_eq!(
                    config.bar_preferences(),
                    crate::bar::BarPreferences::default()
                );
            }
            assert_eq!(
                config.sliver_width(),
                if source.contains("11") {
                    11
                } else {
                    Config::default().sliver_width()
                }
            );
        }
        drop(worker);
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// Spawns a worker with a fresh store behind it, wired to the stamp the
    /// worker watches.
    fn spawn_with_store(source: LuaSource) -> LuaWorker {
        let revision = revision();
        STORE.with_borrow_mut(|store| *store = TestStore::new(Arc::clone(&revision)));
        LuaWorker::spawn(source, revision, Lifecycle::default())
    }

    /// A revision stamp for a test that has no store behind it.
    fn revision() -> ScriptStateRevision {
        Arc::new(AtomicU64::new(0))
    }

    /// Answers everything currently waiting on the store, so a test about
    /// window sets does not have to care that the script also keeps state.
    fn serve_store(worker: &LuaWorker) {
        while let Ok(request) = worker.store_queries.try_recv() {
            STORE.with_borrow_mut(|store| store.answer(request));
        }
    }

    /// The next read of the world, serving the store meanwhile: a handler may
    /// well be waiting on its own state before it gets round to asking for this.
    fn next_world_request(worker: &LuaWorker, what: &str) -> WorldRequest {
        let deadline = std::time::Instant::now() + TIMEOUT;
        loop {
            serve_store(worker);
            if let Ok(request) = worker.world_queries.try_recv() {
                return request;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The main thread's side of the store: what reads are answered from and
    /// what writes land in, with the stamp the worker's cache watches.
    struct TestStore {
        state: ScriptState,
        revision: ScriptStateRevision,
    }

    impl TestStore {
        fn new(revision: ScriptStateRevision) -> Self {
            Self {
                state: ScriptState::default(),
                revision,
            }
        }

        /// Answers one request the way `serve_lua_store` does.
        fn answer(&mut self, request: StoreRequest) {
            match request {
                StoreRequest::Read { reply } => {
                    let _ = reply.try_send(Ok(self.state.clone()));
                }
                StoreRequest::Write { write, reply } => {
                    let outcome = self.state.apply(&write);
                    if matches!(outcome, Ok(WriteOutcome::Applied { changed: true })) {
                        self.revision.fetch_add(1, Ordering::Release);
                    }
                    let _ = reply.try_send(outcome);
                }
            }
        }
    }

    /// Serves the store while waiting for the next effect.
    fn serve_until_effect(worker: &LuaWorker, what: &str) -> FromLua {
        let deadline = std::time::Instant::now() + TIMEOUT;
        loop {
            serve_store(worker);
            if let Ok(request) = worker.world_queries.try_recv() {
                // Every dispatch is handed a window set now, whether or not the
                // handler touches it, so answering that is part of standing in
                // for the main thread rather than something a test opts into.
                match request {
                    WorldRequest::WindowSet { reply } => {
                        let _ = reply.try_send(Ok(Arc::new(test_window_set())));
                    }
                    WorldRequest::State { .. } => {
                        panic!("this test only expects store and window-set requests")
                    }
                }
                continue;
            }
            if let Ok(effect) = worker.outbox.try_recv() {
                return effect;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// A canned state document to answer round-trips with.
    fn test_state() -> SpoolQueryState {
        SpoolQueryState {
            version: 3,
            timestamp: 0,
            active: SpoolActiveState {
                focused_window_id: Some(7),
                focused_app_name: Some("Test App".to_string()),
                ..SpoolActiveState::default()
            },
            capabilities: spool_shared_types::state::SpaceCapabilities::default(),
            displays: Vec::new(),
            spaces: vec![SpoolSpaceState {
                space_id: 10,
                display_id: 1,
                ordinal: 0,
                kind: SpaceKind::User,
                visible: true,
                focused: true,
                windows: vec![SpoolWindowState {
                    window_id: 7,
                    bundle_id: "com.example.app".to_string(),
                    app_name: "Test App".to_string(),
                    title: "window".to_string(),
                    focused: true,
                    floating: false,
                    display_id: Some(1),
                    frame: None,
                    visible: true,
                }],
            }],
        }
    }

    /// The next side effect, or a panic naming what we were waiting for.
    ///
    /// Serves the store while it waits, because a handler that writes is
    /// blocked on the answer: waiting only on the outbox would be waiting on a
    /// handler that is waiting on us.
    fn next_effect(worker: &LuaWorker, what: &str) -> FromLua {
        serve_until_effect(worker, what)
    }

    fn next_flash(worker: &LuaWorker, what: &str) -> String {
        match next_effect(worker, what) {
            FromLua::Flash { message, .. } => message,
            FromLua::Action(action) => panic!("expected a flash, got {action:?}"),
            FromLua::ConfigChanged => panic!("expected a flash, got a config change"),
        }
    }

    #[test]
    fn bind_dispatch_reaches_the_outbox() {
        let worker = worker(r#"spool.bind("alt+b", spool.action.window.balance)"#);
        send_binds(&worker, &[1]);
        let FromLua::Action(action) = next_effect(&worker, "the bound action") else {
            panic!("expected an action");
        };
        assert!(
            matches!(action, Action::Window(crate::commands::Operation::Balance)),
            "expected a balance action, got {action:?}"
        );
    }

    /// The bare `reveal` function is registered as the configured-mode action,
    /// so binding it directly needs no wrapper; a Lua wrapper can still pass an
    /// explicit mode.
    #[test]
    fn reveal_binds_default_or_explicit_mode() {
        let default = worker(r#"spool.bind("alt+r", spool.action.window.reveal)"#);
        send_binds(&default, &[1]);
        let FromLua::Action(action) = next_effect(&default, "the bound reveal") else {
            panic!("expected an action");
        };
        assert_eq!(
            action,
            Action::Window(crate::commands::Operation::Reveal { mode: None }),
            "binding the bare function must use the configured mode"
        );

        let explicit =
            worker(r#"spool.bind("alt+r", function() spool.action.window.reveal("center") end)"#);
        send_binds(&explicit, &[1]);
        let FromLua::Action(action) = next_effect(&explicit, "the bound explicit reveal") else {
            panic!("expected an action");
        };
        assert_eq!(
            action,
            Action::Window(crate::commands::Operation::Reveal {
                mode: Some(crate::position::PositionMode::Center),
            }),
            "a wrapper passes its mode through"
        );
    }

    #[test]
    fn invalid_flash_durations_cannot_panic_the_main_thread() {
        use crate::ecs::{FlashMessage, SpawnCommandsExt, Timeout};

        let worker = worker(
            r#"
            spool.bind("alt+f", function()
                for _, duration in ipairs({ -1, 0/0, math.huge, -math.huge, 1e30 }) do
                    pcall(spool.flash, "invalid", duration)
                end
                spool.flash("valid", 0)
            end)
            "#,
        );
        send_binds(&worker, &[1]);
        let FromLua::Flash { message, duration } = next_effect(&worker, "the valid flash") else {
            panic!("expected a flash");
        };
        let mut world = bevy::ecs::world::World::new();
        world.commands().flash_message(message, duration);
        world.flush();
        let (message, timeout) = world
            .query::<(&FlashMessage, &Timeout)>()
            .single(&world)
            .unwrap();
        assert_eq!(message.0, "valid");
        assert_eq!(timeout.timer.duration(), Duration::ZERO);
        assert!(worker.outbox.try_recv().is_err());
    }

    #[test]
    fn event_dispatch_reaches_the_outbox() {
        let worker = worker(r#"spool.on("space_changed", function(e) spool.flash(e.type) end)"#);
        assert!(worker.has_event_handlers());
        worker.send_events(vec![LuaEvent::SpaceChanged]);
        assert_eq!(next_flash(&worker, "the event flash"), "space_changed");
    }

    #[test]
    fn query_round_trip_is_served_by_the_host() {
        let worker = worker(
            r#"
            spool.bind("alt+q", function()
              spool.flash(spool.query_active().focused_app_name)
            end)
            "#,
        );
        send_binds(&worker, &[1]);

        // Every dispatch is handed a window set before the handler runs, so that
        // is the first thing to arrive whether or not the handler wants one.
        serve_window_set(&worker);
        let request = next_world_request(&worker, "the world");
        request.answer(Ok(Arc::new(test_state())));

        assert_eq!(next_flash(&worker, "the queried app name"), "Test App");
    }

    #[test]
    fn two_queries_in_one_dispatch_cost_one_round_trip() {
        let worker = worker(
            r#"
            spool.bind("alt+q", function()
              spool.query_active()
              spool.query_on_screen()
              spool.flash("done")
            end)
            "#,
        );
        send_binds(&worker, &[1]);

        serve_window_set(&worker);
        next_world_request(&worker, "the first query").answer(Ok(Arc::new(test_state())));
        assert_eq!(next_flash(&worker, "the handler to finish"), "done");
        assert!(
            worker.world_queries.try_recv().is_err(),
            "the second query should have been served from the cached extraction"
        );
    }

    #[test]
    fn a_dropped_reply_channel_errors_the_handler_not_the_worker() {
        let worker = worker(
            r#"
            spool.bind("alt+q", function() spool.query_active() end)
            spool.bind("alt+b", spool.action.window.balance)
            "#,
        );
        send_binds(&worker, &[1]);
        // Drop the request without answering, as a shutdown would.
        drop(next_world_request(&worker, "the world"));

        // The handler's error is not the worker's: it is still dispatching.
        send_binds(&worker, &[2]);
        let FromLua::Action(action) = next_effect(&worker, "the next bind") else {
            panic!("expected an action");
        };
        assert!(matches!(
            action,
            Action::Window(crate::commands::Operation::Balance)
        ));
    }

    #[test]
    fn reload_failure_keeps_the_old_runtime() {
        let directory = std::env::temp_dir().join("spool-lua-worker-reload-failure");
        std::fs::create_dir_all(&directory).unwrap();
        let script = directory.join("init.lua");
        std::fs::write(
            &script,
            r#"spool.bind("alt+b", spool.action.window.balance)"#,
        )
        .unwrap();

        let worker = LuaWorker::spawn(
            LuaSource::Path(script.clone()),
            revision(),
            Lifecycle::default(),
        );
        let published = registered_binds(&worker);
        std::fs::write(
            &script,
            r#"spool.bind("alt+b", spool.action.quit); error("broken reload")"#,
        )
        .unwrap();
        worker.send_reload(script.clone());
        assert!(
            next_flash(&worker, "the reload error").starts_with("Lua error:"),
            "a broken script should be reported"
        );

        assert_eq!(registered_binds(&worker), published);
        // ...and the bind registered by the working script still dispatches.
        worker.send_binds(vec![published[0].2]);
        assert!(matches!(
            next_effect(&worker, "the surviving bind"),
            FromLua::Action(Action::Window(crate::commands::Operation::Balance))
        ));

        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn a_keypress_queued_before_reload_cannot_run_a_replacement_binding() {
        let directory = std::env::temp_dir().join(format!(
            "spool-lua-worker-stale-bind-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let _cleanup = scopeguard::guard(directory.clone(), |path| {
            let _ = std::fs::remove_dir_all(path);
        });
        let script = directory.join("init.lua");
        let worker = worker(r#"spool.bind("alt+a", spool.action.window.focus_west)"#);
        let old_id = registered_binds(&worker)[0].2;

        std::fs::write(
            &script,
            r#"
            spool.bind("alt+b", spool.action.window.balance)
            spool.bind("alt+c", spool.action.window.focus_east)
            "#,
        )
        .unwrap();
        worker.send_reload(script);
        assert!(matches!(
            next_effect(&worker, "the configuration reset"),
            FromLua::ConfigChanged
        ));
        assert_eq!(next_flash(&worker, "the reload notice"), "Lua reloaded");

        let new_id = registered_binds(&worker)[1].2;
        // The event tap captured old_id before the reload, but the main
        // thread only forwarded that queued event after the reload committed.
        worker.send_binds(vec![old_id, new_id]);
        let FromLua::Action(action) = next_effect(&worker, "the current binding") else {
            panic!("expected the current binding's action");
        };
        assert!(
            matches!(
                action,
                Action::Window(crate::commands::Operation::Focus(
                    crate::commands::Direction::East
                ))
            ),
            "a stale keypress must not dispatch a replacement callback: {action:?}"
        );
    }

    #[test]
    fn reload_republishes_handlers() {
        let directory = std::env::temp_dir().join("spool-lua-worker-reload-success");
        std::fs::create_dir_all(&directory).unwrap();
        let script = directory.join("init.lua");
        std::fs::write(
            &script,
            r#"spool.bind("alt+b", spool.action.window.balance)"#,
        )
        .unwrap();

        let worker = LuaWorker::spawn(
            LuaSource::Path(script.clone()),
            revision(),
            Lifecycle::default(),
        );
        assert!(!worker.has_event_handlers(), "no spool.on handlers yet");

        std::fs::write(
            &script,
            r#"spool.on("space_changed", function(e) spool.flash("reloaded") end)"#,
        )
        .unwrap();
        worker.send_reload(script.clone());
        assert!(matches!(
            next_effect(&worker, "the configuration reset"),
            FromLua::ConfigChanged
        ));
        assert_eq!(next_flash(&worker, "the reload notice"), "Lua reloaded");
        assert!(
            worker.has_event_handlers(),
            "the reloaded script's handler should be visible to the fast path"
        );

        worker.send_events(vec![LuaEvent::SpaceChanged]);
        assert_eq!(next_flash(&worker, "the new handler"), "reloaded");

        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn retired_callback_cannot_replace_reloaded_handler_availability() {
        for new_has_handlers in [true, false] {
            let directory = std::env::temp_dir().join(format!(
                "spool-retired-callback-{}-{new_has_handlers}",
                std::process::id()
            ));
            std::fs::create_dir_all(&directory).unwrap();
            let script = directory.join("init.lua");
            let old_handler = if new_has_handlers {
                ""
            } else {
                r#"spool.on("space_changed", function() end)"#
            };
            let worker = worker(&format!(
                r#"
                {old_handler}
                spool.bind("alt+a", function()
                    spool.query_active()
                    spool.flash("retired callback finished")
                end)
                "#
            ));
            send_binds(&worker, &[1]);
            serve_window_set(&worker);
            let parked = next_world_request(&worker, "the old callback's query");

            std::fs::write(
                &script,
                if new_has_handlers {
                    r#"spool.on("space_changed", function() end)"#
                } else {
                    "-- no event handlers"
                },
            )
            .unwrap();
            worker.send_reload(script);
            assert!(matches!(
                next_effect(&worker, "the configuration reset"),
                FromLua::ConfigChanged
            ));
            assert_eq!(next_flash(&worker, "the reload notice"), "Lua reloaded");

            parked.answer(Ok(Arc::new(test_state())));
            assert_eq!(
                next_flash(&worker, "the old callback"),
                "retired callback finished"
            );
            // Joining the worker waits for the whole completion, including
            // publication after the flash, without a timing-dependent sleep.
            let availability = Arc::clone(&worker.has_handlers);
            drop(worker);
            assert_eq!(
                availability.load(Ordering::Relaxed),
                new_has_handlers,
                "only the installed runtime owns event-handler availability"
            );
            std::fs::remove_dir_all(directory).unwrap();
        }
    }

    /// The canned layout with its window on one Space.
    fn test_window_set() -> WindowSet {
        use spool_shared_types::state::Frame;
        use spool_shared_types::windowset::{ColumnSet, DisplaySet, WindowRec, WorkspaceSet};

        let window = WindowRec {
            id: 7,
            app_name: "Test App".to_string(),
            bundle_id: "com.example.app".to_string(),
            title: "window".to_string(),
            frame: None,
            floating: false,
            visible: true,
            focused: true,
        };
        WindowSet::new(
            vec![DisplaySet {
                id: 1,
                frame: Frame {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
                screen_area: Frame {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
                active: true,
                workspaces: Arc::new(vec![WorkspaceSet {
                    space_id: 1,
                    ordinal: 0,
                    active: true,
                    columns: Arc::new(vec![ColumnSet::single(window, 1.0)]),
                    floating: Arc::new(Vec::new()),
                }]),
            }],
            Some(7),
        )
        .with_snapshot(spool_shared_types::windowset::LayoutSnapshot {
            structures: std::collections::BTreeMap::new(),
            columns: [(7, (101, 0))].into(),
            session: [73; 16],
            windows: [(
                7,
                spool_shared_types::windowset::WindowIdentity {
                    entity: 41,
                    incarnation: 99,
                },
            )]
            .into(),
        })
    }

    /// Answers the next window-set request, or panics saying what arrived.
    fn serve_window_set(worker: &LuaWorker) {
        match next_world_request(worker, "the window set") {
            WorldRequest::WindowSet { reply } => {
                let _ = reply.try_send(Ok(Arc::new(test_window_set())));
            }
            WorldRequest::State { .. } => panic!("expected a window-set request"),
        }
    }

    #[test]
    fn script_state_survives_a_reload() {
        let directory = std::env::temp_dir().join("spool-lua-worker-state-reload");
        std::fs::create_dir_all(&directory).unwrap();
        let script = directory.join("init.lua");
        // Two scripts that share nothing but the store: the first writes, the
        // second reads. A Lua global could not carry a value across this.
        std::fs::write(
            &script,
            r#"spool.bind("alt+a", function() spool.state.set("counter", 41) end)"#,
        )
        .unwrap();

        let worker = spawn_with_store(LuaSource::Path(script.clone()));

        send_binds(&worker, &[1]);
        // Serving is what lets the write land; the flash is how we know the
        // handler got that far.
        std::fs::write(
            &script,
            r#"spool.bind("alt+b", function()
                 spool.flash("counter=" .. tostring(spool.state.get("counter")))
               end)"#,
        )
        .unwrap();
        worker.send_reload(script.clone());

        // The write is served along the way, before the reset and reload notice.
        assert!(matches!(
            serve_until_effect(&worker, "the configuration reset"),
            FromLua::ConfigChanged
        ));
        let FromLua::Flash { message, .. } = serve_until_effect(&worker, "the reload notice")
        else {
            panic!("expected the reload notice");
        };
        assert_eq!(message, "Lua reloaded");

        send_binds(&worker, &[1]);
        let FromLua::Flash { message, .. } = serve_until_effect(&worker, "the value read back")
        else {
            panic!("expected the flash the reloaded script sends");
        };
        assert_eq!(
            message, "counter=41",
            "a value written before the reload should still be there after it"
        );

        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn a_returned_window_set_commits_its_operations() {
        let worker =
            worker(r#"spool.bind("alt+f", function(ws) return ws:focus(ws:focused()) end)"#);
        send_binds(&worker, &[1]);
        serve_window_set(&worker);

        let FromLua::Action(action) = next_effect(&worker, "the layout action") else {
            panic!("expected an action");
        };
        let Action::Layout(ops) = action else {
            panic!("expected a layout action, got {action:?}");
        };
        assert_eq!(ops.ops, vec![LayoutOp::Focus(7)]);
        assert_eq!(ops.snapshot, test_window_set().plan().snapshot);
    }

    #[test]
    fn a_window_set_computed_but_not_returned_commits_nothing() {
        let worker = worker(
            r#"
            spool.bind("alt+f", function(ws)
              local unused = ws:focus(ws:focused()):view(2)
              spool.flash("discarded")
            end)
            "#,
        );
        send_binds(&worker, &[1]);
        serve_window_set(&worker);

        assert_eq!(next_flash(&worker, "the handler to finish"), "discarded");
        assert!(
            worker.outbox.try_recv().is_err(),
            "an unreturned window set should commit nothing"
        );
    }

    #[test]
    fn a_handler_that_raises_after_transforming_commits_nothing() {
        let worker = worker(
            r#"
            spool.bind("alt+f", function(ws)
              local pending = ws:focus(ws:focused())
              error("nope")
            end)
            spool.bind("alt+b", spool.action.window.balance)
            "#,
        );
        send_binds(&worker, &[1]);
        serve_window_set(&worker);

        // Nothing from the failed handler; the worker is still dispatching.
        send_binds(&worker, &[2]);
        assert!(matches!(
            next_effect(&worker, "the next bind"),
            FromLua::Action(Action::Window(crate::commands::Operation::Balance))
        ));
    }

    #[test]
    fn chained_transforms_commit_in_order() {
        let worker = worker(
            r#"
            spool.bind("alt+x", function(ws)
              return ws:focus(7):width(7, 0.75):shift(7, 2)
            end)
            "#,
        );
        send_binds(&worker, &[1]);
        serve_window_set(&worker);

        let FromLua::Action(Action::Layout(ops)) = next_effect(&worker, "the layout action") else {
            panic!("expected a layout action");
        };
        assert_eq!(ops.snapshot, test_window_set().plan().snapshot);
        assert_eq!(
            ops.ops,
            vec![
                LayoutOp::Focus(7),
                LayoutOp::SetWidth {
                    window: 7,
                    ratio: 0.75
                },
                LayoutOp::MoveToWorkspace {
                    window: 7,
                    space_id: 2,
                    follow: false
                },
            ]
        );
    }

    #[test]
    fn a_handler_that_ignores_the_window_set_never_fetches_one() {
        // Laziness is what keeps the window set affordable on hot events: it
        // costs a round-trip and reads every window title over the AX API.
        let worker = worker(r#"spool.bind("alt+b", spool.action.window.balance)"#);
        send_binds(&worker, &[1]);

        assert!(matches!(
            next_effect(&worker, "the bound action"),
            FromLua::Action(Action::Window(crate::commands::Operation::Balance))
        ));
        assert!(
            worker.world_queries.try_recv().is_err(),
            "a handler that never touches the window set should not ask for one"
        );
    }

    #[test]
    fn two_handlers_in_one_batch_share_one_window_set() {
        let worker = worker(
            r#"
            spool.bind("alt+a", function(ws) spool.flash(tostring(ws:focused())) end)
            spool.bind("alt+b", function(ws) spool.flash(tostring(ws:focused())) end)
            "#,
        );
        send_binds(&worker, &[1, 2]);
        serve_window_set(&worker);

        assert_eq!(next_flash(&worker, "the first handler"), "7");
        assert_eq!(next_flash(&worker, "the second handler"), "7");
        assert!(
            worker.world_queries.try_recv().is_err(),
            "the second handler should have reused the first fetch"
        );
    }

    /// A handler parked on a world read does not hold up the next one: it is
    /// left waiting on purpose while a second handler runs to completion.
    #[test]
    fn a_handler_waiting_on_the_world_does_not_hold_up_the_next_one() {
        let worker = worker(
            r#"
            spool.bind("alt+a", function()
              spool.flash(spool.query_active().focused_app_name)
            end)
            spool.bind("alt+b", function() spool.flash("second") end)
            "#,
        );
        send_binds(&worker, &[1, 2]);
        serve_window_set(&worker);

        // Taken but deliberately not answered: the first handler stays parked.
        let parked = next_world_request(&worker, "the state query");

        assert_eq!(
            next_flash(&worker, "the second handler"),
            "second",
            "the second handler should not be waiting on the first"
        );

        parked.answer(Ok(Arc::new(test_state())));
        assert_eq!(next_flash(&worker, "the first handler"), "Test App");
    }

    #[test]
    fn a_later_input_batch_does_not_join_an_older_pending_read() {
        let worker = worker(
            r#"
            spool.bind("alt+a", function()
                spool.flash("old:" .. spool.query_active().focused_app_name)
            end)
            spool.bind("alt+b", function()
                spool.flash("new:" .. spool.query_active().focused_app_name)
            end)
            "#,
        );
        send_binds(&worker, &[1]);
        serve_window_set(&worker);
        let parked = next_world_request(&worker, "the older batch's state");

        send_binds(&worker, &[2]);
        serve_window_set(&worker);
        let mut fresh = test_state();
        fresh.active.focused_app_name = Some("New App".to_string());
        next_world_request(&worker, "the newer batch's state").answer(Ok(Arc::new(fresh)));
        assert_eq!(next_flash(&worker, "the newer callback"), "new:New App");

        parked.answer(Ok(Arc::new(test_state())));
        assert_eq!(next_flash(&worker, "the older callback"), "old:Test App");
    }

    #[test]
    fn event_handlers_receive_the_event_then_the_window_set() {
        let worker = worker(
            r#"
            spool.on("space_changed", function(event, ws)
              spool.flash(event.type .. ":" .. tostring(ws:focused()))
            end)
            "#,
        );
        worker.send_events(vec![LuaEvent::SpaceChanged]);
        serve_window_set(&worker);
        assert_eq!(next_flash(&worker, "the event handler"), "space_changed:7");
    }

    #[test]
    fn a_captured_window_set_stays_the_snapshot_it_was() {
        // It is a value, not a view: a handler that keeps one sees what it saw,
        // and does not silently re-read the world later.
        let worker = worker(
            r#"
            escaped = nil
            spool.bind("alt+a", function(ws)
              escaped = ws
              spool.flash(tostring(ws:focused()))
            end)
            spool.bind("alt+b", function() spool.flash(tostring(escaped:focused())) end)
            "#,
        );
        send_binds(&worker, &[1]);
        serve_window_set(&worker);
        assert_eq!(next_flash(&worker, "the first handler"), "7");

        send_binds(&worker, &[2]);
        assert_eq!(next_flash(&worker, "the captured set"), "7");
        assert!(
            worker.world_queries.try_recv().is_err(),
            "reading a captured set should not go back to the world"
        );
    }

    #[test]
    fn dropping_the_handle_stops_the_thread() {
        let mut worker = worker("");
        let thread = worker.thread.take().expect("just spawned");
        drop(worker);
        let mut waited = Duration::ZERO;
        while !thread.is_finished() && waited < TIMEOUT {
            std::thread::sleep(SHUTDOWN_POLL);
            waited += SHUTDOWN_POLL;
        }
        assert!(
            thread.is_finished(),
            "the worker should stop with its handle"
        );
    }

    /// A script that never finishes loading must not keep `spawn` waiting once
    /// the session is stopping: the wait ends on the stop signal, and the
    /// worker thread is left to the bounded `Drop`, which detaches it rather
    /// than joining a load that will not end. This is what lets `main`'s
    /// `if lifecycle.phase() != Phase::Stopping` guard at `main.rs:158` skip
    /// `app.run()` and exit instead of hanging inside `setup_bevy_app`.
    #[test]
    fn a_load_that_never_finishes_is_abandoned_when_the_session_stops() {
        // Held for the whole test, so the load stays short of returning.
        let (gate, gate_receiver) = bounded::<()>(1);
        let cancel = Lifecycle::starting();
        let stopper = {
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(30));
                cancel.set(Phase::Stopping);
            })
        };

        let started = Instant::now();
        let worker = LuaWorker::spawn(
            LuaSource::Gated {
                gate: gate_receiver,
                source: "spool.setup { options = { sliver_width = 77 } }".to_string(),
            },
            revision(),
            cancel.clone(),
        );
        let waited = started.elapsed();
        assert!(
            waited >= Duration::from_millis(30),
            "spawn returned after {waited:?}, before the load could even have been held"
        );
        assert!(
            waited < Duration::from_secs(2),
            "spawn waited {waited:?} for a load that never finished"
        );
        stopper
            .join()
            .expect("the stopping thread should not panic");
        // The exact condition `main`'s guard reads before deciding to run the
        // event loop: the wait could only have ended here on the stop signal.
        assert_eq!(cancel.phase(), Phase::Stopping);
        // The guard `main` reads after `setup_bevy_app` returns also depends on
        // the stop being sticky: `set(Running)` on the way out of the startup
        // branch must not be able to revive the loop that was just skipped.
        cancel.set(Phase::Running);
        assert_eq!(
            cancel.phase(),
            Phase::Stopping,
            "a stop must be sticky for main's skip-`app.run` guard to hold"
        );
        assert!(
            worker.built_config().is_none(),
            "an abandoned load must publish no config"
        );
        // The process's exit bound: `Drop` gives up on the wedged thread after
        // its grace period rather than joining it.
        let dropped = Instant::now();
        drop(worker);
        assert!(
            dropped.elapsed() < Duration::from_secs(2),
            "dropping a worker with an abandoned load must be bounded"
        );
        // Releasing the gate afterwards lets the abandoned thread see the
        // abandoned claim and exit instead of parking for the process's life.
        drop(gate);
    }

    /// An abandoned load that then completes must still publish nothing: the
    /// publication right is claimed once, after `load` returns.
    #[test]
    fn a_load_that_finishes_after_abandonment_publishes_nothing() {
        let (gate, gate_receiver) = bounded::<()>(1);
        let cancel = Lifecycle::starting();
        cancel.set(Phase::Stopping);
        let worker = LuaWorker::spawn(
            LuaSource::Gated {
                gate: gate_receiver,
                source: "spool.setup { options = { sliver_width = 77 } }".to_string(),
            },
            revision(),
            cancel,
        );

        // Let the load finish now that `spawn` has already given up on it.
        gate.try_send(()).expect("the gate receiver is alive");
        let deadline = Instant::now() + Duration::from_millis(200);
        while !worker.thread.as_ref().expect("just spawned").is_finished() {
            assert!(
                worker.built_config().is_none(),
                "an abandoned load must publish no config"
            );
            assert!(
                Instant::now() < deadline,
                "the abandoned worker never noticed the abandoned claim"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            worker.built_config().is_none(),
            "a load that finished after abandonment must publish nothing"
        );
    }

    #[test]
    fn window_spawned_event_is_dispatched_to_lua() {
        let worker = worker(
            r#"
            spool.on("window_spawned", function(event, ws)
                spool.flash(event.type .. ":" .. tostring(event.window_id) .. ":" .. event.title .. ":" .. event.app_name)
            end)
        "#,
        );
        let event = LuaEvent::WindowSpawned(WindowSpawnPayload {
            window_id: 42,
            pid: 100,
            app_name: "Ghostty".into(),
            bundle_id: "com.mitchellh.ghostty".into(),
            title: "Terminal".into(),
            frame: spool_shared_types::state::Frame {
                x: 0,
                y: 0,
                width: 800,
                height: 600,
            },
            floating: false,
        });
        worker.send_events(vec![event]);
        assert_eq!(
            next_flash(&worker, "window_spawned"),
            "window_spawned:42:Terminal:Ghostty"
        );
    }

    #[test]
    fn filtered_window_spawned_event_only_fires_on_match() {
        let worker = worker(
            r#"
            spool.on("window_spawned", { bundle = "libreoffice" }, function(event, ws)
                spool.flash("matched:" .. event.app_name)
            end)
        "#,
        );
        let ghostty_event = LuaEvent::WindowSpawned(WindowSpawnPayload {
            window_id: 1,
            pid: 100,
            app_name: "Ghostty".into(),
            bundle_id: "com.mitchellh.ghostty".into(),
            title: "Terminal".into(),
            frame: spool_shared_types::state::Frame {
                x: 0,
                y: 0,
                width: 800,
                height: 600,
            },
            floating: false,
        });
        let libreoffice_event = LuaEvent::WindowSpawned(WindowSpawnPayload {
            window_id: 2,
            pid: 200,
            app_name: "LibreOffice".into(),
            bundle_id: "org.libreoffice.script".into(),
            title: "Document".into(),
            frame: spool_shared_types::state::Frame {
                x: 0,
                y: 0,
                width: 300,
                height: 300,
            },
            floating: false,
        });

        // Non-matching event should not trigger flash
        worker.send_events(vec![ghostty_event]);
        assert!(worker.outbox.try_recv().is_err());

        // Matching event should trigger flash
        worker.send_events(vec![libreoffice_event]);
        assert_eq!(
            next_flash(&worker, "libreoffice match"),
            "matched:LibreOffice"
        );
    }
}
