//! Attribute, context and tag values.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

#[cfg(feature = "engine")]
use cedar_policy::RestrictedExpression;

use crate::kinds;

/// The Cedar type of a Rust value, for compile-time schema checks.
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no Cedar value type",
    label = "not a Cedar value",
    note = "use `Uid<E>` for entity references; for your own values derive `CedarValue` or implement `ValueType`"
)]
pub trait ValueType {
    /// A marker such as [`kinds::Long`] or [`kinds::Entity`].
    type Kind;
}

/// A Rust type usable as an attribute, context or tag value.
///
/// Implemented for strings, integers up to `i64`/`u32`, `bool`, sets, typed ids, records, the
/// extension types and (with features) ecosystem types. Implement it for your own types, or use
/// `#[cedar(with = ...)]` on a field for foreign types.
///
/// ```
/// pub struct Semver(String);
///
/// impl typed_cedar::ValueType for Semver {
///     type Kind = typed_cedar::kinds::Str;   // the Cedar type: String
/// }
/// impl typed_cedar::CedarValue for Semver {
///     fn to_expr(&self) -> cedar_policy::RestrictedExpression {
///         cedar_policy::RestrictedExpression::new_string(self.0.clone())
///     }
/// }
/// ```
#[cfg(feature = "engine")]
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't be used as a Cedar value",
    label = "not a Cedar value",
    note = "Cedar values: strings, integers up to i64/u32, bool, sets, typed ids (`Uid<E>`, `#[derive(EntityId)]`), `#[derive(Record)]` structs and extension types",
    note = "for your own types implement `typed_cedar::CedarValue`; for foreign types use `#[cedar(with = path::to::module)]`"
)]
pub trait CedarValue: ValueType {
    /// The value as a Cedar expression.
    fn to_expr(&self) -> RestrictedExpression;
}

/// Field-level values: a [`ValueType`] is a required attribute, an `Option` of one an optional
/// attribute.
#[doc(hidden)]
pub trait AttrType {
    const REQUIRED: bool;
    type Kind;
}

impl<T: ValueType + ?Sized> AttrType for T {
    const REQUIRED: bool = true;
    type Kind = T::Kind;
}

impl<T: ValueType> AttrType for Option<T> {
    const REQUIRED: bool = false;
    type Kind = T::Kind;
}

#[cfg(feature = "engine")]
#[doc(hidden)]
pub trait AttrValue: AttrType {
    fn __attr(&self) -> Option<RestrictedExpression>;
}

#[cfg(feature = "engine")]
impl<T: CedarValue + ?Sized> AttrValue for T {
    fn __attr(&self) -> Option<RestrictedExpression> {
        Some(self.to_expr())
    }
}

#[cfg(feature = "engine")]
impl<T: CedarValue> AttrValue for Option<T> {
    fn __attr(&self) -> Option<RestrictedExpression> {
        self.as_ref().map(CedarValue::to_expr)
    }
}

/// Field types usable as `#[cedar(tags)]`: maps with string keys.
#[doc(hidden)]
pub trait TagsType {
    type Kind;
}

#[cfg(feature = "engine")]
#[doc(hidden)]
pub trait TagsField: TagsType {
    fn __tags(&self, out: &mut Vec<(String, RestrictedExpression)>);
}

impl<K: AsRef<str>, V: ValueType> TagsType for BTreeMap<K, V> {
    type Kind = V::Kind;
}

#[cfg(feature = "engine")]
impl<K: AsRef<str>, V: CedarValue> TagsField for BTreeMap<K, V> {
    fn __tags(&self, out: &mut Vec<(String, RestrictedExpression)>) {
        out.extend(
            self.iter()
                .map(|(k, v)| (k.as_ref().to_owned(), v.to_expr())),
        );
    }
}

impl<K: AsRef<str>, V: ValueType, S> TagsType for HashMap<K, V, S> {
    type Kind = V::Kind;
}

#[cfg(feature = "engine")]
impl<K: AsRef<str>, V: CedarValue, S> TagsField for HashMap<K, V, S> {
    fn __tags(&self, out: &mut Vec<(String, RestrictedExpression)>) {
        out.extend(
            self.iter()
                .map(|(k, v)| (k.as_ref().to_owned(), v.to_expr())),
        );
    }
}

impl<T: TagsType> TagsType for Option<T> {
    type Kind = T::Kind;
}

#[cfg(feature = "engine")]
impl<T: TagsField> TagsField for Option<T> {
    fn __tags(&self, out: &mut Vec<(String, RestrictedExpression)>) {
        if let Some(t) = self {
            t.__tags(out);
        }
    }
}

// --- references and smart pointers ---------------------------------------------------------

