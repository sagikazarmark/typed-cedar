//! Cedar names and the Rust identifiers generated for them.

use crate::case;

/// `join("PhotoApp", "User")` is `PhotoApp::User`; `join("", "User")` is `User`.
pub fn join(ns: &str, base: &str) -> String {
    if ns.is_empty() {
        base.to_owned()
    } else {
        format!("{ns}::{base}")
    }
}

/// Splits a full name into namespace and basename.
pub fn split(full: &str) -> (&str, &str) {
    full.rsplit_once("::").unwrap_or(("", full))
}

/// The name as written inside namespace `ns`: the basename if it lives there, the full name otherwise.
pub fn relative<'a>(full: &'a str, ns: &str) -> &'a str {
    match full.rsplit_once("::") {
        Some((n, base)) if n == ns => base,
        _ => full,
    }
}

/// Whether `s` is a valid Cedar identifier (`[_a-zA-Z][_a-zA-Z0-9]*`).
pub fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

/// Whether `s` is a valid (possibly namespaced) Cedar name.
pub fn is_name(s: &str) -> bool {
    !s.is_empty() && s.split("::").all(is_ident)
}

/// Cedar's reserved identifiers, which can't be used as type names.
pub const RESERVED: [&str; 12] = [
    "Bool",
    "Boolean",
    "Entity",
    "Extension",
    "Long",
    "Record",
    "Set",
    "String",
    "__cedar",
    "in",
    "true",
    "false",
];

/// Attribute names render bare when they're identifiers and quoted otherwise.
pub fn attr_display(name: &str) -> String {
    if is_ident(name) {
        name.to_owned()
    } else {
        format!("{name:?}")
    }
}

/// Rust keywords (all editions), which need `r#` or a rename.
pub const RUST_KEYWORDS: [&str; 51] = [
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "gen", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut",
    "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while", "abstract", "become", "box", "do", "final", "macro",
    "override", "priv", "typeof", "unsized", "virtual", "yield",
];

pub fn is_rust_keyword(s: &str) -> bool {
    RUST_KEYWORDS.contains(&s)
}

/// Turns arbitrary text into a Rust identifier stem: invalid characters become `_`.
fn sanitize(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

/// A Rust identifier that is not a keyword (`self`, `Self`, `crate`, `super` get a `_` suffix,
/// other keywords too, since `r#` can't be used everywhere generated names appear).
fn not_keyword(s: String) -> String {
    if is_rust_keyword(&s) {
        format!("{s}_")
    } else {
        s
    }
}

/// The Rust module for a namespace: `PhotoApp::Admin` becomes `photo_app::admin`, as path segments.
/// The empty namespace has no segments.
pub fn namespace_module(ns: &str) -> Vec<String> {
    if ns.is_empty() {
        return Vec::new();
    }
    ns.split("::")
        .map(|seg| not_keyword(case::to_snake(&sanitize(seg))))
        .collect()
}

/// The Rust type identifier for an entity or common type basename (kept as is when possible).
pub fn type_ident(base: &str) -> String {
    let s = sanitize(base);
    let s = if s.starts_with(|c: char| c.is_ascii_lowercase()) {
        case::to_pascal(&s)
    } else {
        s
    };
    not_keyword(s)
}

/// The Rust struct identifier for an action id: `viewPhoto` and `view-photo` become `ViewPhoto`.
pub fn action_ident(id: &str) -> String {
    not_keyword(case::to_pascal(&sanitize(id)))
}

/// The Rust field identifier for an attribute: `jobLevel` becomes `job_level`.
pub fn field_ident(attr: &str) -> String {
    not_keyword(case::to_snake(&sanitize(attr)))
}

/// The Rust variant identifier for an enum entity id: `public` becomes `Public`.
pub fn variant_ident(id: &str) -> String {
    not_keyword(case::to_pascal(&sanitize(id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idents() {
        assert_eq!(namespace_module("PhotoApp::Admin"), ["photo_app", "admin"]);
        assert_eq!(type_ident("User"), "User");
        assert_eq!(type_ident("user"), "User");
        assert_eq!(action_ident("viewPhoto"), "ViewPhoto");
        assert_eq!(action_ident("view-photo"), "ViewPhoto");
        assert_eq!(action_ident("view photo"), "ViewPhoto");
        assert_eq!(field_ident("jobLevel"), "job_level");
        assert_eq!(field_ident("type"), "type_");
        assert_eq!(field_ident("2fa"), "_2fa");
        assert_eq!(variant_ident("public"), "Public");
    }
}
