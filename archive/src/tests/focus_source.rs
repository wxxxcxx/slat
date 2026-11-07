//! One focus source says why focus moved, and each source states its own
//! consequences (ADR 0039).
//!
//! Two module-scope resource fields used to answer this question, and both meant
//! "the pointer produced this focus change". Behavioural consequences were read
//! off them as flags, so a reader could not say which consequence it wanted, and
//! the two flags cleared on different events. The source is now one value carried
//! by the focus request, and each reader asks it for the consequence it means:
//! [`FocusRequestSource::allows_reveal`] and
//! [`FocusRequestSource::allows_pointer_warp`].
//!
//! * a pointer hover neither reveals the window nor warps the pointer onto it —
//!   the pointer is what moved, and it is already there;
//! * a click and a command reveal, and the pointer follows the focus;
//! * an automatic restoration reveals nothing, because
//!   [ADR 0036](../../docs/adr/0036-active-visible-space-gates-reveal.md) reads it
//!   as a migration the layout asked for rather than an intent.
//!
//! Every test asks the same fixture and the same settled state, so the sources are
//! compared with each other rather than with a hardcoded offset: three settled
//! 400pt tiled columns on the 1024pt display, `position_mode = center`, window 0
//! focused and its column centred. A reveal aimed at the second column provably
//! writes a different offset (the command test asserts it), so "the strip stayed
//! at the settled offset" is evidence that nothing revealed, not evidence that the
//! fixture had nowhere to go.

use bevy::ecs::system::RunSystemOnce as _;
use bevy::prelude::*;
use objc2_core_foundation::CGPoint;

use crate::assert_focused;
use crate::commands::Action;
use crate::config::{Config, MainOptions};
use crate::ecs::focus::{FocusCoordinator, FocusRequestKind, FocusRequestSource};
use crate::ecs::layout::LayoutStrip;
use crate::ecs::{SpawnCommandsExt, StripOffset};
use crate::events::Event;
use crate::manager::Origin;
use crate::platform::{Modifiers, WinID};
use crate::position::PositionMode;
use crate::tests::*;

/// Who asks for the focus change in a test. It mirrors the production sources
/// one-for-one; nothing here is a second model of them.
#[derive(Clone, Copy, Debug)]
enum Trigger {
    Command,
    Click,
    Hover,
    AutomaticRestore,
}

