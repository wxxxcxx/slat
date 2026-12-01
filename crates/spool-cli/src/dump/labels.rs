use spool_ipc::{DumpLayer, DumpOwnerRule, DumpRect, DumpSpaceKind, DumpWindow};

/// The rule that matched this window, or `rule=-` when none did.
pub(super) fn rule_label(window: &DumpWindow) -> String {
    match &window.rule {
        Some(rule) => format!(
            "rule=#{}:{}({})",
            rule.index,
            rule.name.as_deref().unwrap_or("-"),
            rule.action
        ),
        None => "rule=-".into(),
    }
}

pub(super) fn rule_result_label(window: &DumpWindow) -> String {
    let result = window.rule_application.as_deref().unwrap_or("-");
    match window.rule_detail.as_deref() {
        Some(detail) => format!("ruleResult={result} ({detail})"),
        None => format!("ruleResult={result}"),
    }
}

/// `ruleSource=startup|new|-`: whether the verdict came from startup adoption
/// or from a window that appeared after the daemon started.
pub(super) fn rule_source_label(window: &DumpWindow) -> String {
    format!(
        "ruleSource={}",
        window.rule_source.as_deref().unwrap_or("-")
    )
}

pub(super) fn pad(value: impl AsRef<str>, width: usize) -> String {
    let value = value.as_ref();
    format!("{value:<width$}")
}

pub(super) fn parked_label(window: &DumpWindow) -> String {
    if window.parked {
        "yes".into()
    } else if window.parked_frame.is_some() {
        "offscreen".into()
    } else {
        "no".into()
    }
}

pub(super) fn focus_label(focused: bool) -> &'static str {
    if focused { "yes" } else { "no" }
}

pub(super) fn slot_label(window: &DumpWindow) -> String {
    match window.layer {
        DumpLayer::Tiling => window
            .slot
            .map(|slot| slot.to_string())
            .unwrap_or_else(|| "-".into()),
        DumpLayer::Floating => "floating".into(),
    }
}

pub(super) fn layer_label(layer: DumpLayer) -> &'static str {
    match layer {
        DumpLayer::Tiling => "tiling",
        DumpLayer::Floating => "floating",
    }
}

pub(super) fn standin_label(window: &DumpWindow) -> String {
    if window.standin {
        match window.standin_real_window_id {
            Some(real) => format!("yes>#{}", real),
            None => "yes>?".into(),
        }
    } else {
        "-".into()
    }
}

pub(super) fn app_label(window: &DumpWindow) -> String {
    window.app_name.clone().unwrap_or_else(|| "-".into())
}

/// A retained title is marked with `~`: it comes from an older generation and
/// must not be read as what the window shows right now.
pub(super) fn title_label(window: &DumpWindow) -> String {
    let title = window.title.clone().unwrap_or_else(|| "-".into());
    if window.facts_age.is_some_and(|age| age.retained) {
        format!("{title}~")
    } else {
        title
    }
}

/// `facts@N` is the generation that read the AX facts; `~` marks a retained
/// read, and `-` means there are no AX facts to show.
pub(super) fn facts_label(window: &DumpWindow) -> String {
    match window.facts_age {
        Some(age) if age.retained => format!("facts@{}~", age.generation),
        Some(age) => format!("facts@{}", age.generation),
        None => "facts=-".into(),
    }
}

pub(super) fn optional_number(value: Option<i32>) -> String {
    value
        .map(|number| number.to_string())
        .unwrap_or_else(|| "-".into())
}

pub(super) fn format_rect(rect: Option<DumpRect>) -> String {
    match rect {
        Some(rect) => format!(
            "{},{} {}x{}",
            number(rect.x),
            number(rect.y),
            number(rect.width),
            number(rect.height)
        ),
        None => "-".into(),
    }
}

pub(super) fn format_ratios(ratios: &[f64]) -> String {
    if ratios.is_empty() {
        "-".into()
    } else {
        format!(
            "[{}]",
            ratios
                .iter()
                .map(|ratio| format!("{ratio:.2}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

pub(super) fn number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

pub(super) fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

/// `unknown` is a missing fact (the owning display's inventory does not list
/// the Space), not a fourth Space kind.
pub(super) fn kind_label(kind: Option<DumpSpaceKind>) -> &'static str {
    match kind {
        Some(DumpSpaceKind::UserDesktop) => "desktop",
        Some(DumpSpaceKind::FullscreenApp) => "fullscreen",
        Some(DumpSpaceKind::Other) => "other",
        None => "unknown",
    }
}

pub(super) fn owner_label(rule: Option<DumpOwnerRule>) -> &'static str {
    match rule {
        Some(DumpOwnerRule::Showing) => "showing",
        Some(DumpOwnerRule::ActiveShowing) => "active-showing",
        Some(DumpOwnerRule::ListedOnly) => "listed-only",
        None => "unknown",
    }
}

/// `live` is the window's live Space attribution: `[..]` when readable, `[]`
/// when readable and empty, `unknown` when the platform could not answer.
pub(super) fn live_label(spaces: Option<&[u64]>) -> String {
    match spaces {
        Some(spaces) => format!(
            "[{}]",
            spaces
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        None => "unknown".into(),
    }
}

/// The Space-scoped `visible` field is a tri-state: `unknown` is a readable
/// answer meaning the Space facts could not be read, not a missing value.
pub(super) fn visibility_label(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    }
}
