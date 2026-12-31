//! Procedural macros for [`typed-cedar`](https://docs.rs/typed-cedar).
//!
//! Depend on `typed-cedar`, not on this crate: the generated code refers to paths it re-exports.

#![warn(missing_docs)]

use proc_macro::TokenStream;
use syn::{DeriveInput, parse_macro_input};

mod action;
mod attrs;
mod common;
mod entity;
mod entity_type;
mod hybrid;
mod metadata;
mod schema_attr;
mod suggest;
mod ty;
mod values;

fn output(r: syn::Result<proc_macro2::TokenStream>) -> TokenStream {
    r.unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Derives an entity: a definition (the struct or enum is the entity type) or, with
/// `#[cedar(entity = X)]`, a view producing entities of type `X`.
#[proc_macro_derive(Entity, attributes(cedar))]
pub fn derive_entity(input: TokenStream) -> TokenStream {
    output(entity::derive(&parse_macro_input!(input as DeriveInput)))
}

/// Derives a typed id newtype for an entity type: `#[cedar(entity = User)] struct UserId(Uuid)`.
#[proc_macro_derive(EntityId, attributes(cedar))]
pub fn derive_entity_id(input: TokenStream) -> TokenStream {
    output(values::entity_id(&parse_macro_input!(input as DeriveInput)))
}

/// Derives a record type (an attribute value, an action context, a common type).
#[proc_macro_derive(Record, attributes(cedar))]
pub fn derive_record(input: TokenStream) -> TokenStream {
    output(values::record(&parse_macro_input!(input as DeriveInput)))
}

/// Derives a value: a transparent newtype, or a unit enum as a string (`#[cedar(as_string)]`).
#[proc_macro_derive(CedarValue, attributes(cedar))]
pub fn derive_cedar_value(input: TokenStream) -> TokenStream {
    output(values::cedar_value(&parse_macro_input!(
        input as DeriveInput
    )))
}

/// Derives a requestable action; the struct's fields are the request context.
#[proc_macro_derive(Action, attributes(cedar))]
pub fn derive_action(input: TokenStream) -> TokenStream {
    output(action::action(&parse_macro_input!(input as DeriveInput)))
}

/// Derives an action group (a parent-only action).
#[proc_macro_derive(ActionGroup, attributes(cedar))]
pub fn derive_action_group(input: TokenStream) -> TokenStream {
    output(action::action_group(&parse_macro_input!(
        input as DeriveInput
    )))
}

/// Derives an enum over action types, for dynamic dispatch.
#[proc_macro_derive(ActionSet, attributes(cedar))]
pub fn derive_action_set(input: TokenStream) -> TokenStream {
    output(action::action_set(&parse_macro_input!(
        input as DeriveInput
    )))
}

/// Declares an attribute-less entity type without a struct.
///
/// ```ignore
/// typed_cedar::entity_type!(pub UserGroup);                    // crate default namespace
/// typed_cedar::entity_type!(pub Tenant = "Platform::Tenant");  // explicit name
/// typed_cedar::entity_type!(pub Org in [Tenant]);              // with parent types
/// ```
#[proc_macro]
pub fn entity_type(input: TokenStream) -> TokenStream {
    output(entity_type::expand(input.into()))
}

/// Includes the Rust code generated from a schema by `typed-cedar-build`.
///
/// ```ignore
/// #[typed_cedar::schema("photoapp")]
/// pub mod schema {}
/// ```
#[proc_macro_attribute]
pub fn schema(attr: TokenStream, item: TokenStream) -> TokenStream {
    output(schema_attr::expand(attr.into(), item.into()))
}

/// Compile-time schema checks; called through a schema module's callback macro.
#[doc(hidden)]
#[proc_macro]
pub fn __check(input: TokenStream) -> TokenStream {
    output(hybrid::check(input.into()))
}
