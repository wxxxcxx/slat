use super::labels::{
    app_label, facts_label, focus_label, format_ratios, format_rect, kind_label, layer_label,
    live_label, optional_number, owner_label, pad, parked_label, rule_label, rule_result_label,
    rule_source_label, slot_label, standin_label, title_label, visibility_label, yes_no,
};
use spool_ipc::{DumpDisplay, DumpSnapshot, DumpSpace, DumpWindow};
use std::fmt::Write;

const INDENT: &str = "  ";
const WINDOW_INDENT: &str = "    ";
const DETAIL_INDENT: &str = "      ";

pub(crate) fn render_dump(snapshot: &DumpSnapshot) -> String {
    let mut output = String::new();
    writeln!(output, "Dump (schema {})", snapshot.schema).unwrap();
    if !snapshot.displays_readable {
        writeln!(output, "(display inventory unavailable)").unwrap();
    } else if snapshot.displays.is_empty() && snapshot.unowned_spaces.is_empty() {
        writeln!(output, "(no displays)").unwrap();
        return output;
    }
    let widths = window_widths(&snapshot.displays, &snapshot.unowned_spaces);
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
        if !display.spaces_readable {
            writeln!(output, "{INDENT}(Space inventory unavailable)").unwrap();
        } else if display.spaces.is_empty() {
            writeln!(output, "{INDENT}(no Spaces listed)").unwrap();
        }
        for space in &display.spaces {
            write_space(&mut output, space, &widths);
        }
    }
    // A Known Space whose display is unknown is reported, not dropped or
    // guessed onto the active display.
    if !snapshot.unowned_spaces.is_empty() {
        writeln!(output, "Unowned Spaces (no display lists them)").unwrap();
        for space in &snapshot.unowned_spaces {
            write_space(&mut output, space, &widths);
        }
    }
    output
}

fn write_space(output: &mut String, space: &DumpSpace, widths: &WindowWidths) {
    writeln!(
        output,
        "{INDENT}Space #{:<3} display={} current={} engine_current={} kind={} owner={}",
        space.id,
        space.display_id.as_deref().unwrap_or("-"),
        yes_no(space.current),
        yes_no(space.engine_current),
        kind_label(space.kind),
        owner_label(space.owner_rule),
    )
    .unwrap();
    if space.windows.is_empty() {
        writeln!(output, "{WINDOW_INDENT}(no managed windows)").unwrap();
        return;
    }
    for window in &space.windows {
        write_window(output, window, widths);
    }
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

fn window_widths(displays: &[DumpDisplay], unowned: &[DumpSpace]) -> WindowWidths {
    let mut widths = WindowWidths {
        slot: "slot".len(),
        layer: "layer".len(),
        standin: "standin".len(),
        window_id: "window".len(),
        app: "app".len(),
        title: "title".len(),
        layout: "layout".len(),
    };
    let spaces = displays
        .iter()
        .flat_map(|display| display.spaces.iter())
        .chain(unowned.iter());
    for space in spaces {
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
        concat!(
            "{}pid={}  onscreen={}  {}  visible={}  space=#{}  display={}  ",
            "owner={}  live={}  standin-real={}  parked-at={}  slot-profile={}  ignored={}  ",
            "{}  {}  {}",
        ),
        DETAIL_INDENT,
        optional_number(window.pid),
        yes_no(window.onscreen),
        facts_label(window),
        visibility_label(window.visible),
        window.space_id,
        window.display_id.as_deref().unwrap_or("-"),
        owner_label(window.owner_rule),
        live_label(window.live_spaces.as_deref()),
        window
            .standin_real_window_id
            .map(|id| format!("#{id}"))
            .unwrap_or_else(|| "-".into()),
        format_rect(window.parked_frame),
        format_ratios(&window.slot_ratios),
        window.ignore_reason.as_deref().unwrap_or("-"),
        rule_label(window),
        rule_result_label(window),
        rule_source_label(window),
    )
    .unwrap();
}
