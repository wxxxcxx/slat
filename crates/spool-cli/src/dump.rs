use spool_ipc::{DumpDisplay, DumpLayer, DumpRect, DumpSnapshot, DumpWindow};
use std::fmt::Write;

const INDENT: &str = "  ";
const WINDOW_INDENT: &str = "    ";
const DETAIL_INDENT: &str = "      ";

pub(crate) fn render_dump(snapshot: &DumpSnapshot) -> String {
    let mut output = String::new();
    writeln!(output, "Dump (schema {})", snapshot.schema).unwrap();
    if snapshot.displays.is_empty() {
        writeln!(output, "(no displays)").unwrap();
        return output;
    }
    let widths = window_widths(&snapshot.displays);
    for display in &snapshot.displays {
        writeln!(
            output,
            "Display {} \"{}\"  frame={}  active={}  main={}",
            display.display_id,
            display.name,
            format_rect(Some(display.frame)),
            yes_no(display.active),
            yes_no(display.main),
        )
        .unwrap();
        for space in &display.spaces {
            writeln!(
                output,
                "{INDENT}Space #{:<3} display={} current={}",
                space.id,
                space.display_id,
                yes_no(space.current)
            )
            .unwrap();
            if space.windows.is_empty() {
                writeln!(output, "{WINDOW_INDENT}(no managed windows)").unwrap();
                continue;
            }
            for window in &space.windows {
                write_window(&mut output, window, &widths);
            }
        }
    }
    output
}

struct WindowWidths {
    slot: usize,
    layer: usize,
    standin: usize,
    window_id: usize,
    app: usize,
    title: usize,
    layout: usize,
}

fn window_widths(displays: &[DumpDisplay]) -> WindowWidths {
    let mut widths = WindowWidths {
        slot: "slot".len(),
        layer: "layer".len(),
        standin: "standin".len(),
        window_id: "window".len(),
        app: "app".len(),
        title: "title".len(),
        layout: "layout".len(),
    };
    for display in displays {
        for space in &display.spaces {
            for window in &space.windows {
                widths.slot = widths.slot.max(slot_label(window).len());
                widths.layer = widths.layer.max(layer_label(window.layer).len());
                widths.standin = widths.standin.max(standin_label(window).len());
                widths.window_id = widths.window_id.max(format!("#{}", window.window_id).len());
                widths.app = widths.app.max(app_label(window).len());
                widths.title = widths.title.max(title_label(window).len());
                widths.layout = widths
                    .layout
                    .max(format!("layout={}", format_rect(window.layout)).len());
            }
        }
    }
    widths
}

fn write_window(output: &mut String, window: &DumpWindow, widths: &WindowWidths) {
    writeln!(
        output,
        "{WINDOW_INDENT}{}  {}  {}  {}  {}  {}  {}  {}  {}  {}",
        pad(slot_label(window), widths.slot),
        pad(layer_label(window.layer), widths.layer),
        pad(standin_label(window), widths.standin),
        pad(format!("#{}", window.window_id), widths.window_id),
        pad(app_label(window), widths.app),
        pad(title_label(window), widths.title),
        pad(
            format!("layout={}", format_rect(window.layout)),
            widths.layout
        ),
        pad(format!("real={}", format_rect(window.real)), widths.layout),
        pad(
            format!("parked={}", parked_label(window)),
            7 + "parked=".len()
        ),
        focus_label(window.focused),
    )
    .unwrap();
    writeln!(
        output,
        "{DETAIL_INDENT}pid={}  onscreen={}  {}  visible={}  space=#{}  standin-real={}  parked-at={}  slot-profile={}  ignored={}",
        optional_number(window.pid),
        yes_no(window.onscreen),
        facts_label(window),
        visibility_label(window.visible),
        window.space_id,
        window
            .standin_real_window_id
            .map(|id| format!("#{id}"))
            .unwrap_or_else(|| "-".into()),
        format_rect(window.parked_frame),
        format_ratios(&window.slot_ratios),
        window.ignore_reason.as_deref().unwrap_or("-"),
    )
    .unwrap();
}

fn pad(value: impl AsRef<str>, width: usize) -> String {
    let value = value.as_ref();
    format!("{value:<width$}")
}

fn parked_label(window: &DumpWindow) -> String {
    if window.parked {
        "yes".into()
    } else if window.parked_frame.is_some() {
        "offscreen".into()
    } else {
        "no".into()
    }
}

fn focus_label(focused: bool) -> &'static str {
    if focused { "yes" } else { "no" }
}

fn slot_label(window: &DumpWindow) -> String {
    match window.layer {
        DumpLayer::Tiling => window
            .slot
            .map(|slot| slot.to_string())
            .unwrap_or_else(|| "-".into()),
        DumpLayer::Floating => "floating".into(),
    }
}

fn layer_label(layer: DumpLayer) -> &'static str {
    match layer {
        DumpLayer::Tiling => "tiling",
        DumpLayer::Floating => "floating",
    }
}

