use super::*;
use slat_platform_api::legacy::{LogicalWindowId, RuleDecisionLedger};

/// One bounded move-retry episode (Q9). Copied out of the ledger for reads;
/// mutations go through [`RuleLedgers`]' verbs so the map stays private.
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::engine_host) struct RuleMoveAttempt {
    /// The window's source Space, recorded when the rule first deferred or
    /// dispatched. A different Space at commit time means the user moved the
    /// window and the rule gives up (ADR-0032).
    pub(in crate::engine_host) source_space: Option<SpaceId>,
    /// The container the window occupied when the attempt started. Only a
    /// layer change counts as a user override; Tiling node ids move when
    /// neighbours leave the chain.
    pub(in crate::engine_host) container: Option<ContainerId>,
    /// The Space the platform write targeted, frozen at dispatch so a later
    /// Space reorder cannot change what the readback is compared against.
    pub(in crate::engine_host) target_space: Option<SpaceId>,
    /// Reconcile ticks this episode has spent without progress. Every failed
    /// tick spends one, so a decision can never wait forever (Q9).
    pub(in crate::engine_host) attempts: u8,
    /// Whether `move_windows_to_space` was already dispatched. Retries only
    /// read membership; they never re-send the write.
    pub(in crate::engine_host) dispatched: bool,
    /// The window was fullscreen when this attempt deferred. Leaving full
    /// screen moves the window from its dedicated fullscreen Space back to a
    /// user Space; that membership change is the transition the rule waited
    /// for, not a user move, so the origin is re-based instead of abandoned.
    pub(in crate::engine_host) deferred_fullscreen: bool,
}

/// The startup gate for one window: whether rule evaluation may proceed, or
/// a readable Space-membership read has to settle the adoption question
/// first (ADR-0032/ADR-0034).
pub(in crate::engine_host) enum StartupGate {
    /// Not a startup window, already proven adoptable, or rules do not adopt
    /// existing windows at all: evaluate now.
    Admit,
    /// A startup window whose baseline membership was unreadable. A readable
    /// current read that proves a visible Space marks it adoptable; a
    /// readable non-visible membership records terminal `NotAdopted`.
    ResolveMembership,
}

/// Session-level rule state: the decision ledger, the startup adoption
/// baseline, and the bounded move-retry bookkeeping (GLOSSARY: Rule
/// Decision, Rule Adoption, Rule Source).
///
/// Pure state — no ports. Desktop reads (live windows, Space membership,
/// visible Spaces) stay with [`EngineHost`]; the adoption boundary asks this
/// ledger which state a read has to resolve and records the outcome through
/// the marking verbs. Adding a rule-state field means extending this struct
/// and its verbs, not scattering another map across the rule modules.
pub(in crate::engine_host) struct RuleLedgers {
    /// Session-level rule decisions: one per window, never persisted.
    pub(in crate::engine_host) decisions: RuleDecisionLedger,
    /// Session-level pid -> first window observed. `firstWindowOfApp` is
    /// defined by observation order, not by Chain/Floating membership, so a
    /// window that later becomes ignored still counts (Q15). Deliberately
    /// never retained: a pid's first observation survives the window that
    /// made it.
    first_window_by_pid: BTreeMap<ProcessId, LogicalWindowId>,
    /// Whether windows that existed when the daemon started have been marked
    /// as not adopted. With `adoptExisting = false` they never enter the rule
    /// pipeline; the baseline supplies their terminal decisions.
    baseline_ready: bool,
    /// Windows the first readable inventory saw when the daemon started.
    ///
    /// This is not a Decision: `dump`/`explain` use it to label a rule
    /// verdict as `startup` or `new`. The startup adoption boundary itself
    /// lives in the `NotAdopted` decisions and [`Self::startup_adoptable`].
    startup_windows: BTreeSet<LogicalWindowId>,
    /// Startup windows whose live Space membership proved a currently visible
    /// Space during the baseline. A startup window missing from this set had
    /// an unreadable membership then; it may only be adopted after a later
    /// readable pass proves the same visibility.
    startup_adoptable: BTreeSet<LogicalWindowId>,
    /// One move episode per window: the Space the engine held it in when the
    /// platform move was dispatched, how many readback ticks it has waited,
    /// and whether the platform write already happened. Bounded retry turns a
    /// membership that never confirms into a terminal `Failed` (Q9).
    move_attempts: BTreeMap<LogicalWindowId, RuleMoveAttempt>,
}

impl RuleLedgers {
    pub(in crate::engine_host) fn new() -> Self {
        Self {
            decisions: RuleDecisionLedger::new(),
            first_window_by_pid: BTreeMap::new(),
            baseline_ready: false,
            startup_windows: BTreeSet::new(),
            startup_adoptable: BTreeSet::new(),
            move_attempts: BTreeMap::new(),
        }
    }

    /// Whether the startup baseline has been established. Rules wait for a
    /// readable pass instead of adopting windows they should leave alone.
    pub(in crate::engine_host) fn baseline_ready(&self) -> bool {
        self.baseline_ready
    }

