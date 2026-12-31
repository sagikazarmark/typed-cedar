//! Typed [Cedar](https://www.cedarpolicy.com) entities, actions, requests and schemas.
//!
//! - **Code-first:** derive entities and actions from Rust types and generate the schema
//!   (`SchemaBuilder`, requires `engine`).
//! - **Schema-first:** generate Rust from an existing `.cedarschema` with `typed-cedar-build`
//!   and [`schema`].
//! - **Hybrid:** point your own structs at a generated schema (`#[cedar(schema = ...)]`) and
//!   they are checked against it at compile time.
//!
//! Wrong principal/resource combinations, wrong contexts and wrong entity references are
//! compile errors. `Authorizer` makes the schema mandatory, so policies are validated and the
//! entity store always has the action entities.
//!
//! With `default-features = false`, share [`Uid`], [`EntityType`], [`Action`] and their
//! relationships without linking Cedar. The default `engine` feature adds conversions,
//! schema generation, requests and authorization.
//!
//! ```
//! # #[cfg(feature = "engine")]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use typed_cedar::{Action, Authorizer, Entity, Uid};
//!
//! #[derive(Entity)]
//! #[cedar(rename_all = "camelCase")]
//! pub struct User {
//!     #[cedar(id)]
//!     pub id: String,
//!     pub job_level: i64,
//! }
//!
//! #[derive(Entity)]
//! pub struct Photo {
//!     #[cedar(id)]
//!     pub id: String,
//!     pub owner: Uid<User>,
//! }
//!
//! #[derive(Action)]
//! #[cedar(id = "viewPhoto", principal = User, resource = Photo)]
//! pub struct ViewPhoto {
//!     pub authenticated: bool,
//! }
//!
//! let schema = typed_cedar::SchemaBuilder::new().action::<ViewPhoto>().build_schema()?;
//! let policies = r#"
//!     permit (principal, action == Action::"viewPhoto", resource)
//!     when { resource.owner == principal && context.authenticated };
//! "#;
//! let authz = Authorizer::new(policies.parse()?, schema)?;
//!
//! let alice = User { id: "alice".into(), job_level: 3 };
//! let photo = Photo { id: "vacation.jpg".into(), owner: Uid::new("alice") };
//! let decision = authz.check(&alice, ViewPhoto { authenticated: true }, &photo).decide()?;
//! assert!(decision.is_allowed());
//!
//! // authz.check(&photo, ViewPhoto { .. }, &alice);
//! // error[E0277]: `Photo` is not a valid principal for action `ViewPhoto`
//! # Ok(())
//! # }
//! # #[cfg(not(feature = "engine"))]
//! # fn main() {}
//! ```
//!
//! The repository's `docs/examples` directory walks through every use case.

extern crate self as typed_cedar;

mod action;
#[cfg(feature = "engine")]
mod authorizer;
mod entity;
#[cfg(feature = "engine")]
mod error;
#[doc(hidden)]
pub mod hybrid;
pub mod kinds;
#[cfg(feature = "engine")]
mod loader;
#[cfg(feature = "engine")]
mod record;
#[cfg(feature = "engine")]
mod request;
#[cfg(feature = "engine")]
mod schema;
#[cfg(feature = "engine")]
mod serde_context;
#[cfg(feature = "testing")]
pub mod testing;
pub mod types;
mod value;
pub mod with;

pub use action::{Action, ActionGroup, ActionIdError, PrincipalOf, ResourceOf};
pub use entity::{EntityRef, EntityType, EnumEntity, ParentOf, StandardEntity, Uid, UidError};
pub use value::ValueType;

#[cfg(feature = "engine")]
pub use {
    action::{
        ActionSet, CedarAction, CedarActionGroup, DescribeAction, DescribeActionGroup,
        DescribeActionSet,
    },
    authorizer::{Authorizer, Check, Decision, Denied, EntityStore, Store, StoreBuilder},
    entity::{CedarEntityType, DescribeEntity, DescribeView, ParentUid, ToEntity, ToUid},
    error::{BoxError, Error, NotApplicable, PolicyErrors},
    loader::{AsyncLoader, EntityLoader, Loader},
    record::{DescribeRecord, Record},
    request::{DynUid, IntoEntity, Request},
    schema::{SchemaBuilder, SchemaError, SchemaGen},
    serde_context::SerdeContext,
    value::CedarValue,
};

/// Derives a requestable action; the struct's fields are the request context.
pub use typed_cedar_macros::Action;
/// Derives an action group (a parent-only action).
pub use typed_cedar_macros::ActionGroup;
/// Derives an enum over action types, for dynamic dispatch.
pub use typed_cedar_macros::ActionSet;
/// Derives a value: a transparent newtype, or a unit enum as a string (`#[cedar(as_string)]`).
pub use typed_cedar_macros::CedarValue;
/// Derives an entity: a definition (the struct or enum is the entity type) or, with
/// `#[cedar(entity = X)]`, a view producing entities of type `X`.
pub use typed_cedar_macros::Entity;
/// Derives a typed id newtype for an entity type: `#[cedar(entity = User)] struct UserId(Uuid)`.
pub use typed_cedar_macros::EntityId;
/// Derives a record type (an attribute value, an action context, a common type).
pub use typed_cedar_macros::Record;
/// Declares an attribute-less entity type without a struct.
///
/// ```ignore
/// typed_cedar::entity_type!(pub UserGroup);                    // crate default namespace
/// typed_cedar::entity_type!(pub Tenant = "Platform::Tenant");  // explicit name
/// typed_cedar::entity_type!(pub Org in [Tenant]);              // with parent types
/// ```
pub use typed_cedar_macros::entity_type;
/// Includes the Rust code generated from a schema by `typed-cedar-build`.
///
/// ```ignore
/// #[typed_cedar::schema("photoapp")]
/// pub mod schema {}
/// ```
pub use typed_cedar_macros::schema;

