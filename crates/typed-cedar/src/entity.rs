//! Entity types, ids and references.

use std::{
    cmp::Ordering,
    fmt,
    hash::{Hash, Hasher},
    marker::PhantomData,
    rc::Rc,
    sync::Arc,
};

use crate::{ValueType, kinds};
#[cfg(feature = "engine")]
use {
    crate::{CedarValue, SchemaGen},
    cedar_policy::{Entity, EntityId, EntityTypeName, EntityUid, RestrictedExpression},
    std::str::FromStr,
};

/// One Cedar entity type (`PhotoApp::User`), at the type level.
///
/// Implemented by `#[derive(Entity)]` definitions (the struct or enum is its own marker),
/// [`entity_type!`](crate::entity_type) markers and generated schema modules.
pub trait EntityType: 'static {
    /// The full Cedar type name, validated at macro time.
    const TYPE_NAME: &'static str;
}

/// An entity type with a cached, parsed Cedar type name.
#[cfg(feature = "engine")]
pub trait CedarEntityType: EntityType {
    /// The parsed type name (one static per type).
    fn type_name() -> &'static EntityTypeName;
}

/// An entity type that can be used as a code-first schema root.
#[cfg(feature = "engine")]
pub trait DescribeEntity: EntityType {
    /// Registers the definition (shape, parents, referenced types) with a schema generator.
    #[doc(hidden)]
    fn __describe(generator: &mut SchemaGen);
}

/// Entity types whose ids are free-form, so `Uid::new("anything")` is allowed.
///
/// Every entity type except enumerated ones; implemented by the derives.
pub trait StandardEntity: EntityType {}

/// An enumerated entity whose variants supply the only valid IDs.
pub trait EnumEntity: EntityType {
    /// The Cedar ID assigned to this variant.
    fn cedar_id(&self) -> &'static str;
}

/// The entity type named by an ID, entity or view. Used to check parent fields.
pub trait EntityRef {
    type Entity: EntityType;
}

/// Anything that names one entity of a known type: [`Uid<E>`], `#[derive(EntityId)]` newtypes,
/// entity values, and references to them. Every API that takes an entity takes this.
#[cfg(feature = "engine")]
pub trait ToUid: EntityRef<Entity: CedarEntityType> {
    /// The bare entity id.
    fn entity_id(&self) -> EntityId;

    /// The full entity uid (`PhotoApp::User::"alice"`).
    fn uid(&self) -> EntityUid {
        EntityUid::from_type_name_and_id(Self::Entity::type_name().clone(), self.entity_id())
    }

    /// `Some` for entity values (the derive overrides it), `None` for ids. This lets requests
    /// collect the entities of full values without specialization.
    #[doc(hidden)]
    fn __entity(&self) -> Option<Entity> {
        None
    }
}

/// A Rust value that becomes a [`cedar_policy::Entity`].
///
/// Implemented by `#[derive(Entity)]`, for definitions and views alike.
#[cfg(feature = "engine")]
pub trait ToEntity: ToUid {
    /// Converts the value. Infallible: every value the derive accepts is valid by construction.
    fn to_entity(&self) -> Entity;
}

/// An entity representation whose fields can be checked against a schema.
#[cfg(feature = "engine")]
pub trait DescribeView: EntityRef {
    /// The shape this struct produces, for comparing views against a schema.
    #[doc(hidden)]
    fn __view(generator: &mut SchemaGen) -> crate::schema::View
    where
        Self: Sized;
}

macro_rules! forward_to_uid {
    ($($ty:ty),*) => {$(
        impl<T: EntityRef + ?Sized> EntityRef for $ty {
            type Entity = T::Entity;
        }
        #[cfg(feature = "engine")]
        impl<T: ToUid + ?Sized> ToUid for $ty {
            fn entity_id(&self) -> EntityId { (**self).entity_id() }
            fn uid(&self) -> EntityUid { (**self).uid() }
            fn __entity(&self) -> Option<Entity> { (**self).__entity() }
        }
    )*};
}
forward_to_uid!(&T, &mut T, Box<T>, Rc<T>, Arc<T>);

#[cfg(feature = "engine")]
impl<T: ToEntity + ?Sized> ToEntity for &T {
    fn to_entity(&self) -> Entity {
        (**self).to_entity()
    }
}

