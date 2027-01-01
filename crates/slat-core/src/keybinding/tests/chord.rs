use super::super::{KeyChord, KeyChordError};
use crate::KeyModifiers;

#[test]
fn parses_all_modifier_spellings_and_canonicalizes_order() {
    let chord = KeyChord::parse("cmd+alt+ctrl+shift+h").unwrap();
    assert!(chord.modifiers.contains(KeyModifiers::COMMAND));
    assert!(chord.modifiers.contains(KeyModifiers::OPTION));
    assert!(chord.modifiers.contains(KeyModifiers::CONTROL));
    assert!(chord.modifiers.contains(KeyModifiers::SHIFT));
    assert_eq!(chord.key_code, 4);
    assert_eq!(chord.to_string(), "ctrl+alt+shift+cmd+h");
    assert_eq!(
        KeyChord::parse("command+h").unwrap().modifiers,
        KeyModifiers::COMMAND
    );
    assert_eq!(
        KeyChord::parse("opt+h").unwrap().modifiers,
        KeyModifiers::OPTION
    );
    assert_eq!(
        KeyChord::parse("control+h").unwrap().modifiers,
        KeyModifiers::CONTROL
    );
}

#[test]
fn parses_every_documented_key_name() {
    let names = [
        "a",
        "z",
        "0",
        "9",
        "left",
        "right",
        "up",
        "down",
        "home",
        "end",
        "space",
        "tab",
        "return",
        "escape",
        "minus",
        "equal",
        "comma",
        "period",
        "slash",
        "semicolon",
        "quote",
        "backslash",
        "grave",
        "leftbracket",
        "rightbracket",
    ];
    for name in names {
        assert_eq!(KeyChord::parse(name).unwrap().key_name, name);
    }
    assert_eq!(KeyChord::parse("esc").unwrap().key_name, "escape");
}

#[test]
fn all_letters_digits_arrows_and_punctuation_have_distinct_physical_codes() {
    let letters = "abcdefghijklmnopqrstuvwxyz"
        .chars()
        .map(|letter| letter.to_string())
        .collect::<Vec<_>>();
    let mut letter_codes = letters
        .iter()
        .map(|letter| KeyChord::parse(letter).unwrap().key_code)
        .collect::<Vec<_>>();
    letter_codes.sort_unstable();
    letter_codes.dedup();
    assert_eq!(letter_codes.len(), 26);

    let digits = "0123456789"
        .chars()
        .map(|digit| digit.to_string())
        .collect::<Vec<_>>();
    let mut digit_codes = digits
        .iter()
        .map(|digit| KeyChord::parse(digit).unwrap().key_code)
        .collect::<Vec<_>>();
    digit_codes.sort_unstable();
    digit_codes.dedup();
    assert_eq!(digit_codes.len(), 10);

    assert_eq!(KeyChord::parse("h").unwrap().key_code, 4);
    assert_eq!(KeyChord::parse("space").unwrap().key_code, 49);
    assert_eq!(KeyChord::parse("left").unwrap().key_code, 123);
    assert_eq!(KeyChord::parse("right").unwrap().key_code, 124);
    assert_eq!(KeyChord::parse("down").unwrap().key_code, 125);
    assert_eq!(KeyChord::parse("up").unwrap().key_code, 126);
    assert_eq!(KeyChord::parse("minus").unwrap().key_code, 27);
    assert_eq!(KeyChord::parse("rightbracket").unwrap().key_code, 30);
    assert_eq!(KeyChord::parse("[").unwrap().key_name, "leftbracket");
    assert_eq!(KeyChord::parse("[").unwrap().key_code, 33);
    assert_eq!(KeyChord::parse("]").unwrap().key_name, "rightbracket");
    assert_eq!(KeyChord::parse("]").unwrap().key_code, 30);
    assert_eq!(KeyChord::parse("home").unwrap().key_code, 115);
    assert_eq!(KeyChord::parse("end").unwrap().key_code, 119);
    assert_eq!(KeyChord::parse("grave").unwrap().key_code, 50);
}

#[test]
fn parsing_is_case_insensitive_and_tolerates_redundant_separators() {
    let canonical = KeyChord::parse("cmd+alt+h").unwrap();
    assert_eq!(KeyChord::parse("CMD+ALT+H").unwrap(), canonical);
    assert_eq!(KeyChord::parse("alt+command+h").unwrap(), canonical);
    assert_eq!(
        KeyChord::parse("cmd++h+").unwrap(),
        KeyChord::parse("cmd+h").unwrap()
    );
    assert_eq!(KeyChord::parse(" cmd + alt + h ").unwrap(), canonical);
    assert_eq!(KeyChord::parse(&canonical.to_string()).unwrap(), canonical);
}

#[test]
fn rejects_bad_chords_with_offending_tokens() {
    assert_eq!(KeyChord::parse(""), Err(KeyChordError::EmptyChord));
    assert_eq!(KeyChord::parse("cmd+alt"), Err(KeyChordError::NoKey));
    assert!(matches!(
        KeyChord::parse("hyper+h"),
        Err(KeyChordError::UnknownModifier(token)) if token == "hyper"
    ));
    assert!(matches!(
        KeyChord::parse("cmd+nosuchkey"),
        Err(KeyChordError::UnknownKey(token)) if token == "nosuchkey"
    ));
    assert!(matches!(
        KeyChord::parse("cmd+command+h"),
        Err(KeyChordError::DuplicateModifier(token)) if token == "command"
    ));
}
