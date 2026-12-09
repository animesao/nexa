//! The canonical encoding, written by hand.
//!
//! This module exists because *every property the plan digest promises is a property of the
//! encoder*, and a `#[derive(Serialize)]` gives none of them by default:
//!
//! | Property | How a derive fails it | What happens here |
//! |---|---|---|
//! | fixed field order | follows struct declaration order, which refactoring reorders silently | append calls are in one function, in the documented order |
//! | `None` differs from absent | `skip_serializing_if` makes them the same bytes | a `None` writes `null` explicitly |
//! | empty differs from absent | same | an empty list writes `[]` |
//! | readable formatting cannot change bytes | pretty vs compact differ | one encoder, no whitespace at all |
//! | no float fields | a `f64` serialises as `1.0`/`1` depending on serde | the value type has no float constructors |
//! | deterministic ordering of unordered collections | `HashMap` iteration order | every collection becomes a [`Value::List`] ordered by [`canonical_key`] |
//!
//! The value type is deliberately tiny and closed. There is no way to represent a number with a
//! fractional part, no way to represent a map (which would reintroduce key ordering questions), and
//! no way to inject pre-rendered bytes.
//!
//! ## The one thing a hand-written encoder is worse at
//!
//! A derive cannot forget a field; a hand-written encoder can, and the omission is invisible
//! because the output is still valid. That risk is covered by tests rather than by comments:
//! [`crate::install_plan::tests`] has a per-field sensitivity test that changes one field at a time
//! and asserts the digest moves, so a field omitted from this module turns a test red instead of
//! silently leaving the digest blind to it.

use std::fmt::Write as _;

