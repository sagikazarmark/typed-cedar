//! Attribute, context and tag values.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use cedar_policy::RestrictedExpression;

use crate::kinds::{self, Kind};

/// A Rust type usable as an attribute, context or tag value.
///
/// Implemented for strings, integers up to `i64`/`u32`, `bool`, sets, typed ids, records, the
/// extension types and (with features) ecosystem types. Implement it for your own types, or use
/// `#[cedar(with = ...)]` on a field for foreign types.
///
/// ```
/// pub struct Semver(String);
///
/// impl typed_cedar::CedarValue for Semver {
///     type Kind = typed_cedar::kinds::Str;   // the Cedar type: String
///     fn to_expr(&self) -> cedar_policy::RestrictedExpression {
///         cedar_policy::RestrictedExpression::new_string(self.0.clone())
///     }
/// }
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't be used as a Cedar value",
    label = "not a Cedar value",
    note = "Cedar values: strings, integers up to i64/u32, bool, sets, typed ids (`Uid<E>`, `#[derive(EntityId)]`), `#[derive(Record)]` structs and extension types",
    note = "for your own types implement `typed_cedar::CedarValue`; for foreign types use `#[cedar(with = path::to::module)]`"
)]
pub trait CedarValue {
    /// The Cedar type, as a kind marker ([`kinds::Long`], [`kinds::Set<kinds::Str>`], ...).
    /// It drives schema generation and the compile-time schema checks.
    type Kind: Kind;

    /// The value as a Cedar expression.
    fn to_expr(&self) -> RestrictedExpression;
}

/// Field-level values: a [`CedarValue`] is a required attribute, an `Option` of one an optional
/// attribute.
#[doc(hidden)]
pub trait AttrValue {
    const REQUIRED: bool;
    type Kind: Kind;
    fn __attr(&self) -> Option<RestrictedExpression>;
}

impl<T: CedarValue + ?Sized> AttrValue for T {
    const REQUIRED: bool = true;
    type Kind = T::Kind;
    fn __attr(&self) -> Option<RestrictedExpression> {
        Some(self.to_expr())
    }
}

impl<T: CedarValue> AttrValue for Option<T> {
    const REQUIRED: bool = false;
    type Kind = T::Kind;
    fn __attr(&self) -> Option<RestrictedExpression> {
        self.as_ref().map(CedarValue::to_expr)
    }
}

/// Field types usable as `#[cedar(tags)]`: maps with string keys.
#[doc(hidden)]
pub trait TagsField {
    type Kind: Kind;
    fn __tags(&self, out: &mut Vec<(String, RestrictedExpression)>);
}

impl<K: AsRef<str>, V: CedarValue> TagsField for BTreeMap<K, V> {
    type Kind = V::Kind;
    fn __tags(&self, out: &mut Vec<(String, RestrictedExpression)>) {
        out.extend(
            self.iter()
                .map(|(k, v)| (k.as_ref().to_owned(), v.to_expr())),
        );
    }
}

impl<K: AsRef<str>, V: CedarValue, S> TagsField for HashMap<K, V, S> {
    type Kind = V::Kind;
    fn __tags(&self, out: &mut Vec<(String, RestrictedExpression)>) {
        out.extend(
            self.iter()
                .map(|(k, v)| (k.as_ref().to_owned(), v.to_expr())),
        );
    }
}

impl<T: TagsField> TagsField for Option<T> {
    type Kind = T::Kind;
    fn __tags(&self, out: &mut Vec<(String, RestrictedExpression)>) {
        if let Some(t) = self {
            t.__tags(out);
        }
    }
}

// --- references and smart pointers ---------------------------------------------------------

macro_rules! forward_value {
    ($($ty:ty),*) => {$(
        impl<T: CedarValue + ?Sized> CedarValue for $ty {
            type Kind = T::Kind;
            fn to_expr(&self) -> RestrictedExpression { (**self).to_expr() }
        }
    )*};
}
forward_value!(&T, &mut T, Box<T>, Rc<T>, Arc<T>);

// --- primitives ------------------------------------------------------------------------------

impl CedarValue for str {
    type Kind = kinds::Str;
    fn to_expr(&self) -> RestrictedExpression {
        RestrictedExpression::new_string(self.to_owned())
    }
}

impl CedarValue for String {
    type Kind = kinds::Str;
    fn to_expr(&self) -> RestrictedExpression {
        RestrictedExpression::new_string(self.clone())
    }
}

impl CedarValue for Cow<'_, str> {
    type Kind = kinds::Str;
    fn to_expr(&self) -> RestrictedExpression {
        RestrictedExpression::new_string(self.to_string())
    }
}

impl CedarValue for bool {
    type Kind = kinds::Bool;
    fn to_expr(&self) -> RestrictedExpression {
        RestrictedExpression::new_bool(*self)
    }
}

macro_rules! long {
    ($($ty:ty),*) => {$(
        impl CedarValue for $ty {
            type Kind = kinds::Long;
            fn to_expr(&self) -> RestrictedExpression { RestrictedExpression::new_long(i64::from(*self)) }
        }
    )*};
}
long!(i8, i16, i32, i64, u8, u16, u32);

// --- sets ------------------------------------------------------------------------------------

fn set<'a, T: CedarValue + 'a>(items: impl IntoIterator<Item = &'a T>) -> RestrictedExpression {
    RestrictedExpression::new_set(items.into_iter().map(CedarValue::to_expr))
}

impl<T: CedarValue> CedarValue for [T] {
    type Kind = kinds::Set<T::Kind>;
    fn to_expr(&self) -> RestrictedExpression {
        set(self)
    }
}

impl<T: CedarValue, const N: usize> CedarValue for [T; N] {
    type Kind = kinds::Set<T::Kind>;
    fn to_expr(&self) -> RestrictedExpression {
        set(self)
    }
}

impl<T: CedarValue> CedarValue for Vec<T> {
    type Kind = kinds::Set<T::Kind>;
    fn to_expr(&self) -> RestrictedExpression {
        set(self)
    }
}

impl<T: CedarValue> CedarValue for BTreeSet<T> {
    type Kind = kinds::Set<T::Kind>;
    fn to_expr(&self) -> RestrictedExpression {
        set(self)
    }
}

impl<T: CedarValue, S> CedarValue for HashSet<T, S> {
    type Kind = kinds::Set<T::Kind>;
    fn to_expr(&self) -> RestrictedExpression {
        set(self)
    }
}

// --- std extension values ------------------------------------------------------------------

#[cfg(feature = "ipaddr")]
mod ip {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use super::*;

    macro_rules! ip {
        ($($ty:ty),*) => {$(
            impl CedarValue for $ty {
                type Kind = kinds::IpAddr;
                fn to_expr(&self) -> RestrictedExpression { RestrictedExpression::new_ip(self.to_string()) }
            }
        )*};
    }
    ip!(IpAddr, Ipv4Addr, Ipv6Addr);
}

#[cfg(feature = "datetime")]
impl CedarValue for std::time::Duration {
    type Kind = kinds::Duration;
    /// Cedar durations have millisecond precision; sub-millisecond parts are truncated, and
    /// durations above `i64::MAX` milliseconds saturate.
    fn to_expr(&self) -> RestrictedExpression {
        let ms = i64::try_from(self.as_millis()).unwrap_or(i64::MAX);
        crate::types::Duration::from_millis(ms).to_expr()
    }
}