/// A typed entity id: `Uid<User>` names one `PhotoApp::User`.
///
/// `Clone + Eq + Ord + Hash + Send + Sync` whatever `E` is. With `engine`, `Display` prints Cedar syntax
/// (`PhotoApp::User::"alice"`); [`Uid::id`] is the bare id. Serde serializes the bare id
/// and deserializes it for [`StandardEntity`] types. For an [`EnumEntity`], convert
/// a variant with `Uid::from(variant)`.
pub struct Uid<E> {
    id: Arc<str>,
    _marker: PhantomData<fn() -> E>,
}

impl<E: StandardEntity> Uid<E> {
    /// A uid with the given id. Not available for enumerated entity types: use the enum.
    pub fn new(id: impl Into<String>) -> Self {
        Self::new_unchecked(id.into())
    }
}

impl<E: EnumEntity> From<E> for Uid<E> {
    fn from(value: E) -> Self {
        Self {
            id: Arc::from(value.cedar_id()),
            _marker: PhantomData,
        }
    }
}

impl<E: EntityType> Uid<E> {
    pub(crate) fn new_unchecked(id: String) -> Self {
        Self {
            id: id.into(),
            _marker: PhantomData,
        }
    }

    /// The bare id (`alice`).
    pub fn id(&self) -> &str {
        &self.id
    }
}

#[cfg(feature = "engine")]
impl<E: CedarEntityType> Uid<E> {
    /// The Cedar uid (`PhotoApp::User::"alice"`).
    pub fn to_euid(&self) -> EntityUid {
        EntityUid::from_type_name_and_id(E::type_name().clone(), EntityId::new(&*self.id))
    }
}

impl<E> Clone for Uid<E> {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            _marker: PhantomData,
        }
    }
}

impl<E> PartialEq for Uid<E> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<E> Eq for Uid<E> {}

impl<E> PartialOrd for Uid<E> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<E> Ord for Uid<E> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.id.cmp(&other.id)
    }
}

impl<E> Hash for Uid<E> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl<E: EntityType> fmt::Debug for Uid<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Uid")
            .field(&E::TYPE_NAME)
            .field(&self.id)
            .finish()
    }
}

#[cfg(feature = "engine")]
impl<E: CedarEntityType> fmt::Display for Uid<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.to_euid(), f)
    }
}

impl<E: EntityType> EntityRef for Uid<E> {
    type Entity = E;
}

#[cfg(feature = "engine")]
impl<E: CedarEntityType> ToUid for Uid<E> {
    fn entity_id(&self) -> EntityId {
        EntityId::new(&*self.id)
    }
}

impl<E: EntityType> ValueType for Uid<E> {
    type Kind = kinds::Entity<E>;
}

#[cfg(feature = "engine")]
impl<E: CedarEntityType> CedarValue for Uid<E> {
    fn to_expr(&self) -> RestrictedExpression {
        RestrictedExpression::new_entity_uid(self.to_euid())
    }
}

#[cfg(feature = "engine")]
impl<E: CedarEntityType> From<Uid<E>> for EntityUid {
    fn from(uid: Uid<E>) -> Self {
        uid.to_euid()
    }
}

#[cfg(feature = "engine")]
impl<E: CedarEntityType> From<&Uid<E>> for EntityUid {
    fn from(uid: &Uid<E>) -> Self {
        uid.to_euid()
    }
}

#[cfg(feature = "engine")]
impl<E: StandardEntity + CedarEntityType> TryFrom<&EntityUid> for Uid<E> {
    type Error = UidError;
    fn try_from(euid: &EntityUid) -> Result<Self, Self::Error> {
        check_type::<E>(euid)?;
        Ok(Self::new_unchecked(euid.id().unescaped().to_owned()))
    }
}

#[cfg(feature = "engine")]
impl<E: StandardEntity + CedarEntityType> TryFrom<EntityUid> for Uid<E> {
    type Error = UidError;
    fn try_from(euid: EntityUid) -> Result<Self, Self::Error> {
        Self::try_from(&euid)
    }
}