/// A JSON value that can be written canonically.
///
/// Closed on purpose: no floats, no maps, no raw output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    /// A string, escaped as JSON requires and nothing more.
    Str(String),
    /// An unsigned integer.
    Uint(u64),
    /// A list. Order is the caller's, and callers sort what is unordered.
    List(Vec<Self>),
    /// An object. Order is the order the encoder pushed, which is the documented field order.
    Object(Vec<(&'static str, Self)>),
    /// Explicit `null`: a field that is present and states nothing.
    Null,
}

impl Value {
    /// Start an object by pushing fields in the documented order.
    pub(crate) fn object<const N: usize>(fields: [(&'static str, Self); N]) -> Self {
        Self::Object(fields.into_iter().collect())
    }

    /// Wrap a string.
    pub(crate) fn str(value: impl Into<String>) -> Self {
        Self::Str(value.into())
    }

    /// A present string, or an explicit `null`.
    ///
    /// The `null` is the entire point: there is no "leave the key out" constructor, so a caller
    /// cannot express absence and `None` cannot collide with a missing field. `""` is a third
    /// distinct value - a field that is present and empty - and stays `""`.
    pub(crate) fn opt_str(value: Option<&str>) -> Self {
        value.map_or(Self::Null, Self::str)
    }

    /// A list of strings.
    #[allow(dead_code)]
    pub(crate) fn strings(items: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::List(
            items
                .into_iter()
                .map(|item| Self::Str(item.into()))
                .collect(),
        )
    }

    /// A list of already-built values.
    #[allow(dead_code)]
    pub(crate) fn list(items: impl IntoIterator<Item = Self>) -> Self {
        Self::List(items.into_iter().collect())
    }

    /// Write the value as canonical JSON: no whitespace, fixed order, escaped strings.
    pub(crate) fn write(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Str(value) => write_string(value, out),
            Self::Uint(number) => {
                let _ = write!(out, "{number}");
            }
            Self::List(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Self::Object(fields) => {
                out.push('{');
                for (index, (name, value)) in fields.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    write_string(name, out);
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
        }
    }
}

/// Escape and quote a string, per RFC 8259 §7.
///
/// Only the characters JSON *requires* escaping are escaped. `<` and `>` are left alone: escaping
/// them would be a defence against HTML embedding that the plan does not claim and that would make
/// the bytes depend on a policy outside this module.
fn write_string(value: &str, out: &mut String) {
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            // Control characters have no short form, so they are written as `\u00XX`.
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The sort key for a value that must be ordered.
///
/// Used for collections whose order in memory is not meaningful (the reasons a plan lists, the
/// items in a caveat). Ordering by this key is total and depends only on the value's own bytes, so
/// two plans built from the same input encode identically whatever order the collections arrived in.
pub(crate) fn canonical_key(value: &Value) -> String {
    let mut buffer = String::new();
    value.write(&mut buffer);
    buffer
}

/// Sort a list of values by their canonical key, dropping nothing.
///
/// Sorting by the encoded form of each element (rather than by a field a caller chose) means a
/// collection cannot be ordered by something that is not part of what gets hashed.
pub(crate) fn sorted_list(items: impl IntoIterator<Item = Value>) -> Value {
    let mut items: Vec<Value> = items.into_iter().collect();
    items.sort_by_cached_key(canonical_key);
    Value::List(items)
}

/// The canonical bytes of a value.
pub(crate) fn to_bytes(value: &Value) -> Vec<u8> {
    let mut buffer = String::new();
    value.write(&mut buffer);
    buffer.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(value: &Value) -> String {
        let mut buffer = String::new();
        value.write(&mut buffer);
        buffer
    }

    #[test]
    fn fields_are_written_in_the_order_they_were_pushed() {
        let value = Value::object([("b", Value::str("2")), ("a", Value::str("1"))]);
        assert_eq!(encode(&value), r#"{"b":"2","a":"1"}"#);
    }

    #[test]
    fn there_is_no_whitespace_to_pretty_print() {
        let value = Value::object([
            ("list", Value::strings(["x", "y"])),
            ("number", Value::Uint(7)),
        ]);
        assert_eq!(encode(&value), r#"{"list":["x","y"],"number":7}"#);
    }

    #[test]
    fn strings_escape_only_what_json_requires() {
        let value = Value::str("a\"b\\c\nd\te\u{1}f<g>");
        assert_eq!(encode(&value), r#""a\"b\\c\nd\te\u0001f<g>""#);
    }

    #[test]
    fn empty_is_not_absent() {
        assert_eq!(encode(&Value::opt_str(Some(""))), r#""""#);
        assert_eq!(encode(&Value::opt_str(Some("x"))), r#""x""#);
        assert_ne!(
            encode(&Value::opt_str(Some(""))),
            encode(&Value::opt_str(None))
        );
    }

    #[test]
    fn a_missing_value_encodes_as_null_not_an_omitted_key() {
        let absent = Value::object([("a", Value::opt_str(None))]);
        assert_eq!(encode(&absent), r#"{"a":null}"#);
    }

    #[test]
    fn an_empty_list_is_written_rather_than_omitted() {
        let value = Value::object([("a", Value::strings(std::iter::empty::<String>()))]);
        assert_eq!(encode(&value), r#"{"a":[]}"#);
    }

    #[test]
    fn a_sorted_list_does_not_depend_on_input_order() {
        let forwards = sorted_list([Value::str("b"), Value::str("a"), Value::str("c")]);
        let backwards = sorted_list([Value::str("c"), Value::str("a"), Value::str("b")]);
        assert_eq!(encode(&forwards), encode(&backwards));
        assert_eq!(encode(&forwards), r#"["a","b","c"]"#);
    }

    #[test]
    fn sorting_is_by_bytes_so_two_lists_with_different_elements_differ() {
        let one = sorted_list([Value::str("a"), Value::str("b")]);
        let two = sorted_list([Value::str("a"), Value::str("b"), Value::str("b")]);
        assert_ne!(encode(&one), encode(&two));
    }

    /// Independent canonical byte vectors with hardcoded expected values. These do NOT
    /// self-consistently compare two calls to the same encoder — they assert exact bytes,
    /// so a misconfigured encoder cannot pass them by agreeing with itself.
    #[test]
    fn canonical_bytes_match_independent_vector_simple_object() {
        let value = Value::object([("a", Value::Uint(1)), ("b", Value::str("hello"))]);
        assert_eq!(encode(&value), r#"{"a":1,"b":"hello"}"#);
    }

    #[test]
    fn canonical_bytes_match_independent_vector_null_and_empty() {
        let value = Value::object([
            ("absent", Value::opt_str(None)),
            ("empty", Value::opt_str(Some(""))),
            ("list", Value::strings(std::iter::empty::<String>())),
        ]);
        assert_eq!(encode(&value), r#"{"absent":null,"empty":"","list":[]}"#);
    }

    #[test]
    fn canonical_bytes_match_independent_vector_sorted_list() {
        let value = Value::object([(
            "items",
            sorted_list([Value::str("b"), Value::str("a"), Value::str("c")]),
        )]);
        assert_eq!(encode(&value), r#"{"items":["a","b","c"]}"#);
    }

    #[test]
    fn canonical_bytes_match_independent_vector_unicode_utf8() {
        // Non-ASCII characters are written as raw UTF-8 bytes, not escaped.
        // café = c a f \xc3\xa9 (U+00E9 encoded as UTF-8)
        let value = Value::object([("name", Value::str("caf\u{e9}"))]);
        assert_eq!(encode(&value).into_bytes(), b"{\"name\":\"caf\xc3\xa9\"}");
    }

    #[test]
    fn canonical_bytes_match_independent_vector_emoji() {
        // Emoji are written as raw UTF-8 bytes. 🎉 = \xf0\x9f\x8e\x89 (U+1F389)
        let value = Value::object([("name", Value::str("\u{1f389}"))]);
        assert_eq!(
            encode(&value).into_bytes(),
            b"{\"name\":\"\xf0\x9f\x8e\x89\"}"
        );
    }

    #[test]
    fn canonical_bytes_match_independent_vector_escaped_string() {
        let value = Value::str("a\"b\\c");
        assert_eq!(encode(&value), "\"a\\\"b\\\\c\"");
    }

    #[test]
    fn canonical_bytes_match_independent_vector_control_chars() {
        // Control characters U+0000-U+001F are escaped as \u00XX.
        // U+007f (DEL) is NOT < 0x20, so it is written as-is (raw byte 0x7f).
        let value = Value::str("a\u{1}b\u{7f}c");
        assert_eq!(encode(&value).into_bytes(), b"\"a\\u0001b\x7fc\"");
    }

    /// Full plan-shaped canonical encoding: every field in documented order, with
    /// `None` encoded as `null` and empty collections as `[]`.
    #[test]
    fn canonical_bytes_match_independent_vector_plan_shape() {
        let value = Value::object([
            ("plan_version", Value::Uint(1)),
            ("name", Value::str("firefox")),
            ("version", Value::str("128.0")),
            ("package_type", Value::str("artifact")),
            ("source_id", Value::str("github")),
            ("source_kind", Value::str("github")),
            ("provenance_fingerprint", Value::str("git:github/")),
            (
                "compatibility",
                Value::object([
                    ("verdict", Value::str("compatible")),
                    ("permits_install", Value::str("true")),
                    ("unmet_fields", sorted_list([])),
                    ("unmodelled", sorted_list([])),
                ]),
            ),
            ("trust_level", Value::str("official")),
            (
                "trust_basis",
                Value::object([
                    ("metadata_origin", Value::str("source-api")),
                    ("trust_floor_met", Value::str("true")),
                    ("consent_required", Value::str("false")),
                ]),
            ),
            ("backend_id", Value::str("nix")),
            ("artifact", Value::Null),
            (
                "intent",
                Value::object([
                    ("action", Value::str("install")),
                    ("version_constraint", Value::opt_str(None)),
                    ("source_constraint", Value::opt_str(None)),
                ]),
            ),
        ]);
        assert_eq!(
            encode(&value),
            r#"{"plan_version":1,"name":"firefox","version":"128.0","package_type":"artifact","source_id":"github","source_kind":"github","provenance_fingerprint":"git:github/","compatibility":{"verdict":"compatible","permits_install":"true","unmet_fields":[],"unmodelled":[]},"trust_level":"official","trust_basis":{"metadata_origin":"source-api","trust_floor_met":"true","consent_required":"false"},"backend_id":"nix","artifact":null,"intent":{"action":"install","version_constraint":null,"source_constraint":null}}"#
        );
    }
}
