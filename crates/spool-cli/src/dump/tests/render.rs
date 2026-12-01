use super::super::labels::{rule_label, rule_result_label, rule_source_label};
use super::super::render_dump;
use super::fixtures::{dual_display_snapshot, floating_window, rect, single_space, tiling_window};

#[test]
fn rule_result_renders_the_failure_detail() {
    let mut window = tiling_window(7, 0, false);
    assert_eq!(rule_result_label(&window), "ruleResult=-");
    window.rule_application = Some("failed".into());
    assert_eq!(rule_result_label(&window), "ruleResult=failed");
    window.rule_detail = Some("Space index out of range: display owns 2 Spaces".into());
    assert_eq!(
        rule_result_label(&window),
        "ruleResult=failed (Space index out of range: display owns 2 Spaces)"
    );
}

#[test]
fn rule_renders_the_matched_rule_and_its_application() {
    let mut window = tiling_window(7, 0, false);
    assert_eq!(rule_label(&window), "rule=-");
    window.rule = Some(spool_ipc::DumpRule {
        index: 2,
        name: Some("send-to-two".into()),
        action: "space".into(),
    });
    window.rule_application = Some("deferred".into());
    window.rule_detail = Some("window is not writable yet".into());
    assert_eq!(rule_label(&window), "rule=#2:send-to-two(space)");
    let output = render_dump(&single_space(vec![window]));
    assert!(output.contains("rule=#2:send-to-two(space)"), "{output}");
    assert!(
        output.contains("ruleResult=deferred (window is not writable yet)"),
        "{output}"
    );
}

#[test]
fn rule_source_renders_startup_adoption_and_new_windows() {
    let mut window = tiling_window(7, 0, false);
    assert_eq!(rule_source_label(&window), "ruleSource=-");
    window.rule_source = Some("startup".into());
    assert_eq!(rule_source_label(&window), "ruleSource=startup");
    let output = render_dump(&single_space(vec![window.clone()]));
    assert!(output.contains("ruleSource=startup"), "{output}");
    window.rule_source = Some("new".into());
    let output = render_dump(&single_space(vec![window]));
    assert!(output.contains("ruleSource=new"), "{output}");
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

/// The JSON and text projections must name the same display, Space, kind
/// and ownership tier for the same two fake displays.
#[test]
fn dual_display_json_and_text_agree_on_grouping_current_kind_and_owner() {
    let snapshot = dual_display_snapshot();
    let value = serde_json::to_value(&snapshot).unwrap();
    assert_eq!(value["displays"][0]["display_id"], "left");
    assert_eq!(value["displays"][0]["spaces"][0]["current"], true);
    assert_eq!(value["displays"][0]["spaces"][0]["kind"], "user_desktop");
    assert_eq!(value["displays"][0]["spaces"][0]["owner_rule"], "showing");
    assert_eq!(value["displays"][0]["spaces"][1]["kind"], "fullscreen_app");
    assert_eq!(
        value["displays"][0]["spaces"][1]["owner_rule"],
        "listed_only"
    );
    assert_eq!(value["displays"][1]["spaces"][0]["id"], 2);
    assert_eq!(value["unowned_spaces"][0]["id"], 9);
    assert!(value["unowned_spaces"][0]["display_id"].is_null());
    assert!(value["unowned_spaces"][0]["owner_rule"].is_null());
    assert!(
        value["unowned_spaces"][0]["windows"][0]["live_spaces"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let output = render_dump(&snapshot);
    assert!(output.contains("Display left \"Left\""), "{output}");
    assert!(
        output.contains("Space #1")
            && output
                .contains("display=left current=yes engine_current=yes kind=desktop owner=showing"),
        "{output}"
    );
    assert!(
        output.contains("Space #3")
            && output.contains(
                "display=left current=no engine_current=no kind=fullscreen owner=listed-only"
            ),
        "a full-screen Space is recognizable at a glance:\n{output}"
    );
    assert!(output.contains("Display right \"Right\""), "{output}");
    assert!(
        output.contains("Unowned Spaces (no display lists them)"),
        "{output}"
    );
    assert!(
        output.contains("display=- current=no engine_current=no kind=unknown owner=unknown"),
        "{output}"
    );
    assert!(
        output.contains("live=unknown"),
        "unreadable live Spaces are explicit:\n{output}"
    );
    assert!(
        output.contains("live=[]"),
        "a readable empty attribution prints []:\n{output}"
    );
}

#[test]
fn unreadable_inventories_are_stated_instead_of_looking_empty() {
    let mut snapshot = single_space(vec![tiling_window(4, 0, true)]);
    snapshot.displays_readable = false;
    snapshot.displays.clear();
    snapshot.unowned_spaces.clear();
    let output = render_dump(&snapshot);
    assert!(
        output.contains("(display inventory unavailable)"),
        "{output}"
    );
    assert!(!output.contains("(no displays)"), "{output}");

    let mut snapshot = single_space(vec![tiling_window(4, 0, true)]);
    snapshot.displays[0].spaces_readable = false;
    snapshot.displays[0].spaces.clear();
    let output = render_dump(&snapshot);
    assert!(output.contains("(Space inventory unavailable)"), "{output}");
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
