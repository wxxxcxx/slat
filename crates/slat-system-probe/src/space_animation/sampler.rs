use crate::*;

pub(super) const RM_SPACE_ANIMATION: &str = "RM-SPACE-003";
const WINDOW_SERVER_OWNER: &str = "Window Server";
const MENU_BAR_LAYER: i32 = 24;
const SAMPLE_INTERVAL: Duration = Duration::from_millis(16);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Scenario {
    System,
    Stretch { duration_ms: u32, delta: i32 },
    Instant,
}

impl Scenario {
    pub(super) fn mode(self) -> slat_platform_api::legacy::SpaceSwitchAnimation {
        match self {
            Self::System => slat_platform_api::legacy::SpaceSwitchAnimation::System,
            Self::Stretch { .. } => slat_platform_api::legacy::SpaceSwitchAnimation::Stretch,
            Self::Instant => slat_platform_api::legacy::SpaceSwitchAnimation::Instant,
        }
    }

    pub(super) fn duration_ms(self) -> u32 {
        match self {
            Self::Stretch { duration_ms, .. } => duration_ms,
            _ => slat_platform_api::legacy::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
        }
    }

    pub(super) fn label(self) -> String {
        match self {
            Self::System => "system".into(),
            Self::Stretch { duration_ms, delta } => {
                format!("stretch-T{duration_ms}-delta{delta}")
            }
            Self::Instant => "instant".into(),
        }
    }
}

/// One on-screen WindowServer menu bar with its bounds and Space membership.
#[derive(Debug, Clone)]
pub(super) struct MenuBar {
    pub(super) id: u32,
    pub(super) x: f64,
    pub(super) spaces: Vec<slat_platform_api::legacy::SpaceId>,
    pub(super) unreadable_spaces: bool,
}

pub(super) fn menu_bars(
    desktop: &SystemDesktop,
    windows: &[Window],
    errors: Option<&mut Vec<String>>,
) -> Result<Vec<MenuBar>, ProbeFailure> {
    let mut bars = Vec::new();
    for window in windows.iter().filter(|window| {
        window.app_name.as_deref() == Some(WINDOW_SERVER_OWNER)
            && window
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.raw_layer == MENU_BAR_LAYER)
    }) {
        let spaces = match desktop.spaces_of_window(window.id) {
            Ok(spaces) => spaces.unwrap_or_default(),
            Err(error) => {
                if let Some(errors) = errors {
                    errors.push(format!("spaces_of_window {}: {error:?}", window.id.0));
                }
                return Err(ProbeFailure::Failed(format!(
                    "menu bar {} Space membership: {error:?}",
                    window.id.0
                )));
            }
        };
        let bounds = window
            .cg_bounds
            .unwrap_or_else(|| Rect::new(0.0, 0.0, 0.0, 0.0));
        bars.push(MenuBar {
            id: window.id.0,
            x: bounds.origin.x,
            spaces,
            unreadable_spaces: false,
        });
    }
    Ok(bars)
}

/// A single ~16 ms menu-bar observation.
#[derive(Debug, Clone, serde::Serialize)]
pub(super) struct Frame {
    pub(super) t_ms: u64,
    pub(super) current_space: Option<u64>,
    /// One entry per on-screen WindowServer menu bar: `id:spaces@x,y,w,h`.
    pub(super) bars: Vec<String>,
    pub(super) bar_count: usize,
}

#[derive(Debug)]
pub(super) struct Sampler {
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<(Vec<Frame>, Vec<String>)>>,
    started: Instant,
}