fn standin_label(window: &DumpWindow) -> String {
    if window.standin {
        match window.standin_real_window_id {
            Some(real) => format!("yes>#{}", real),
            None => "yes>?".into(),
        }
    } else {
        "-".into()
    }
}

fn app_label(window: &DumpWindow) -> String {
    window.app_name.clone().unwrap_or_else(|| "-".into())
}

/// A retained title is marked with `~`: it comes from an older generation and
/// must not be read as what the window shows right now.
fn title_label(window: &DumpWindow) -> String {
    let title = window.title.clone().unwrap_or_else(|| "-".into());
    if window.facts_age.is_some_and(|age| age.retained) {
        format!("{title}~")
    } else {
        title
    }
}

/// `facts@N` is the generation that read the AX facts; `~` marks a retained
/// read, and `-` means there are no AX facts to show.
fn facts_label(window: &DumpWindow) -> String {
    match window.facts_age {
        Some(age) if age.retained => format!("facts@{}~", age.generation),
        Some(age) => format!("facts@{}", age.generation),
        None => "facts=-".into(),
    }
}

fn optional_number(value: Option<i32>) -> String {
    value
        .map(|number| number.to_string())
        .unwrap_or_else(|| "-".into())
}

fn format_rect(rect: Option<DumpRect>) -> String {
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

fn format_ratios(ratios: &[f64]) -> String {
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

fn number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

/// The Space-scoped `visible` field is a tri-state: `unknown` is a readable
/// answer meaning the Space facts could not be read, not a missing value.
fn visibility_label(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spool_ipc::DumpSpace;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> DumpRect {
        DumpRect::new(x, y, width, height)
    }

    fn tiling_window(window_id: u32, slot: usize, focused: bool) -> DumpWindow {
        DumpWindow {
            window_id,
            space_id: 1,
            standin_real_window_id: None,
            slot: Some(slot),
            layer: DumpLayer::Tiling,
            app_name: Some("Terminal".into()),
            pid: Some(4242),
            title: Some(format!("shell {window_id}")),
            layout: Some(rect(0.0, 25.0, 960.0, 1055.0)),
            real: Some(rect(0.0, 25.0, 960.0, 1055.0)),
            parked_frame: None,
            parked: false,
            standin: false,
            onscreen: true,
            facts_age: None,
            visible: Some(true),
            focused,
            slot_ratios: vec![0.618],
            ignore_reason: None,
        }
    }

    fn floating_window(window_id: u32) -> DumpWindow {
        DumpWindow {
            window_id,
            space_id: 1,
            standin_real_window_id: None,
            slot: None,
            layer: DumpLayer::Floating,
            app_name: Some("Preview".into()),
            pid: Some(5151),
            title: Some("picture".into()),
            layout: Some(rect(100.0, 100.0, 640.0, 480.0)),
            real: Some(rect(100.0, 100.0, 640.0, 480.0)),
            parked_frame: None,
            parked: false,
            standin: false,
            onscreen: true,
            facts_age: None,
            visible: Some(true),
            focused: false,
            slot_ratios: vec![0.618],
            ignore_reason: None,
        }
    }

    fn single_space(windows: Vec<DumpWindow>) -> DumpSnapshot {
        let mut space = DumpSpace {
            id: 1,
            current: true,
            display_id: "main".into(),
            windows,
        };
        space.sort_windows();
        DumpSnapshot {
            schema: "spool-rpc-v1".into(),
            displays: vec![DumpDisplay {
                display_id: "main".into(),
                name: "Main".into(),
                frame: rect(0.0, 0.0, 1920.0, 1080.0),
                active: true,
                main: true,
                spaces: vec![space],
            }],
        }
    }

    #[test]
    fn json_keeps_structured_fields_and_the_same_window_order() {
        let snapshot = single_space(vec![floating_window(9), tiling_window(4, 0, true)]);
        let value = serde_json::to_value(&snapshot).unwrap();
        let windows = value["displays"][0]["spaces"][0]["windows"]
            .as_array()
            .unwrap();
        assert_eq!(windows[0]["window_id"], 4);
        assert_eq!(windows[0]["layer"], "tiling");
        assert_eq!(windows[1]["window_id"], 9);
        assert_eq!(windows[1]["layer"], "floating");
        assert_eq!(windows[0]["space_id"], 1);
        assert!(windows[0]["standin_real_window_id"].is_null());
        assert!(windows[0]["parked_frame"].is_null());
        assert_eq!(windows[0]["slot_ratios"][0], 0.618);
    }

    #[test]
    fn single_display_tiling_and_floating_sort_and_align_columns() {
        let output = render_dump(&single_space(vec![
            floating_window(9),
            tiling_window(4, 0, true),
        ]));
        let lines: Vec<&str> = output.lines().collect();

        let display = lines
            .iter()
            .find(|line| line.starts_with("Display"))
            .unwrap();
        let space = lines
            .iter()
            .find(|line| line.starts_with("  Space #1"))
            .unwrap();
        assert!(!display.starts_with(' '), "{output}");
        assert!(space.contains("current=yes"), "{output}");

        let tiling_index = lines
            .iter()
            .position(|line| line.starts_with("    ") && line.contains("#4"))
            .unwrap();
        let floating_index = lines
            .iter()
            .position(|line| line.starts_with("    ") && line.contains("#9"))
            .unwrap();
        assert!(
            tiling_index < floating_index,
            "tiling sorts before floating: {output}"
        );

        let tiling = lines[tiling_index];
        let floating = lines[floating_index];
        assert!(tiling.starts_with("    0         tiling"), "{output}");
        assert!(floating.starts_with("    floating  floating"), "{output}");
        assert!(tiling.contains("layout=0,25 960x1055"), "{output}");
        assert!(floating.contains("real=100,100 640x480"), "{output}");
        assert!(
            lines[tiling_index + 1].starts_with("      pid=4242"),
            "{output}"
        );
        assert!(lines[tiling_index + 1].contains("space=#1"), "{output}");
        assert!(
            lines[tiling_index + 1].contains("slot-profile=[0.62]"),
            "{output}"
        );

        for marker in ["layout=", "real=", "parked="] {
            assert_eq!(
                tiling.find(marker),
                floating.find(marker),
                "window rows share the '{marker}' column:\n{output}"
            );
        }
    }

    #[test]
    fn parked_window_prints_parked_state_and_offscreen_coordinates() {
        let mut parked = tiling_window(2, 1, false);
        parked.layout = Some(rect(960.0, 25.0, 960.0, 1055.0));
        parked.real = Some(rect(1919.0, 1079.0, 960.0, 1055.0));
        parked.parked_frame = Some(rect(1919.0, 1079.0, 960.0, 1055.0));
        parked.parked = true;
        parked.onscreen = false;
        parked.visible = Some(false);

        let output = render_dump(&single_space(vec![parked]));
        assert!(output.contains("parked=yes"), "{output}");
        assert!(output.contains("real=1919,1079 960x1055"), "{output}");
        assert!(output.contains("parked-at=1919,1079 960x1055"), "{output}");
        assert!(
            output.contains("onscreen=no  facts=-  visible=no"),
            "{output}"
        );
    }

    /// `onscreen` keeps the WindowServer fact while `visible` answers the
    /// Space-scoped question; an unreadable Space read must not print `no`.
    #[test]
    fn window_prints_space_scoped_visibility_and_unknown_when_unreadable() {
        let mut elsewhere = tiling_window(5, 0, false);
        elsewhere.onscreen = true;
        elsewhere.visible = Some(false);
        let mut unreadable = floating_window(6);
        unreadable.onscreen = false;
        unreadable.visible = None;

        let output = render_dump(&single_space(vec![elsewhere, unreadable]));
        assert!(
            output.contains("onscreen=yes  facts=-  visible=no"),
            "another Space's on-screen window is not visible here:\n{output}"
        );
        assert!(
            output.contains("onscreen=no  facts=-  visible=unknown"),
            "an unreadable Space membership is unknown, not a default:\n{output}"
        );
    }

    /// A retained fact prints the generation that read it and marks the title,
    /// so nobody reads an old title as what the window shows now.
    #[test]
    fn retained_facts_print_their_generation_and_mark_the_title() {
        let mut retained = tiling_window(3, 0, false);
        retained.title = Some("old title".into());
        retained.facts_age = Some(spool_ipc::DumpFactAge {
            generation: 7,
            retained: true,
        });
        let mut current = floating_window(8);
        current.facts_age = Some(spool_ipc::DumpFactAge {
            generation: 9,
            retained: false,
        });

        let output = render_dump(&single_space(vec![retained, current]));
        assert!(output.contains("old title~"), "{output}");
        assert!(output.contains("facts@7~"), "{output}");
        assert!(
            output.contains("facts@9  "),
            "current facts carry no tilde: {output}"
        );
    }

    #[test]
    fn standin_window_prints_the_real_window_id() {
        let mut standin = tiling_window(7, 0, true);
        standin.standin = true;
        standin.standin_real_window_id = Some(7);
        standin.visible = Some(false);

        let output = render_dump(&single_space(vec![standin]));
        assert!(output.contains("yes>#7"), "{output}");
        assert!(output.contains("standin-real=#7"), "{output}");
    }

    #[test]
    fn missing_fields_print_a_dash_without_omitting_the_window() {
        let mut missing = floating_window(11);
        missing.app_name = None;
        missing.pid = None;
        missing.title = None;
        missing.layout = None;
        missing.real = None;

        let output = render_dump(&single_space(vec![missing]));
        let row = output
            .lines()
            .find(|line| line.starts_with("    ") && line.contains("#11"))
            .expect("the window row is still present");
        assert!(row.contains(" - "), "missing columns print '-': {output}");
        assert!(output.contains("layout=-"), "{output}");
        assert!(output.contains("real=-"), "{output}");
        assert!(output.contains("pid=-"), "{output}");
    }
}
