use super::*;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(super) fn current_managed_live_windows(
        &self,
        space: slat_platform_api::legacy::SpaceId,
        display: &DisplayInfo,
        inventory: &[DisplayInfo],
    ) -> Result<Vec<slat_platform_api::legacy::LiveWindow>, String> {
        let candidates = self.display_window_candidates(display)?;
        let bounds = candidates
            .iter()
            .map(|window| (window.id, window.cg_bounds))
            .collect::<HashMap<_, _>>();
        let window_ids = candidates
            .iter()
            .map(|window| window.id)
            .collect::<Vec<_>>();
        let mut live_windows = Vec::new();
        for (window_id, live) in self.desktop.live_windows(&window_ids) {
            if self.is_vanished_surface(window_id) {
                continue;
            }
            let live = match live {
                Ok(Some(live)) => live,
                Ok(None) => continue,
                Err(error) => {
                    self.report_window_error(
                        "window fact unreadable",
                        window_id,
                        error.to_string(),
                    );
                    continue;
                }
            };
            if !live.is_layout_writable() {
                continue;
            }
            if self.window_belongs_to_visible_space(
                window_id,
                bounds.get(&window_id).copied().flatten(),
                display,
                inventory,
                space,
            ) {
                live_windows.push(live);
            }
        }
        Ok(live_windows)
    }

    /// The §2.1 adoption decision for one window.
    ///
    /// Live Space membership decides, and only for exactly one Visible Space.
    /// Geometry is the fallback when membership cannot be read (ADR-0032:
    /// unreadable is not "nonexistent"), and then only the display with the
    /// largest overlap may adopt, so the fallback cannot put the same window in
    /// two chains.
    fn window_belongs_to_visible_space(
        &self,
        window_id: WindowId,
        bounds: Option<Rect>,
        display: &DisplayInfo,
        inventory: &[DisplayInfo],
        space: slat_platform_api::legacy::SpaceId,
    ) -> bool {
        match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) => {
                match slat_platform_api::legacy::visible_space_for_window(inventory, &spaces) {
                    Some(target) => target == space,
                    None => {
                        // A window on a native fullscreen Space is excluded by
                        // design (spec §6.2), not a surprise: diagnosing it as an
                        // unmanaged window would warn on every fullscreen pass.
                        if !spaces.iter().any(|space| {
                            slat_platform_api::legacy::space_is_fullscreen(inventory, *space)
                        }) {
                            self.report_invisible_space_window(window_id, &spaces);
                        }
                        false
                    }
                }
            }
            Ok(None) => self.geometry_claims_window(
                window_id,
                bounds,
                display,
                inventory,
                "no Space membership reported",
            ),
            Err(error) => self.geometry_claims_window(
                window_id,
                bounds,
                display,
                inventory,
                &error.to_string(),
            ),
        }
    }

    /// Whether display geometry makes `display` the hint for an unreadable
    /// membership read, and the diagnostic that says this was a fallback.
    fn geometry_claims_window(
        &self,
        window_id: WindowId,
        bounds: Option<Rect>,
        display: &DisplayInfo,
        inventory: &[DisplayInfo],
        reason: &str,
    ) -> bool {
        let hint = slat_platform_api::legacy::geometry_hint_display(inventory, bounds);
        let claims = hint.is_none_or(|hint| hint.id == display.id);
        if claims {
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), window_id.0.to_string());
            fields.insert("reason".into(), reason.into());
            fields.insert("fallback".into(), "display geometry".into());
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                slat_platform_api::legacy::DiagnosticLevel::Notice,
                "window Space membership unreadable",
                fields,
                BTreeMap::new(),
            ));
        }
        claims
    }

    pub(super) fn report_invisible_space_window(
        &self,
        window_id: WindowId,
        spaces: &[slat_platform_api::legacy::SpaceId],
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert(
            "spaces".into(),
            spaces
                .iter()
                .map(|space| space.0.to_string())
                .collect::<Vec<_>>()
                .join(","),
        );
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            slat_platform_api::legacy::DiagnosticLevel::Notice,
            "window on a Space that is not visible",
            fields,
            BTreeMap::new(),
        ));
    }

    /// Normal-layer, on-screen windows the platform reports for `display`.
    ///
    /// The platform filters by CG-bounds intersection, not by Space ownership
    /// (spec §2.1), so this list is a candidate set only.
    fn display_window_candidates(&self, display: &DisplayInfo) -> Result<Vec<Window>, String> {
        let windows = self
            .desktop
            .windows(
                WindowFilterOptions::on_screen_any_window(),
                Some(&display.id),
            )
            .map_err(|error| error.to_string())?;
        let mut seen = BTreeSet::new();
        Ok(windows
            .into_iter()
            .filter(|window| {
                window.layer == WindowLayer::Normal
                    && crate::debug_seam::system_probe_allows_window(window)
                    && seen.insert(window.id)
            })
            .collect())
    }

    pub(super) fn display_live_windows(
        &self,
        display: &DisplayInfo,
        required_space: Option<slat_platform_api::legacy::SpaceId>,
        tolerate_window_errors: bool,
    ) -> Result<Vec<slat_platform_api::legacy::LiveWindow>, String> {
        let window_ids = self
            .display_window_candidates(display)?
            .into_iter()
            .map(|window| window.id)
            .collect::<Vec<_>>();
        let mut live_windows = Vec::new();
        for (window_id, live) in self.desktop.live_windows(&window_ids) {
            if self.is_vanished_surface(window_id) {
                continue;
            }
            let live = match live {
                Ok(Some(live)) => live,
                Ok(None) => continue,
                Err(error) if tolerate_window_errors => {
                    self.report_window_error(
                        "window fact unreadable",
                        window_id,
                        error.to_string(),
                    );
                    continue;
                }
                Err(error) => return Err(error.to_string()),
            };
            if !live.is_layout_writable() {
                continue;
            }
            if let Some(space) = required_space {
                let belongs = match self.desktop.spaces_of_window(window_id) {
                    Ok(Some(spaces)) => spaces.contains(&space),
                    Ok(None) => false,
                    Err(error) if tolerate_window_errors => {
                        self.report_window_error(
                            "window Space membership unreadable",
                            window_id,
                            error.to_string(),
                        );
                        false
                    }
                    Err(error) => return Err(error.to_string()),
                };
                if !belongs {
                    continue;
                }
            }
            live_windows.push(live);
        }
        Ok(live_windows)
    }
}