    /// A new rule set restarts the baseline: the next readable inventory
    /// decides which windows existed before it took effect.
    pub(in crate::engine_host) fn reset_baseline(&mut self) {
        self.baseline_ready = false;
    }

    pub(in crate::engine_host) fn mark_baseline_ready(&mut self) {
        self.baseline_ready = true;
    }

    /// Record a window as present when the daemon started.
    pub(in crate::engine_host) fn arm_startup_window(&mut self, window_id: LogicalWindowId) {
        self.startup_windows.insert(window_id);
    }

    /// Whether the window existed when the daemon started (Rule Source).
    pub(in crate::engine_host) fn is_startup_window(&self, window_id: LogicalWindowId) -> bool {
        self.startup_windows.contains(&window_id)
    }

    /// Record that a readable pass proved the startup window sits on a
    /// currently visible Space, clearing it for rule evaluation.
    pub(in crate::engine_host) fn mark_startup_adoptable(&mut self, window_id: LogicalWindowId) {
        self.startup_adoptable.insert(window_id);
    }

    /// Which state a readable pass has to resolve before evaluating this
    /// window's rules.
    pub(in crate::engine_host) fn startup_gate(
        &self,
        adopt_existing: bool,
        window_id: LogicalWindowId,
    ) -> StartupGate {
        if !adopt_existing
            || !self.startup_windows.contains(&window_id)
            || self.startup_adoptable.contains(&window_id)
        {
            return StartupGate::Admit;
        }
        StartupGate::ResolveMembership
    }

    /// Note the first window observed for a pid; returns whether `window_id`
    /// is that first window (`firstWindowOfApp`, Q15).
    pub(in crate::engine_host) fn note_first_window(
        &mut self,
        pid: ProcessId,
        window_id: LogicalWindowId,
    ) -> bool {
        let first = *self.first_window_by_pid.entry(pid).or_insert(window_id);
        first == window_id
    }

    /// The pid's first observed window, if any. Explain reads this without
    /// recording: an unobserved pid is "unknown", not a guess.
    pub(in crate::engine_host) fn first_window_for(
        &self,
        pid: ProcessId,
    ) -> Option<LogicalWindowId> {
        self.first_window_by_pid.get(&pid).copied()
    }

    /// Open a move episode for the window, creating the default one if
    /// absent. Mutations land through the returned handle.
    pub(in crate::engine_host) fn open_move_attempt(
        &mut self,
        window_id: LogicalWindowId,
    ) -> &mut RuleMoveAttempt {
        self.move_attempts.entry(window_id).or_default()
    }

    /// The window's move episode, if one is open.
    pub(in crate::engine_host) fn move_attempt(
        &self,
        window_id: LogicalWindowId,
    ) -> Option<RuleMoveAttempt> {
        self.move_attempts.get(&window_id).copied()
    }

    /// Mutate the open move episode without creating one.
    pub(in crate::engine_host) fn move_attempt_mut(
        &mut self,
        window_id: LogicalWindowId,
    ) -> Option<&mut RuleMoveAttempt> {
        self.move_attempts.get_mut(&window_id)
    }

    /// Record a freshly dispatched move episode.
    pub(in crate::engine_host) fn set_move_attempt(
        &mut self,
        window_id: LogicalWindowId,
        attempt: RuleMoveAttempt,
    ) {
        self.move_attempts.insert(window_id, attempt);
    }

    /// Close the window's move episode, returning it if one was open.
    pub(in crate::engine_host) fn take_move_attempt(
        &mut self,
        window_id: LogicalWindowId,
    ) -> Option<RuleMoveAttempt> {
        self.move_attempts.remove(&window_id)
    }

    /// Whether a dispatched rule move is waiting for membership readback. The
    /// membership reconciler must leave such a window in its source Space
    /// until the rule commits or its bounded retry fails.
    pub(in crate::engine_host) fn move_in_flight(&self, window_id: LogicalWindowId) -> bool {
        self.move_attempts
            .get(&window_id)
            .is_some_and(|attempt| attempt.dispatched)
    }

    /// Drop every per-window entry for one unpublished temporary logical
    /// window that was folded back into its original window.
    pub(in crate::engine_host) fn forget_window(&mut self, window_id: LogicalWindowId) {
        self.decisions.remove(window_id);
        self.startup_windows.remove(&window_id);
        self.startup_adoptable.remove(&window_id);
        self.move_attempts.remove(&window_id);
    }

    /// Drop every per-window entry for windows outside the open set. A
    /// window id can be reused after its window closes; dropping a stale
    /// startup id keeps `ruleSource` honest instead of labelling the new
    /// window as one that existed at startup. The pid map is deliberately
    /// not retained (Q15).
    pub(in crate::engine_host) fn retain_open(&mut self, open: &BTreeSet<LogicalWindowId>) {
        self.decisions.retain_open(open);
        self.startup_windows
            .retain(|window_id| open.contains(window_id));
        self.startup_adoptable
            .retain(|window_id| open.contains(window_id));
        self.move_attempts
            .retain(|window_id, _| open.contains(window_id));
    }
}