/// Three settled columns, centred focus placement, and window 0 focused.
fn settled() -> TestHarness {
    let config: Config = (
        MainOptions {
            position_mode: Some(PositionMode::Center),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new().with_config(config).with_windows(3);
    harness.pump_frames(20);
    harness.mock_state.take_focus_requests();
    harness
}

fn strip_entity(harness: &mut TestHarness) -> Entity {
    harness
        .world()
        .query::<(Entity, &LayoutStrip)>()
        .iter(harness.world())
        .find(|(_, strip)| strip.id() == TEST_WORKSPACE_ID)
        .map(|(entity, _)| entity)
        .expect("the active Space has a strip")
}

fn strip_offset(harness: &mut TestHarness) -> Origin {
    let entity = strip_entity(harness);
    harness
        .world()
        .get::<StripOffset>(entity)
        .expect("a strip retains an offset")
        .0
}

fn source_of(harness: &mut TestHarness) -> FocusRequestSource {
    harness
        .world()
        .resource::<FocusCoordinator>()
        .snapshot()
        .confirmed_source()
}

/// The middle of window `id`, read from the geometry the test fixture actually
/// produced rather than assumed from a column arithmetic.
fn point_inside(harness: &mut TestHarness, id: WinID) -> Origin {
    let frame = harness
        .mock_state
        .actual_window_frame(id)
        .expect("every fixture window is placed");
    let center = frame.center();
    Origin::new(center.x, center.y)
}

fn entity_of(harness: &mut TestHarness, id: WinID) -> Entity {
    find_window_entity(id, harness.world())
}

/// Asks for focus on `id` through one source and lets the confirmation settle.
fn focus_by(harness: &mut TestHarness, id: WinID, trigger: Trigger) {
    let point = point_inside(harness, id);
    match trigger {
        Trigger::Command => {
            harness
                .world()
                .write_message(Event::action_requested(Action::FocusWindow {
                    window_id: id,
                }));
        }
        Trigger::Click => harness.mock_state.simulate_click(point),
        Trigger::Hover => {
            harness.world().write_message(Event::MouseMoved {
                point: CGPoint::new(point.x.into(), point.y.into()),
                modifiers: Modifiers::empty(),
            });
        }
        Trigger::AutomaticRestore => {
            let entity = entity_of(harness, id);
            harness
                .world()
                .run_system_once(move |mut commands: Commands| {
                    commands.restore_focus_entity(entity, true);
                })
                .expect("the restoration runs");
        }
    }
    harness.pump_frames(12);
}

/// A hover is the pointer's own doing: the strip does not chase the cursor, and
/// the cursor is not warped onto the window it is already on.
#[test]
fn a_pointer_hover_neither_reveals_nor_warps_the_pointer() {
    let mut harness = settled();
    let settled_offset = strip_offset(&mut harness);
    let cursor_before = harness.mock_state.cursor_position();

    focus_by(&mut harness, 1, Trigger::Hover);

    assert_focused!(harness.world(), 1);
    assert_eq!(
        source_of(&mut harness),
        FocusRequestSource::PointerHover,
        "the confirmed focus records the pointer as its source"
    );
    assert_eq!(
        strip_offset(&mut harness),
        settled_offset,
        "a hover reveals nothing: the strip stays where the user left it"
    );
    assert_eq!(
        harness.mock_state.cursor_position(),
        cursor_before,
        "a hover warps nothing: the pointer is already on the window"
    );
}

/// A click is a focus source like any other: its confirmation reveals the
/// clicked column, with the target a command's confirmation produces.
#[test]
fn a_click_reveals_its_column_like_a_command() {
    let mut command = settled();
    let settled_offset = strip_offset(&mut command);
    focus_by(&mut command, 1, Trigger::Command);
    let by_command = strip_offset(&mut command);

    let mut click = settled();
    focus_by(&mut click, 1, Trigger::Click);
    let by_click = strip_offset(&mut click);

    assert_focused!(command.world(), 1);
    assert_focused!(click.world(), 1);
    assert_ne!(
        by_command, settled_offset,
        "fixture: a command's confirmation does move this strip"
    );
    assert_eq!(
        by_click, by_command,
        "a click's confirmation reveals to the same target a command does"
    );
    assert_eq!(
        source_of(&mut click),
        FocusRequestSource::PointerClick,
        "the click's own confirmation records the pointer button"
    );
}

/// The synthesized click that makes a window key inside its application stands in
/// for a click that did not happen. A request the pointer itself started already
/// has one, so it must not be answered with a second press: two presses and one
/// release leave the application holding a button it never saw released, and the
/// next pointer movement becomes a drag.
#[test]
fn a_pointer_press_is_not_answered_with_a_synthesized_click() {
    let mut click = settled();
    focus_by(&mut click, 1, Trigger::Click);
    assert_focused!(click.world(), 1);
    assert_eq!(
        click.mock_state.pointer_press_focus_attempts(),
        1,
        "the click's own focus names the pointer press as the key-window author"
    );

    let mut command = settled();
    focus_by(&mut command, 1, Trigger::Command);
    assert_focused!(command.world(), 1);
    assert_eq!(
        command.mock_state.pointer_press_focus_attempts(),
        0,
        "a command has no press behind it, so the synthesized click is still the only author"
    );
}

/// A command focuses by name from somewhere other than the pointer, so it
/// reveals and the pointer follows the focus.
#[test]
fn a_command_reveals_its_column_and_warps_the_pointer() {
    let mut harness = settled();
    let settled_offset = strip_offset(&mut harness);
    let cursor_before = harness.mock_state.cursor_position();

    focus_by(&mut harness, 1, Trigger::Command);

    assert_focused!(harness.world(), 1);
    assert_eq!(source_of(&mut harness), FocusRequestSource::Command);
    assert_ne!(
        strip_offset(&mut harness),
        settled_offset,
        "a command's confirmation reveals under the configured mode"
    );
    assert_ne!(
        harness.mock_state.cursor_position(),
        cursor_before,
        "the pointer follows the focus it did not cause"
    );
}

/// An automatic restoration is a migration, not an intent
/// ([ADR 0036](../../docs/adr/0036-active-visible-space-gates-reveal.md)): it
/// changes the confirmed focus and writes no offset, while the same focus asked
/// for by a click does write one.
#[test]
fn an_automatic_restoration_reveals_nothing() {
    let mut restore = settled();
    let settled_offset = strip_offset(&mut restore);
    focus_by(&mut restore, 1, Trigger::AutomaticRestore);

    let mut click = settled();
    focus_by(&mut click, 1, Trigger::Click);

    assert_focused!(restore.world(), 1);
    assert_eq!(
        source_of(&mut restore),
        FocusRequestSource::AutomaticRestore
    );
    assert_eq!(
        strip_offset(&mut restore),
        settled_offset,
        "a restoration that the layout asked for reveals nothing"
    );
    assert_ne!(
        strip_offset(&mut click),
        settled_offset,
        "fixture: the same focus asked for by a click does reveal"
    );
}

/// The hover leaves no state behind: the next command's confirmation still
/// reveals. The flag this replaced lived until the next focus marker rather than
/// until the hover it described, so the suppression could outlive the focus change
/// that produced it.
#[test]
fn a_hover_does_not_suppress_the_next_reveal() {
    let mut harness = settled();
    let settled_offset = strip_offset(&mut harness);

    focus_by(&mut harness, 1, Trigger::Hover);
    let after_hover = strip_offset(&mut harness);
    focus_by(&mut harness, 2, Trigger::Command);

    assert_focused!(harness.world(), 2);
    assert_eq!(
        after_hover, settled_offset,
        "fixture: the hover itself revealed nothing"
    );
    assert_ne!(
        strip_offset(&mut harness),
        settled_offset,
        "the command after the hover still reveals its own column"
    );
}

/// Every source answers both former flags through one predicate each, and the
/// admission classification stays derived from the same value.
///
/// `AutomaticRestore` allows a reveal here and still reveals nothing: the source
/// says the consequence is permitted, and the request's kind says this particular
/// focus change is a migration. Nothing reads the source for that second question
/// — ADR 0036 asks the coordinator for the request, not for a flag.
#[test]
fn every_source_answers_the_former_flags_once() {
    let table = [
        (
            FocusRequestSource::PointerHover,
            false,
            false,
            FocusRequestKind::Explicit,
        ),
        (
            FocusRequestSource::PointerClick,
            true,
            true,
            FocusRequestKind::Explicit,
        ),
        (
            FocusRequestSource::Command,
            true,
            true,
            FocusRequestKind::Explicit,
        ),
        (
            FocusRequestSource::AutomaticRestore,
            true,
            true,
            FocusRequestKind::Automatic,
        ),
        (
            FocusRequestSource::Native,
            true,
            true,
            FocusRequestKind::Explicit,
        ),
        (
            FocusRequestSource::Arrival,
            true,
            true,
            FocusRequestKind::Explicit,
        ),
    ];
    for (source, reveals, warps, kind) in table {
        assert_eq!(
            source.allows_reveal(),
            reveals,
            "{source:?} must {}reveal",
            if reveals { "" } else { "not " }
        );
        assert_eq!(
            source.allows_pointer_warp(),
            warps,
            "{source:?} must {}warp the pointer",
            if warps { "" } else { "not " }
        );
        assert_eq!(
            source.request_kind(),
            kind,
            "{source:?} intent classification"
        );
    }
}

/// The two resources are gone, not merely unused: no source file may name them,
/// or the next reader would reintroduce the second way to ask why focus moved.
#[test]
fn no_focus_source_flag_resource_remains_in_the_tree() {
    // Built by concatenation so this assertion's own text is not a hit.
    let names = [
        concat!("Skip", "Reshuffle"),
        concat!("Focus", "FollowsMouse"),
        concat!("skip_", "reshuffle"),
        concat!("ffm_", "flag"),
    ];
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut scanned = 0usize;
    let mut offenders = Vec::new();
    let mut pending = vec![root];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).expect("the source tree is readable") {
            let path = entry.expect("a readable directory entry").path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            if path.extension().is_some_and(|extension| extension == "rs") {
                let text = std::fs::read_to_string(&path).expect("a readable source file");
                scanned += 1;
                for name in names {
                    if text.contains(name) {
                        offenders.push(format!("{} names {name}", path.display()));
                    }
                }
            }
        }
    }
    assert!(
        scanned > 50,
        "the scan must reach the tree, saw {scanned} files"
    );
    assert!(
        offenders.is_empty(),
        "the retired focus-source flags are back: {offenders:?}"
    );
}
