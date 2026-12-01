use saphyr_parser::Event;

pub(super) enum Plain {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
}

pub(super) fn resolve_plain(value: &str) -> Plain {
    match value {
        "" | "~" | "null" | "Null" | "NULL" => Plain::Null,
        "true" | "True" | "TRUE" => Plain::Bool(true),
        "false" | "False" | "FALSE" => Plain::Bool(false),
        _ => {
            if let Some(number) = parse_int(value) {
                Plain::Number(number)
            } else if let Some(number) = parse_float(value) {
                Plain::Number(number)
            } else {
                Plain::String(value.to_owned())
            }
        }
    }
}

pub(super) fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "true" | "True" | "TRUE" => Some(true),
        "false" | "False" | "FALSE" => Some(false),
        _ => None,
    }
}

fn split_sign(value: &str) -> (f64, &str) {
    if let Some(rest) = value.strip_prefix('-') {
        (-1.0, rest)
    } else if let Some(rest) = value.strip_prefix('+') {
        (1.0, rest)
    } else {
        (1.0, value)
    }
}

pub(super) fn parse_int(value: &str) -> Option<f64> {
    let (sign, rest) = split_sign(value);
    let (radix, digits) = if let Some(digits) = rest.strip_prefix("0x") {
        (16, digits)
    } else if let Some(digits) = rest.strip_prefix("0o") {
        (8, digits)
    } else if !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()) {
        (10, rest)
    } else {
        return None;
    };
    if digits.is_empty() {
        return None;
    }
    let parsed = if radix == 10 {
        rest.parse::<f64>().ok()?
    } else {
        i64::from_str_radix(digits, radix).ok()? as f64
    };
    Some(sign * parsed)
}

pub(super) fn parse_float(value: &str) -> Option<f64> {
    match value {
        ".inf" | "+.inf" | ".Inf" | "+.Inf" | ".INF" | "+.INF" => return Some(f64::INFINITY),
        "-.inf" | "-.Inf" | "-.INF" => return Some(f64::NEG_INFINITY),
        ".nan" | ".NaN" | ".NAN" => return Some(f64::NAN),
        _ => {}
    }
    // A YAML float needs a decimal point or an exponent; a bare integer was
    // already handled by `parse_int` and must not silently become a float.
    if !value.contains('.') && !value.contains('e') && !value.contains('E') {
        return None;
    }
    if !value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'+' | b'-' | b'.' | b'e' | b'E'))
    {
        return None;
    }
    value.parse::<f64>().ok()
}

pub(super) fn event_name(event: &Event<'_>) -> &'static str {
    match event {
        Event::Nothing => "nothing",
        Event::StreamStart => "the start of the stream",
        Event::StreamEnd => "the end of the stream",
        Event::DocumentStart(_) => "a document start",
        Event::DocumentEnd => "a document end",
        Event::Alias(_) => "an alias",
        Event::Scalar(..) => "a scalar",
        Event::SequenceStart(..) => "a sequence start",
        Event::SequenceEnd => "a sequence end",
        Event::MappingStart(..) => "a mapping start",
        Event::MappingEnd => "a mapping end",
    }
}