#[cfg(feature = "engine")]
impl<E: StandardEntity + CedarEntityType> FromStr for Uid<E> {
    type Err = UidError;
    /// Parses Cedar syntax: `PhotoApp::User::"alice"`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let euid: EntityUid = s
            .parse()
            .map_err(|e: cedar_policy::ParseErrors| UidError::Parse(e.to_string()))?;
        Self::try_from(&euid)
    }
}

impl<E> serde::Serialize for Uid<E> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.id)
    }
}

impl<'de, E: StandardEntity> serde::Deserialize<'de> for Uid<E> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(Self::new_unchecked)
    }
}

/// Checks that a uid has the type of `E`.
#[doc(hidden)]
#[cfg(feature = "engine")]
pub fn check_type<E: CedarEntityType>(euid: &EntityUid) -> Result<(), UidError> {
    if euid.type_name() == E::type_name() {
        Ok(())
    } else {
        Err(UidError::TypeMismatch {
            expected: E::TYPE_NAME,
            found: euid.type_name().to_string(),
        })
    }
}

/// Converting a Cedar uid into a typed id failed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum UidError {
    /// The uid has a different entity type.
    TypeMismatch {
        expected: &'static str,
        found: String,
    },
    /// The text is not a Cedar uid.
    Parse(String),
    /// The id is not valid for the target type (the id newtype's `FromStr` failed, or it is not
    /// one of an enumerated type's ids).
    InvalidId {
        type_name: &'static str,
        id: String,
        reason: String,
    },
}

impl fmt::Display for UidError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UidError::TypeMismatch { expected, found } => {
                write!(f, "expected an entity of type {expected}, found {found}")
            }
            UidError::Parse(e) => write!(f, "invalid entity uid: {e}"),
            UidError::InvalidId {
                type_name,
                id,
                reason,
            } => {
                write!(f, "invalid id {id:?} for {type_name}: {reason}")
            }
        }
    }
}

impl std::error::Error for UidError {}

/// `P` may be a parent of `E` (`entity E in [P]`).
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a parent type of `{E}`",
    label = "not a parent type of `{E}`",
    note = "`{E}` declares its parent types with `#[cedar(parent)]` fields typed `Uid<X>` and with `member_of = [...]` (or `in [...]` in the schema); parent fields of other types (id newtypes) need their type in `member_of`"
)]
pub trait ParentOf<E: EntityType>: EntityType {}

#[cfg(feature = "engine")]
pub use runtime::*;
#[cfg(feature = "engine")]
mod runtime {
    use super::*;

    /// The uid of a parent of `E`: accepts exactly the parent types `E` declares.
    ///
    /// Used for computed parents (`#[cedar(parents = Self::parents)]`) and for parent fields that
    /// mix several parent types.
    pub struct ParentUid<E> {
        uid: EntityUid,
        _marker: PhantomData<fn() -> E>,
    }

    impl<E> ParentUid<E> {
        /// The parent's uid.
        pub fn uid(&self) -> &EntityUid {
            &self.uid
        }

        pub fn into_uid(self) -> EntityUid {
            self.uid
        }
    }

    impl<E> Clone for ParentUid<E> {
        fn clone(&self) -> Self {
            Self {
                uid: self.uid.clone(),
                _marker: PhantomData,
            }
        }
    }

    impl<E> PartialEq for ParentUid<E> {
        fn eq(&self, other: &Self) -> bool {
            self.uid == other.uid
        }
    }

    impl<E> Eq for ParentUid<E> {}

    impl<E> Hash for ParentUid<E> {
        fn hash<H: Hasher>(&self, state: &mut H) {
            self.uid.hash(state);
        }
    }

    impl<E> fmt::Debug for ParentUid<E> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "ParentUid({})", self.uid)
        }
    }

    impl<E: EntityType, T: ToUid> From<T> for ParentUid<E>
    where
        T::Entity: ParentOf<E>,
    {
        fn from(value: T) -> Self {
            Self {
                uid: value.uid(),
                _marker: PhantomData,
            }
        }
    }

    /// Field types usable as `#[cedar(parent)]`: ids, options and collections of them, and
    /// [`ParentUid`]s.
    #[doc(hidden)]
    pub trait ParentValues {
        fn __push_parents(&self, out: &mut Vec<EntityUid>);
    }

    impl<T: ToUid> ParentValues for T {
        fn __push_parents(&self, out: &mut Vec<EntityUid>) {
            out.push(self.uid());
        }
    }

    impl<E> ParentValues for ParentUid<E> {
        fn __push_parents(&self, out: &mut Vec<EntityUid>) {
            out.push(self.uid.clone());
        }
    }
}

