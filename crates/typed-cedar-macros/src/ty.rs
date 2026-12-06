//! Syntactic analysis of field types: mapping rules the macro can enforce from tokens alone, and
//! the obvious Cedar type of std types (for schema checks).

use syn::{GenericArgument, PathArguments, Type};

/// The last path segment's identifier and its generic type arguments.
fn last_segment(ty: &Type) -> Option<(String, Vec<&Type>)> {
    let Type::Path(p) = ty else { return None };
    if p.qself.is_some() {
        return None;
    }
    let seg = p.path.segments.last()?;
    let args = match &seg.arguments {
        PathArguments::AngleBracketed(a) => a
            .args
            .iter()
            .filter_map(|a| match a {
                GenericArgument::Type(t) => Some(t),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    Some((seg.ident.to_string(), args))
}

/// Whether the path is a bare identifier or rooted in `std`/`core`/`alloc`.
fn is_std_path(ty: &Type) -> bool {
    let Type::Path(p) = ty else { return false };
    let segs: Vec<String> = p
        .path
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect();
    segs.len() == 1 || matches!(segs[0].as_str(), "std" | "core" | "alloc")
}

/// `Option<T>` gives `T`.
pub fn strip_option(ty: &Type) -> Option<&Type> {
    match last_segment(ty)? {
        (name, args) if name == "Option" && args.len() == 1 => Some(args[0]),
        _ => None,
    }
}

/// Strips references and groups.
pub fn peel(ty: &Type) -> &Type {
    match ty {
        Type::Reference(r) => peel(&r.elem),
        Type::Group(g) => peel(&g.elem),
        Type::Paren(p) => peel(&p.elem),
        other => other,
    }
}

pub fn mentions(ty: &Type, ident: &str) -> bool {
    quote::ToTokens::to_token_stream(ty)
        .into_iter()
        .any(|t| matches!(t, proc_macro2::TokenTree::Ident(i) if i == ident))
        || quote::ToTokens::to_token_stream(ty)
            .to_string()
            .contains(ident)
}

/// Mapping-rule violations visible in the tokens, as a message with a hint.
pub fn check_value_type(ty: &Type, is_tags: bool) -> Option<String> {
    let ty = peel(ty);
    if let Some(inner) = strip_option(ty) {
        if strip_option(peel(inner)).is_some() {
            return Some(
                "nested `Option` has no Cedar equivalent; an attribute is either present or absent"
                    .into(),
            );
        }
        return check_inner(peel(inner), is_tags);
    }
    check_inner(ty, is_tags)
}

fn check_inner(ty: &Type, is_tags: bool) -> Option<String> {
    let (name, args) = last_segment(ty)?;
    let std = is_std_path(ty);
    match name.as_str() {
        "HashMap" | "BTreeMap" | "IndexMap" if !is_tags => Some(
            "Cedar has no map type; use `#[cedar(tags)]` for entity tags (one per entity), or a `#[derive(Record)]` struct".into(),
        ),
        "u64" | "usize" | "u128" | "i128" | "isize" if std => Some(format!(
            "`{name}` may not fit in a Cedar Long (i64); use `i64`, or a computed attribute (`#[cedar(attr(name = \"...\", with = ...))]`) that converts it"
        )),
        "f32" | "f64" if std => Some(format!(
            "Cedar has no floating-point type; use `typed_cedar::types::Decimal` (4 decimal places) instead of `{name}`"
        )),
        "Option" => Some("`Option` is only allowed at the top level of an attribute (an optional attribute)".into()),
        "Vec" | "HashSet" | "BTreeSet" | "Box" if args.len() == 1 => {
            let elem = peel(args[0]);
            if strip_option(elem).is_some() {
                Some("a set can't contain optional values (`Option` inside a collection)".into())
            } else {
                check_inner(elem, false)
            }
        }
        _ => None,
    }
}

/// The obvious Cedar type of a std type, for schema checks. `None` when the type isn't
/// unambiguous (user types, aliases, ids): those are left to rustc.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Obvious {
    Str,
    Long,
    Bool,
    Set(Box<Obvious>),
    /// A set whose element type isn't obvious.
    SetOfUnknown,
    IpAddr,
}

impl Obvious {
    pub fn describe(&self) -> String {
        match self {
            Obvious::Str => "String".into(),
            Obvious::Long => "Long".into(),
            Obvious::Bool => "Bool".into(),
            Obvious::Set(e) => format!("Set<{}>", e.describe()),
            Obvious::SetOfUnknown => "Set<_>".into(),
            Obvious::IpAddr => "ipaddr".into(),
        }
    }

    /// Whether the whole type is known (otherwise rustc checks the rest).
    pub fn is_complete(&self) -> bool {
        match self {
            Obvious::Set(e) => e.is_complete(),
            Obvious::SetOfUnknown => false,
            _ => true,
        }
    }

    /// Whether this is compatible with a schema type.
    pub fn matches(&self, t: &typed_cedar_ir::Type) -> bool {
        use typed_cedar_ir::Type as T;
        match (self, t) {
            (Obvious::Str, T::String) | (Obvious::Long, T::Long) | (Obvious::Bool, T::Bool) => true,
            (Obvious::IpAddr, T::Extension(n)) => n == "ipaddr",
            (Obvious::Set(e), T::Set(t)) => e.matches(t),
            (Obvious::SetOfUnknown, T::Set(_)) => true,
            _ => false,
        }
    }
}

pub fn obvious(ty: &Type) -> Option<Obvious> {
    let ty = peel(ty);
    if let Type::Slice(s) = ty {
        return Some(obvious(&s.elem).map_or(Obvious::SetOfUnknown, |e| Obvious::Set(Box::new(e))));
    }
    if let Type::Array(a) = ty {
        return Some(obvious(&a.elem).map_or(Obvious::SetOfUnknown, |e| Obvious::Set(Box::new(e))));
    }
    let (name, args) = last_segment(ty)?;
    let Type::Path(p) = ty else { return None };
    let path: Vec<String> = p
        .path
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect();
    if !is_std_path(ty) {
        return None;
    }
    Some(match name.as_str() {
        "String" | "str" => Obvious::Str,
        "Cow" if args.len() == 1 && obvious(args[0]) == Some(Obvious::Str) => Obvious::Str,
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" => Obvious::Long,
        "bool" => Obvious::Bool,
        "Vec" | "HashSet" | "BTreeSet" if args.len() == 1 => {
            obvious(args[0]).map_or(Obvious::SetOfUnknown, |e| Obvious::Set(Box::new(e)))
        }
        "Box" if args.len() == 1 => return obvious(args[0]),
        "IpAddr" | "Ipv4Addr" | "Ipv6Addr" if path.len() > 1 => Obvious::IpAddr,
        _ => return None,
    })
}
