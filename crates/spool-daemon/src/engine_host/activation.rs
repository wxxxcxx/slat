use super::*;

/// One pointer-Space episode of refused stand-in clicks for a window.
#[derive(Debug, Clone)]
pub(super) struct PointerSpaceRefusal {
    /// The Visible Space under the pointer when the clicks happened.
    pub(super) space: SpaceId,
    /// How many clicks this episode absorbed.
    pub(super) count: u32,
    /// The most recent refusal reason, so the one aggregated line reports the
    /// last observed membership rather than the first.
    pub(super) reason: String,
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// The Activation Space invariant: a Window Activation is only allowed
    /// while the window's live Space membership intersects the Visible Spaces.
    ///
    /// Neither origin switches Space here. Directional navigation resolves
    /// inside the current Visible Space chain, so an invisible target means
    /// "no window found": refuse and diagnose. A pointer click operates on
    /// what is already visible. Commands that name an explicit target switch
    /// through `switch_space_target` / the follow path instead of this guard.
    pub(super) fn activate_in_visible_space(
        &mut self,
        window_id: WindowId,
        origin: ActivationSpaceOrigin,
    ) -> bool {
        let live_spaces = match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) if !spaces.is_empty() => spaces,
            Ok(Some(_)) => {
                self.report_activation_space_refusal(
                    window_id,
                    "live Space membership is an empty list".into(),
                );
                return false;
            }
            Ok(None) => {
                self.report_activation_space_refusal(
                    window_id,
                    "live Space membership is unavailable".into(),
                );
                return false;
            }
            Err(error) => {
                self.report_activation_space_refusal(window_id, error.to_string());
                return false;
            }
        };
        let visible = match self.visible_spaces() {
            Ok(spaces) => spaces
                .into_iter()
                .map(|(space, _)| space)
                .collect::<BTreeSet<_>>(),
            Err(error) => {
                self.report_error("Visible Space inventory unreadable", error);
                return false;
            }
        };
        if live_spaces.iter().any(|space| visible.contains(space)) {
            return self.activate_window(window_id);
        }
        let reason = match origin {
            ActivationSpaceOrigin::Pointer => {
                format!("window is outside every Visible Space {visible:?}")
            }
            ActivationSpaceOrigin::Command => format!(
                "window is outside every Visible Space {visible:?}; this activation never switches Spaces"
            ),
        };
        match (origin, self.engine.current_space()) {
            // A pointer click operates on what is already visible, so a hit on
            // a stand-in of another Space is expected during ordinary use. It
            // is aggregated per window and pointer Space instead of one Error
            // per click.
            (ActivationSpaceOrigin::Pointer, Some(pointer_space)) => {
                self.note_pointer_space_refusal(window_id, pointer_space, reason);
            }
            _ => self.report_activation_space_refusal(window_id, reason),
        }
        false
    }

    /// The caller already switched to `space`; never switch again. Only accept
    /// a live membership that still contains the confirmed Space.
    pub(super) fn verify_window_in_confirmed_space(
        &self,
        window_id: WindowId,
        space: SpaceId,
        context: &str,
    ) -> bool {
        match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) if spaces.contains(&space) => true,
            Ok(Some(spaces)) => {
                self.report_window_error(
                    context,
                    window_id,
                    format!(
                        "window is no longer in confirmed Space #{}: live {spaces:?}",
                        space.0
                    ),
                );
                false
            }
            Ok(None) => {
                self.report_window_error(
                    context,
                    window_id,
                    "live Space membership is unavailable".into(),
                );
                false
            }
            Err(error) => {
                self.report_window_error(context, window_id, error.to_string());
                false
            }
        }
    }

    pub(super) fn report_activation_space_refusal(&self, window_id: WindowId, reason: String) {
        self.report_activation_space_event(
            spool_domain::DiagnosticLevel::Error,
            "activation refused across a Space boundary",
            window_id,
            reason,
        );
    }

    fn report_activation_space_event(
        &self,
        level: spool_domain::DiagnosticLevel,
        message: &str,
        window_id: WindowId,
        reason: String,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert("reason".into(), reason);
        self.diagnostics.report(DiagnosticEvent::new(
            level,
            message,
            fields,
            BTreeMap::new(),
        ));
    }

    /// Record a pointer click the Space guard refused because the stand-in
    /// under the pointer belongs to another Space.
    ///
    /// This is ordinary use: the pointer's Space shows a different set of
    /// windows, and the click landed on a rectangle a stand-in of another
    /// Space still covers. Spool deliberately does not switch Spaces for it,
    /// so the click is refused. One episode is one window in one pointer
    /// Space; repeated refusals are counted and written once, as a `Notice`,
    /// when the episode ends: the Space changes, the same window is next
    /// refused in a different Space, or the host stops.
    pub(super) fn note_pointer_space_refusal(
        &mut self,
        window_id: WindowId,
        space: SpaceId,
        reason: String,
    ) {
        let same_episode = self
            .pointer_space_refusals
            .get(&window_id)
            .is_some_and(|entry| entry.space == space);
        if same_episode {
            if let Some(entry) = self.pointer_space_refusals.get_mut(&window_id) {
                entry.count += 1;
                entry.reason = reason;
            }
            return;
        }
        if let Some(previous) = self.pointer_space_refusals.remove(&window_id) {
            self.report_pointer_space_refusal_episode(window_id, &previous);
        }
        self.pointer_space_refusals.insert(
            window_id,
            PointerSpaceRefusal {
                space,
                count: 1,
                reason,
            },
        );
    }

    /// End every open episode and write its one aggregated line. Called when
    /// the user's Space changes and when the host stops; an episode also ends
    /// lazily when the same window is next refused in a different Space.
    pub(super) fn flush_pointer_space_refusals(&mut self) {
        let ended = std::mem::take(&mut self.pointer_space_refusals);
        for (window_id, entry) in ended {
            self.report_pointer_space_refusal_episode(window_id, &entry);
        }
    }

    fn report_pointer_space_refusal_episode(
        &self,
        window_id: WindowId,
        entry: &PointerSpaceRefusal,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert("pointerSpace".into(), entry.space.0.to_string());
        fields.insert("count".into(), entry.count.to_string());
        fields.insert("reason".into(), entry.reason.clone());
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "pointer click refused across a Space boundary",
            fields,
            BTreeMap::new(),
        ));
    }
}
