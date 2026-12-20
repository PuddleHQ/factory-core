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
