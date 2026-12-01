use crate::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProbeCase {
    Env,
    Event,
    Ax,
    Desktop,
    Write,
    Capture,
    Input,
    InputSlotDrag,
    InputLatency,
    Profile,
    EngineLoop,
    Focus,
    Reconcile,
    Restore,
    Space,
    SpaceAnimation,
    WindowSpace,
    Display,
    DisplayMove,
    DisplayMoveRejection,
    FocusDisplay,
    Rules,
    RulesIgnore,
    RulesUndo,
    RulesDisabled,
    RulesAdopt,
}

impl ProbeCase {
    pub(crate) const ALL: [Self; 26] = [
        Self::Env,
        Self::Event,
        Self::Ax,
        Self::Desktop,
        Self::Write,
        Self::Capture,
        Self::Input,
        Self::InputSlotDrag,
        Self::InputLatency,
        Self::Profile,
        Self::EngineLoop,
        Self::Focus,
        Self::Reconcile,
        Self::Restore,
        Self::Space,
        Self::SpaceAnimation,
        Self::WindowSpace,
        Self::Display,
        Self::DisplayMove,
        Self::DisplayMoveRejection,
        Self::FocusDisplay,
        Self::Rules,
        Self::RulesIgnore,
        Self::RulesUndo,
        Self::RulesDisabled,
        Self::RulesAdopt,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Env => "RM-ENV-001",
            Self::Event => "RM-EVT-001",
            Self::Ax => "RM-AX-001",
            Self::Desktop => "RM-DESKTOP-001",
            Self::Write => "RM-WRITE-001",
            Self::Capture => "RM-CAPTURE-001",
            Self::Input => "RM-INPUT-001",
            Self::InputSlotDrag => "RM-INPUT-002",
            Self::InputLatency => "RM-PERF-002",
            Self::Profile => "RM-PROFILE-001",
            Self::EngineLoop => "RM-PERF-003",
            Self::Focus => "RM-FOCUS-001",
            Self::Reconcile => "RM-RECON-001",
            Self::Restore => "RM-RESTORE-001",
            Self::Space => "RM-SPACE-001",
            Self::SpaceAnimation => "RM-SPACE-003",
            Self::WindowSpace => "RM-SPACE-002",
            Self::Display => "RM-DISPLAY-001",
            Self::DisplayMove => "RM-DISPLAY-003",
            Self::DisplayMoveRejection => "RM-DISPLAY-004",
            Self::FocusDisplay => "RM-FOCUS-002",
            Self::Rules => "RM-RULES-001",
            Self::RulesIgnore => "RM-RULES-002",
            Self::RulesUndo => "RM-RULES-004",
            Self::RulesAdopt => "RM-RULES-005",
            Self::RulesDisabled => "RM-RULES-006",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.id() == value)
    }

    /// Whether the case puts a fixture on the desktop and therefore needs the
    /// canonical user Space first. `RM-AX-001` and `RM-DESKTOP-001` only read
    /// system facts, so they must not switch the user's Space.
    pub(crate) const fn prepares_user_space(self) -> bool {
        !matches!(self, Self::Env | Self::Ax | Self::Desktop)
    }

    /// Whether the case also needs a second user Space to move a window into.
    pub(crate) const fn needs_target_user_space(self) -> bool {
        matches!(self, Self::Rules | Self::RulesUndo | Self::RulesAdopt)
    }

    /// Whether the case asserts the per-Space Underlay contract.
    ///
    /// That contract's WindowServer hit tests only answer geometrically while
    /// this process is frontmost, and the fixture activates its helper before
    /// the case runs. `run_probe` therefore runs the contract before launching
    /// the helper, and the case functions no longer call it.
    pub(crate) const fn uses_underlay_contract(self) -> bool {
        matches!(
            self,
            Self::InputSlotDrag | Self::InputLatency | Self::Profile
        )
    }
}
/// Read-only or write Space topology requests used by the runner's preflight.
///
/// `State` is the runner preflight's evidence read. `Switch` is a manual test
/// setup utility only: fixture cases switch through `prepare_probe_space`, and
/// the runner never invokes it, so a run cannot switch Space twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SpaceRequest {
    State,
    Switch { space: SpaceId, display: String },
}

#[derive(Debug, Default)]
pub(crate) struct ProbeOptions {
    pub(crate) case: Option<ProbeCase>,
    pub(crate) json: bool,
    pub(crate) list: bool,
    pub(crate) space: Option<SpaceRequest>,
}

pub(crate) fn parse_probe_options(args: &[String]) -> Result<ProbeOptions, String> {
    let mut options = ProbeOptions::default();
    let mut switch_space: Option<u64> = None;
    let mut space_display: Option<String> = None;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--json" => options.json = true,
            "--list" => options.list = true,
            "--case" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--case requires a regression case ID".to_string())?;
                options.case = Some(
                    ProbeCase::parse(value)
                        .ok_or_else(|| format!("unknown regression case: {value}"))?,
                );
                index += 1;
            }
            "--space-state" => {
                if options.space.is_some() {
                    return Err("choose one of --space-state and --manual-switch-space".into());
                }
                options.space = Some(SpaceRequest::State);
            }
            "--manual-switch-space" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--manual-switch-space requires a Space ID".to_string())?;
                switch_space = Some(value.parse::<u64>().map_err(|_| {
                    format!("--manual-switch-space expects a numeric Space ID, got {value}")
                })?);
                index += 1;
            }
            "--manual-space-display" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--manual-space-display requires a display ID".to_string())?;
                space_display = Some(value.clone());
                index += 1;
            }
            argument => return Err(format!("unknown system-probe argument: {argument}")),
        }
        index += 1;
    }
    match (switch_space, space_display) {
        (Some(space), Some(display)) => {
            if options.space.is_some() {
                return Err("choose one of --space-state and --manual-switch-space".into());
            }
            options.space = Some(SpaceRequest::Switch {
                space: SpaceId(space),
                display,
            });
        }
        (Some(_), None) => {
            return Err("--manual-switch-space requires --manual-space-display".into());
        }
        (None, Some(_)) => {
            return Err("--manual-space-display requires --manual-switch-space".into());
        }
        (None, None) => {}
    }
    if options.space.is_some() && options.case.is_some() {
        return Err("Space requests cannot be combined with --case".into());
    }
    Ok(options)
}

pub(crate) fn print_probe_case_list() {
    let cases = ProbeCase::ALL
        .into_iter()
        .map(|case| format!("{{\"id\":{},\"backed\":true}}", json_string(case.id())))
        .collect::<Vec<_>>()
        .join(",");
    println!("{{\"schema\":\"spool-real-machine-v1\",\"cases\":[{cases}]}}");
}