impl Sampler {
    pub(super) fn start(desktop: SystemDesktop) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let started = Instant::now();
        let handle = thread::spawn(move || {
            let mut frames = Vec::new();
            let mut read_errors = Vec::new();
            while !flag.load(Ordering::Relaxed) {
                let t_ms = started.elapsed().as_millis() as u64;
                let current_space = match desktop.active_space() {
                    Ok(space) => space.map(|space| space.0),
                    Err(error) => {
                        read_errors.push(format!("t={t_ms} active_space: {error}"));
                        None
                    }
                };
                // `window_rects` drops windows under 50 pt, which includes the
                // ~24 pt-tall menu bar this case has to observe.
                let windows = match desktop.on_screen_window_records() {
                    Ok(windows) => windows,
                    Err(error) => {
                        read_errors.push(format!("t={t_ms} on_screen_window_records: {error}"));
                        Vec::new()
                    }
                };
                let sampled = match menu_bars(&desktop, &windows, Some(&mut read_errors)) {
                    Ok(bars) => bars,
                    Err(error) => {
                        read_errors.push(format!("t={t_ms} {error:?}"));
                        Vec::new()
                    }
                };
                let bars = sampled
                    .iter()
                    .map(|bar| {
                        format!(
                            "{}:{}@{},0,0,0",
                            bar.id,
                            bar.spaces
                                .iter()
                                .map(|space| space.0.to_string())
                                .collect::<Vec<_>>()
                                .join(","),
                            bar.x as i64
                        )
                    })
                    .collect::<Vec<_>>();
                let bar_count = bars.len();
                frames.push(Frame {
                    t_ms,
                    current_space,
                    bars,
                    bar_count,
                });
                thread::sleep(SAMPLE_INTERVAL);
            }
            (frames, read_errors)
        });
        Self {
            stop,
            handle: Some(handle),
            started,
        }
    }

    pub(super) fn stop(mut self) -> (Vec<Frame>, Vec<String>, u64) {
        self.stop.store(true, Ordering::Relaxed);
        let (frames, errors) = self
            .handle
            .take()
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        (frames, errors, self.started.elapsed().as_millis() as u64)
    }
}

fn bar_x(bar: &str) -> Option<f64> {
    let coordinates = bar.split_once('@')?.1;
    let x = coordinates.split(',').next()?;
    x.parse::<f64>().ok()
}

#[derive(Debug)]
pub(super) struct FrameSummary {
    pub(super) distinct_x: usize,
    pub(super) frames_with_offset: usize,
    pub(super) span_ms: u64,
    pub(super) max_bars: usize,
    pub(super) saw_double_bar: bool,
    pub(super) sample_count: usize,
}

pub(super) fn summarize(frames: &[Frame]) -> FrameSummary {
    let mut xs = std::collections::BTreeSet::new();
    let mut frames_with_offset = 0;
    let mut first_offset = None;
    let mut last_offset = None;
    let mut max_bars = 0;
    let mut saw_double_bar = false;
    for frame in frames {
        max_bars = max_bars.max(frame.bar_count);
        if frame.bars.len() > 1 {
            // Two Space menu bars are how the WindowServer composites a
            // transition; ADR-0033's no-double-bar criterion is about the
            // composite *after* landing, so this is recorded, not a verdict.
            saw_double_bar = true;
        }
        let mut offset = false;
        for bar in &frame.bars {
            // The steady-state menu bar sits at x=0. An x != 0 bar is an
            // in-flight composite (prototype.md §判定方法（中间帧）).
            if let Some(x) = bar_x(bar)
                && x != 0.0
            {
                offset = true;
                let bits = x.to_bits();
                xs.insert(bits);
            }
        }
        if offset {
            frames_with_offset += 1;
            first_offset.get_or_insert(frame.t_ms);
            last_offset = Some(frame.t_ms);
        }
    }
    FrameSummary {
        distinct_x: xs.len(),
        frames_with_offset,
        span_ms: last_offset
            .zip(first_offset)
            .map(|(last, first)| last.saturating_sub(first))
            .unwrap_or(0),
        max_bars,
        saw_double_bar,
        sample_count: frames.len(),
    }
}

/// The requested change expressed as a signed index difference on the active
/// display's managed Space order, mirroring production's delta derivation.
pub(super) fn delta_for(spaces: &[SpaceId], current: SpaceId, target: SpaceId) -> Option<i32> {
    let current_index = spaces.iter().position(|space| *space == current)?;
    let target_index = spaces.iter().position(|space| *space == target)?;
    Some(target_index as i32 - current_index as i32)
}

pub(super) fn effective_config(home: &Path, scenario: Scenario) -> Result<String, String> {
    // `config_dir()` appends `.config/slat` to `CFFIXED_USER_HOME`.
    let config_dir = home.join(".config/slat");
    fs::create_dir_all(&config_dir).map_err(|error| format!("create config dir: {error}"))?;
    if scenario == Scenario::System {
        return Ok("bundled defaults (no config file written)".into());
    }
    let path = config_dir.join("config.toml");
    let source = if let Scenario::Stretch { duration_ms, .. } = scenario {
        format!("spaceSwitchAnimation = \"stretch\"\nspaceStretchDurationMs = {duration_ms}\n")
    } else {
        "spaceSwitchAnimation = \"instant\"\n".into()
    };
    fs::write(&path, &source).map_err(|error| format!("write temporary config: {error}"))?;
    Ok(path.display().to_string())
}
