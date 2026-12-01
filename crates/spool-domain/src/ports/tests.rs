use super::ReadError;

#[test]
fn read_failures_have_distinguishable_messages() {
    assert_eq!(
        ReadError::AccessibilityDenied.to_string(),
        "Accessibility permission is not granted"
    );
    assert_eq!(
        ReadError::Timeout("window read".into()).to_string(),
        "window read timed out"
    );
    assert_eq!(
        ReadError::Unavailable("window constraints".into()).to_string(),
        "window constraints is unavailable"
    );
}