macro_rules! forward_value {
    ($($ty:ty),*) => {$(
        impl<T: ValueType + ?Sized> ValueType for $ty {
            type Kind = T::Kind;
        }
        #[cfg(feature = "engine")]
        impl<T: CedarValue + ?Sized> CedarValue for $ty {
            fn to_expr(&self) -> RestrictedExpression { (**self).to_expr() }
        }
    )*};
}
forward_value!(&T, &mut T, Box<T>, Rc<T>, Arc<T>);

// --- primitives ------------------------------------------------------------------------------

impl ValueType for str {
    type Kind = kinds::Str;
}
#[cfg(feature = "engine")]
impl CedarValue for str {
    fn to_expr(&self) -> RestrictedExpression {
        RestrictedExpression::new_string(self.to_owned())
    }
}

impl ValueType for String {
    type Kind = kinds::Str;
}
#[cfg(feature = "engine")]
impl CedarValue for String {
    fn to_expr(&self) -> RestrictedExpression {
        RestrictedExpression::new_string(self.clone())
    }
}

impl ValueType for Cow<'_, str> {
    type Kind = kinds::Str;
}
#[cfg(feature = "engine")]
impl CedarValue for Cow<'_, str> {
    fn to_expr(&self) -> RestrictedExpression {
        RestrictedExpression::new_string(self.to_string())
    }
}

impl ValueType for bool {
    type Kind = kinds::Bool;
}
#[cfg(feature = "engine")]
impl CedarValue for bool {
    fn to_expr(&self) -> RestrictedExpression {
        RestrictedExpression::new_bool(*self)
    }
}

macro_rules! long {
    ($($ty:ty),*) => {$(
        impl ValueType for $ty {
            type Kind = kinds::Long;
        }
        #[cfg(feature = "engine")]
        impl CedarValue for $ty {
            fn to_expr(&self) -> RestrictedExpression { RestrictedExpression::new_long(i64::from(*self)) }
        }
    )*};
}
long!(i8, i16, i32, i64, u8, u16, u32);

// --- sets ------------------------------------------------------------------------------------

#[cfg(feature = "engine")]
fn set<'a, T: CedarValue + 'a>(items: impl IntoIterator<Item = &'a T>) -> RestrictedExpression {
    RestrictedExpression::new_set(items.into_iter().map(CedarValue::to_expr))
}

impl<T: ValueType> ValueType for [T] {
    type Kind = kinds::Set<T::Kind>;
}
#[cfg(feature = "engine")]
impl<T: CedarValue> CedarValue for [T] {
    fn to_expr(&self) -> RestrictedExpression {
        set(self)
    }
}

impl<T: ValueType, const N: usize> ValueType for [T; N] {
    type Kind = kinds::Set<T::Kind>;
}
#[cfg(feature = "engine")]
impl<T: CedarValue, const N: usize> CedarValue for [T; N] {
    fn to_expr(&self) -> RestrictedExpression {
        set(self)
    }
}

impl<T: ValueType> ValueType for Vec<T> {
    type Kind = kinds::Set<T::Kind>;
}
#[cfg(feature = "engine")]
impl<T: CedarValue> CedarValue for Vec<T> {
    fn to_expr(&self) -> RestrictedExpression {
        set(self)
    }
}

impl<T: ValueType> ValueType for BTreeSet<T> {
    type Kind = kinds::Set<T::Kind>;
}
#[cfg(feature = "engine")]
impl<T: CedarValue> CedarValue for BTreeSet<T> {
    fn to_expr(&self) -> RestrictedExpression {
        set(self)
    }
}

impl<T: ValueType, S> ValueType for HashSet<T, S> {
    type Kind = kinds::Set<T::Kind>;
}
#[cfg(feature = "engine")]
impl<T: CedarValue, S> CedarValue for HashSet<T, S> {
    fn to_expr(&self) -> RestrictedExpression {
        set(self)
    }
}

// --- std extension values ------------------------------------------------------------------

mod ip {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use super::*;

    macro_rules! ip {
        ($($ty:ty),*) => {$(
            impl ValueType for $ty {
                type Kind = kinds::IpAddr;
            }
            #[cfg(all(feature = "engine", feature = "ipaddr"))]
            impl CedarValue for $ty {
                fn to_expr(&self) -> RestrictedExpression { RestrictedExpression::new_ip(self.to_string()) }
            }
        )*};
    }
    ip!(IpAddr, Ipv4Addr, Ipv6Addr);
}

impl ValueType for std::time::Duration {
    type Kind = kinds::Duration;
}
#[cfg(all(feature = "engine", feature = "datetime"))]
impl CedarValue for std::time::Duration {
    /// Cedar durations have millisecond precision; sub-millisecond parts are truncated, and
    /// durations above `i64::MAX` milliseconds saturate.
    fn to_expr(&self) -> RestrictedExpression {
        let ms = i64::try_from(self.as_millis()).unwrap_or(i64::MAX);
        crate::types::Duration::from_millis(ms).to_expr()
    }
}
