//! Postgres refuses U+0000 in `text` and in a `jsonb` string. A recorded
//! string can hold one, since a daemon message is content the core does not
//! choose, and a refused insert would stall that host's ack stream for ever.
//! So every string is escaped on its way into Postgres and restored on its
//! way out: an append never fails on content.
//!
//! U+0000 is stored as `ESCAPE` then `0`, and `ESCAPE` as itself twice. A
//! string with neither character is stored as it is.

use serde_json::Value;
use std::borrow::Cow;

/// A private-use character, so ordinary text does not contain it.
const ESCAPE: char = '\u{E000}';

pub(crate) fn escape(text: &str) -> Cow<'_, str> {
    if !text.contains(['\0', ESCAPE]) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 1);
    for c in text.chars() {
        match c {
            '\0' => out.extend([ESCAPE, '0']),
            ESCAPE => out.extend([ESCAPE, ESCAPE]),
            other => out.push(other),
        }
    }
    Cow::Owned(out)
}

#[expect(
    clippy::match_same_arms,
    reason = "a doubled escape and a trailing escape both decode to one escape, for different reasons"
)]
pub(crate) fn unescape(text: &str) -> Cow<'_, str> {
    if !text.contains(ESCAPE) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != ESCAPE {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('0') => out.push('\0'),
            Some(ESCAPE) => out.push(ESCAPE),
            // `escape` writes neither of these: the text is kept as found.
            Some(other) => out.extend([ESCAPE, other]),
            None => out.push(ESCAPE),
        }
    }
    Cow::Owned(out)
}

/// Escapes every string of `value`, object keys included.
pub(crate) fn escape_json(value: Value) -> Value {
    map_strings(value, escape)
}

pub(crate) fn unescape_json(value: Value) -> Value {
    map_strings(value, unescape)
}

fn map_strings(value: Value, map: fn(&str) -> Cow<'_, str>) -> Value {
    let mapped = |text: String| match map(&text) {
        Cow::Borrowed(_) => text,
        Cow::Owned(changed) => changed,
    };
    match value {
        Value::String(text) => Value::String(mapped(text)),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| map_strings(item, map))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(key, item)| (mapped(key), map_strings(item, map)))
                .collect(),
        ),
        other @ (Value::Null | Value::Bool(_) | Value::Number(_)) => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plain_text_is_stored_as_it_is() {
        assert!(matches!(escape("plain"), Cow::Borrowed("plain")));
        assert!(matches!(unescape("plain"), Cow::Borrowed("plain")));
    }

    #[test]
    fn a_nul_and_the_escape_round_trip() {
        let text = "a\0b\u{E000}c";

        let stored = escape(text);

        assert_eq!(stored, "a\u{E000}0b\u{E000}\u{E000}c");
        assert_eq!(unescape(&stored), text);
    }

    #[test]
    fn an_escape_that_escape_never_writes_is_kept_as_found() {
        assert_eq!(unescape("a\u{E000}x"), "a\u{E000}x");
        assert_eq!(unescape("a\u{E000}"), "a\u{E000}");
    }

    #[test]
    fn every_string_of_a_json_value_is_escaped_keys_included() {
        let value = json!({"k\0": ["v\0", 1, null, true, {"n": "\u{E000}"}]});

        let stored = escape_json(value.clone());

        assert_eq!(
            stored,
            json!({"k\u{E000}0": ["v\u{E000}0", 1, null, true, {"n": "\u{E000}\u{E000}"}]})
        );
        assert_eq!(unescape_json(stored), value);
    }
}
