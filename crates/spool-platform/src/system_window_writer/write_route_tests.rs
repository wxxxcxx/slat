use super::write_route;
use spool_domain::{Reach, Rect, TransitionKind, WriteAxes, WriteIntent, WriteKind};

/// Only park and unpark suppress EUI; ordinary placements never do.
#[test]
fn only_park_and_unpark_suppress_enhanced_ui() {
    let place = |transition| WriteKind::Place {
        transition,
        reach: Reach::Visible,
        clamping: false,
        pid: None,
        interactive: false,
        axes: WriteAxes::Full,
    };
    assert!(write_route(&WriteKind::Park { interactive: false }).suppress);
    assert!(write_route(&WriteKind::Park { interactive: true }).suppress);
    assert!(write_route(&WriteKind::Unpark { interactive: false }).suppress);
    assert!(write_route(&WriteKind::Unpark { interactive: true }).suppress);
    assert!(!write_route(&place(TransitionKind::Instant)).suppress);
    assert!(!write_route(&place(TransitionKind::Animated)).suppress);
    assert!(write_route(&place(TransitionKind::Instant)).verify);
    assert!(!write_route(&place(TransitionKind::Animated)).verify);
}

/// The intent constructors carry the distinguishing kind: a park is not
/// an unpark and an unpark is not an ordinary place.
#[test]
fn park_and_unpark_intents_are_distinct_from_place() {
    let frame = Rect::new(10.0, 20.0, 30.0, 40.0);
    assert!(matches!(
        WriteIntent::park(frame).kind,
        WriteKind::Park { .. }
    ));
    assert!(matches!(
        WriteIntent::park_interactive(frame).kind,
        WriteKind::Park { interactive: true }
    ));
    assert!(matches!(
        WriteIntent::unpark(frame).kind,
        WriteKind::Unpark { .. }
    ));
    assert!(matches!(
        WriteIntent::unpark_interactive(frame).kind,
        WriteKind::Unpark { interactive: true }
    ));
}
