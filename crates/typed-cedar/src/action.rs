//! Actions, action groups and action sets.

use crate::EntityType;
#[cfg(feature = "engine")]
use {
    crate::{SchemaBuilder, SchemaGen},
    cedar_policy::{Context, Entity, EntityUid},
    typed_cedar_ir as ir,
};

/// A requestable action. Its fields are the request context, so a request can't be built with
/// the wrong context. Implemented by `#[derive(Action)]`.
///
/// All actions of a namespace share the `NS::Action` type.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a requestable action",
    label = "not an action",
    note = "action groups (`#[derive(ActionGroup)]`) are parents of actions; check one of their member actions instead"
)]
pub trait Action {
    /// The namespace (empty for the empty namespace).
    const NAMESPACE: &'static str;
    /// The action id (`viewPhoto`).
    const ID: &'static str;

    /// The action, if it has no context (unit structs); used to parse action ids.
    #[doc(hidden)]
    fn __unit() -> Option<Self>
    where
        Self: Sized,
    {
        None
    }
}

/// An action that can supply the UID and context of a Cedar request.
#[cfg(feature = "engine")]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a requestable Cedar action",
    label = "not a Cedar action",
    note = "derive `Action` for a requestable action; action groups cannot be requested"
)]
pub trait CedarAction: Action {
    /// The action's uid (`PhotoApp::Action::"viewPhoto"`).
    fn uid() -> &'static EntityUid;

    /// The request context: the action's fields.
    fn to_context(&self) -> Context;

    /// The Cedar type names of the allowed principals.
    #[doc(hidden)]
    fn __principal_types() -> &'static [&'static str];

    /// The Cedar type names of the allowed resources.
    #[doc(hidden)]
    fn __resource_types() -> &'static [&'static str];
}

/// An action that can be used as a code-first schema root.
#[cfg(feature = "engine")]
pub trait DescribeAction: Action {
    /// Registers the action, its parents and every type it references.
    #[doc(hidden)]
    fn __describe(generator: &mut SchemaGen);
}

/// A parent-only action (no `appliesTo`): policies use `action in PhotoApp::Action::"readOnly"`.
/// It can't be requested. Implemented by `#[derive(ActionGroup)]`.
pub trait ActionGroup {
    const NAMESPACE: &'static str;
    const ID: &'static str;
}

/// The Cedar UID of an action group.
#[cfg(feature = "engine")]
pub trait CedarActionGroup: ActionGroup {
    fn uid() -> &'static EntityUid;
}

/// An action group that can be registered in a schema.
#[cfg(feature = "engine")]
pub trait DescribeActionGroup: ActionGroup {
    #[doc(hidden)]
    fn __describe(generator: &mut SchemaGen);
}

/// Types usable in `member_of = [...]` of an action or group: groups and actions.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an action or action group",
    label = "invalid action parent",
    note = "`member_of` accepts types derived with `Action` or `ActionGroup`"
)]
pub trait ActionParent {}

/// Registers an action or group as a parent in a generated schema.
#[doc(hidden)]
#[cfg(feature = "engine")]
pub trait DescribeActionParent: ActionParent {
    fn __register(generator: &mut SchemaGen) -> ir::ActionRef;
}

#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a valid principal for action `{A}`",
    label = "not a valid principal for `{A}`",
    note = "add it to the action's `principal = [...]` list (or to `appliesTo` in the schema)"
)]
/// `Self` may be the principal of action `A`. Implemented by `#[derive(Action)]` for every
/// type in `principal = [...]`.
pub trait PrincipalOf<A: Action>: EntityType {}

#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a valid resource for action `{A}`",
    label = "not a valid resource for `{A}`",
    note = "add it to the action's `resource = [...]` list (or to `appliesTo` in the schema)"
)]
/// `Self` may be the resource of action `A`. Implemented by `#[derive(Action)]` for every type
/// in `resource = [...]`.
pub trait ResourceOf<A: Action>: EntityType {}

/// `A` accepts principals of type `E` (the bound check APIs use: with the action in `Self`
/// position, rustc resolves the action from the argument before checking the principal).
#[doc(hidden)]
#[cfg(feature = "engine")]
pub trait AcceptsPrincipal<E: ?Sized> {}

#[cfg(feature = "engine")]
impl<A: Action, E: PrincipalOf<A> + ?Sized> AcceptsPrincipal<E> for A {}

/// `A` accepts resources of type `E`; see [`AcceptsPrincipal`].
#[doc(hidden)]
#[cfg(feature = "engine")]
pub trait AcceptsResource<E: ?Sized> {}

#[cfg(feature = "engine")]
impl<A: Action, E: ResourceOf<A> + ?Sized> AcceptsResource<E> for A {}

/// An enum over action types, for dynamic dispatch (e.g. middleware mapping routes to actions).
/// Implemented by `#[derive(ActionSet)]`.
#[cfg(feature = "engine")]
pub trait ActionSet {
    /// The uid of the action this value holds.
    fn uid(&self) -> &'static EntityUid;

    /// The context of the action this value holds.
    fn to_context(&self) -> Context;

    /// The Cedar type names of the principals and resources the held action allows.
    #[doc(hidden)]
    fn __applies_to(&self) -> (&'static [&'static str], &'static [&'static str]);
}

/// An action set that can be registered in a schema.
#[cfg(feature = "engine")]
pub trait DescribeActionSet {
    /// A schema builder with every action of the set as a root.
    fn schema() -> SchemaBuilder;

    /// The action entities (every action and group reachable from the set, with their parents),
    /// for entity stores built without a schema.
    fn action_entities() -> Vec<Entity> {
        let mut generator = SchemaGen::new();
        Self::__describe(&mut generator);
        crate::schema::action_entities(generator.ir())
    }

    #[doc(hidden)]
    fn __describe(generator: &mut SchemaGen);
}

/// The uid of an action, parsed once.
#[doc(hidden)]
#[cfg(feature = "engine")]
pub fn __action_uid(namespace: &str, id: &str) -> EntityUid {
    let ty = ir::names::join(namespace, "Action");
    let ty: cedar_policy::EntityTypeName = ty
        .parse()
        .unwrap_or_else(|e| panic!("typed-cedar: invalid action type {ty}: {e}"));
    EntityUid::from_type_name_and_id(ty, cedar_policy::EntityId::new(id))
}

/// Parsing an action from its id failed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActionIdError {
    /// No action of the set has this id.
    Unknown(String),
    /// The action cannot be constructed from its ID alone.
    NeedsContext(String),
    /// The context doesn't deserialize into the action.
    InvalidContext { id: String, reason: String },
}

impl std::fmt::Display for ActionIdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ActionIdError::Unknown(id) => write!(f, "unknown action {id:?}"),
            ActionIdError::NeedsContext(id) => {
                write!(f, "action {id:?} requires a context")
            }
            ActionIdError::InvalidContext { id, reason } => {
                write!(f, "invalid context for action {id:?}: {reason}")
            }
        }
    }
}

impl std::error::Error for ActionIdError {}