/// Field types with one static parent type (everything but `ParentUid`).
#[doc(hidden)]
pub trait ParentFieldType {
    type Parent: EntityType;
}

impl<T: EntityRef> ParentFieldType for T {
    type Parent = T::Entity;
}

macro_rules! parent_collections {
    ($($ty:ident $(<$($extra:ident),*>)?),*) => {$(
        #[cfg(feature = "engine")]
        impl<T: ParentValues $($(, $extra)*)?> ParentValues for $ty<T $($(, $extra)*)?> {
            fn __push_parents(&self, out: &mut Vec<EntityUid>) {
                for v in self { v.__push_parents(out); }
            }
        }
        impl<T: ParentFieldType $($(, $extra)*)?> ParentFieldType for $ty<T $($(, $extra)*)?> {
            type Parent = T::Parent;
        }
    )*};
}
parent_collections!(Option, Vec, BTreeSet, HashSet<S>);
use std::collections::{BTreeSet, HashSet};

#[cfg(feature = "engine")]
impl<T: ParentValues, const N: usize> ParentValues for [T; N] {
    fn __push_parents(&self, out: &mut Vec<EntityUid>) {
        for v in self {
            v.__push_parents(out);
        }
    }
}

impl<T: ParentFieldType, const N: usize> ParentFieldType for [T; N] {
    type Parent = T::Parent;
}

#[cfg(feature = "engine")]
impl<T: ParentValues> ParentValues for Box<[T]> {
    fn __push_parents(&self, out: &mut Vec<EntityUid>) {
        for v in self.iter() {
            v.__push_parents(out);
        }
    }
}

impl<T: ParentFieldType> ParentFieldType for Box<[T]> {
    type Parent = T::Parent;
}

/// The value of a computed `parents = ...` function: any iterator of parent uids.
#[doc(hidden)]
#[cfg(feature = "engine")]
pub fn __collect_parents<E, I>(parents: I, out: &mut Vec<EntityUid>)
where
    I: IntoIterator,
    I::Item: Into<ParentUid<E>>,
{
    out.extend(parents.into_iter().map(|p| p.into().into_uid()));
}

/// Values usable as an entity id: anything `Display`, and typed ids (whose id is used, not
/// their Cedar syntax). Resolved with autoref specialization in the derive's expansion.
#[doc(hidden)]
#[cfg(feature = "engine")]
pub mod id_value {
    use super::*;

    pub struct IdWrap<'a, T: ?Sized>(pub &'a T);

    pub trait ViaToUid {
        fn __entity_id(&self) -> EntityId;
    }

    impl<T: ToUid + ?Sized> ViaToUid for &IdWrap<'_, T> {
        fn __entity_id(&self) -> EntityId {
            self.0.entity_id()
        }
    }

    pub trait ViaDisplay {
        fn __entity_id(&self) -> EntityId;
    }

    impl<T: fmt::Display + ?Sized> ViaDisplay for IdWrap<'_, T> {
        fn __entity_id(&self) -> EntityId {
            EntityId::new(self.0.to_string())
        }
    }
}

/// Builds an entity, panicking with context if Cedar rejects an attribute value. That only
/// happens with a hand-written `CedarValue` that produces an invalid extension value.
#[doc(hidden)]
#[cfg(feature = "engine")]
pub fn __new_entity(
    uid: EntityUid,
    attrs: Vec<(String, RestrictedExpression)>,
    parents: Vec<EntityUid>,
    tags: Vec<(String, RestrictedExpression)>,
) -> Entity {
    match Entity::new_with_tags(uid.clone(), attrs, parents, tags) {
        Ok(e) => e,
        Err(e) => panic!(
            "typed-cedar: entity {uid} has an invalid attribute value ({e}); \
             a `CedarValue::to_expr` implementation produced an invalid expression"
        ),
    }
}