// Generated code expands in another crate. Select the definition here, where
// `engine` is our feature, independently of the host and the caller's features.
#[cfg(feature = "engine")]
#[doc(hidden)]
#[macro_export]
macro_rules! __if_engine {
    ($($tokens:tt)*) => { $($tokens)* };
}
#[cfg(not(feature = "engine"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __if_engine {
    ($($tokens:tt)*) => {};
}

/// Implementation details used by the macros. Not a public API.
#[doc(hidden)]
pub mod __private {
    pub use crate::{
        __if_engine as if_engine,
        action::ActionParent,
        entity::{ParentFieldType, StandardEntity},
        hybrid,
    };
    pub use serde;
    pub use typed_cedar_macros::__check;
    #[cfg(feature = "engine")]
    pub use {cedar_policy, serde_json, typed_cedar_ir as ir};

    #[cfg(feature = "engine")]
    pub use crate::{
        action::{__action_uid, DescribeActionParent},
        entity::{__collect_parents, __new_entity, ParentValues, check_type, id_value},
        record::{__context, __record_expr},
        schema::View,
        value::{AttrValue, TagsField, TagsType},
    };

    pub type LazyLock<T> = std::sync::LazyLock<T>;

    /// Parses a type name known to be valid (validated by the macro).
    #[cfg(feature = "engine")]
    pub fn type_name(name: &str) -> cedar_policy::EntityTypeName {
        name.parse()
            .unwrap_or_else(|e| panic!("typed-cedar: invalid entity type name {name:?}: {e}"))
    }

    /// The parsed schema embedded in generated code.
    #[cfg(feature = "engine")]
    pub fn parse_schema(src: &str) -> cedar_policy::Schema {
        src.parse()
            .unwrap_or_else(|e| panic!("typed-cedar: the embedded schema doesn't parse: {e}"))
    }

    /// An attribute declaration from a field's value type.
    #[cfg(feature = "engine")]
    pub fn attr<T: AttrType<Kind: crate::kinds::Kind> + ?Sized>(
        generator: &mut crate::SchemaGen,
        doc: Option<&str>,
    ) -> ir::Attr {
        ir::Attr {
            ty: generator.kind::<T::Kind>(),
            required: T::REQUIRED,
            doc: doc.map(str::to_owned),
        }
    }

    /// An attribute declaration from a `with = module` kind.
    #[cfg(feature = "engine")]
    pub fn attr_kind<K: crate::kinds::Kind>(
        generator: &mut crate::SchemaGen,
        required: bool,
        doc: Option<&str>,
    ) -> ir::Attr {
        ir::Attr {
            ty: generator.kind::<K>(),
            required,
            doc: doc.map(str::to_owned),
        }
    }

    /// Adds a field value to an attribute list, skipping absent optional values.
    #[cfg(feature = "engine")]
    pub fn push_attr<T: AttrValue + ?Sized>(
        out: &mut Vec<(String, cedar_policy::RestrictedExpression)>,
        name: &str,
        value: &T,
    ) {
        if let Some(v) = value.__attr() {
            out.push((name.to_owned(), v));
        }
    }

    /// Checks at compile time that a parent field's type is a parent of `E`.
    pub const fn assert_parent<E: crate::EntityType, P: crate::ParentOf<E>>() {}

    /// Checks `member_of` even when schema registration isn't compiled.
    pub fn assert_action_parent<P: ActionParent>() {}

    use crate::value::AttrType;

    /// The value type of a computed attribute function (`fn(&S) -> R` or `fn(&S) -> &T`).
    pub trait AttrFn<S: ?Sized, M> {
        type Value: AttrType + ?Sized;
    }
    pub struct ByVal;
    pub struct ByRef;
    impl<S: ?Sized, R: AttrType, F: Fn(&S) -> R> AttrFn<S, ByVal> for F {
        type Value = R;
    }
    impl<S: ?Sized, T: AttrType + ?Sized, F: for<'a> Fn(&'a S) -> &'a T> AttrFn<S, ByRef> for F {
        type Value = T;
    }

    /// An attribute declaration from a computed attribute function.
    #[cfg(feature = "engine")]
    pub fn attr_fn<S: ?Sized, M, F: AttrFn<S, M, Value: AttrType<Kind: crate::kinds::Kind>>>(
        generator: &mut crate::SchemaGen,
        _f: F,
        doc: Option<&str>,
    ) -> ir::Attr {
        attr::<F::Value>(generator, doc)
    }
}
