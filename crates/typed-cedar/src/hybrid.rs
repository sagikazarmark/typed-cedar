//! Compile-time schema checks emitted by derives that point at a schema (`schema = path`).
//!
//! The macro checks what it can see in the tokens and reports in Cedar syntax. These traits are
//! the backstop for what it can't resolve (type aliases, custom value types, ids): the macro
//! emits calls whose bounds rustc proves, spanned on the user's field type.
//!
//! Every bound goes through a helper trait on the field's *kind* (rather than an associated
//! type equality), so rustc reports the custom message instead of a bare type mismatch.

use crate::{kinds, value::AttrValue};

/// Kind `Self` is kind `K`.
#[diagnostic::on_unimplemented(
    message = "this field has Cedar type `{Self}`, but the schema declares `{K}`",
    label = "does not match the schema"
)]
pub trait KindEq<K> {}

impl<K> KindEq<K> for K {}

/// The field's Cedar type is `K`.
#[diagnostic::on_unimplemented(
    message = "field type `{Self}` cannot represent Cedar type `{K}`",
    label = "`{Self}` does not match the schema"
)]
pub trait Represents<K> {}

impl<T: AttrValue + ?Sized, K> Represents<K> for T where T::Kind: KindEq<K> {}

/// Two entity types are the same.
#[diagnostic::on_unimplemented(
    message = "entity reference to `{Self}` used where the schema expects an entity of type `{E}`",
    label = "wrong entity type"
)]
pub trait SameEntity<E> {}

impl<E> SameEntity<E> for E {}

/// Kind `Self` is a reference to entity type `E`.
#[diagnostic::on_unimplemented(
    message = "this field has Cedar type `{Self}`, but the schema expects an entity of type `{E}`",
    label = "not an entity reference"
)]
pub trait EntityKindOf<E> {}

impl<E, M: SameEntity<E>> EntityKindOf<E> for kinds::Entity<M> {}

/// Kind `Self` is a record.
#[diagnostic::on_unimplemented(
    message = "this field has Cedar type `{Self}`, but the schema declares a record",
    label = "not a record"
)]
pub trait RecordKind {}

impl<R: ?Sized> RecordKind for kinds::Record<R> {}

/// Asserts that field type `F` has Cedar type `K`.
pub const fn assert_represents<K, F: Represents<K> + ?Sized>() {}

/// Asserts that field type `F` references an entity of type `E`.
pub const fn assert_entity_ref<E, F>()
where
    F: AttrValue + ?Sized,
    F::Kind: EntityKindOf<E>,
{
}

/// Asserts that field type `F` is a record (its shape is checked where the record is defined).
pub const fn assert_record<F>()
where
    F: AttrValue + ?Sized,
    F::Kind: RecordKind,
{
}

/// Asserts that two entity types are the same.
pub const fn assert_same_entity<A: SameEntity<B>, B>() {}

/// Asserts that a tags field's value type has Cedar type `K`.
pub const fn assert_tags<K, F>()
where
    F: crate::value::TagsField + ?Sized,
    F::Kind: KindEq<K>,
{
}

/// Asserts that a `with` module's kind is `K`.
pub const fn assert_kind<K, W: KindEq<K>>() {}

/// Asserts that a computed attribute's function returns a value of Cedar type `K`.
pub fn assert_fn_represents<K, S: ?Sized, M, F>(_f: F)
where
    F: crate::__private::AttrFn<S, M>,
    F::Value: Represents<K>,
{
}
