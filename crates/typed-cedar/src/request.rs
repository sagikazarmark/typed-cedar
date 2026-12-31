//! Typed requests.

use cedar_policy::{Context, Entity, EntityUid};

use crate::{
    ActionSet, CedarAction, Error, ToEntity, ToUid,
    action::{AcceptsPrincipal, AcceptsResource},
    error::NotApplicable,
};

/// A type-checked Cedar request, plus the entities of any full values passed.
///
/// `Request::new` checks at compile time that the principal and resource are valid for the
/// action, and the action value is the context, so a request can't be built with the wrong
/// context. It needs no schema and no policies.
///
/// It is an owned, non-generic value: store it, move it across tasks, log it. Convert it with
/// `AsRef`/`From` into a [`cedar_policy::Request`], or hand it to
/// [`Authorizer::authorize`](crate::Authorizer::authorize).
#[derive(Clone, Debug)]
pub struct Request {
    inner: cedar_policy::Request,
    principal: EntityUid,
    action: EntityUid,
    resource: EntityUid,
    context: Context,
    entities: Vec<Entity>,
}

impl Request {
    /// A request for `action` by `principal` on `resource`.
    ///
    /// Full entity values passed as principal or resource are collected into
    /// [`entities`](Self::entities); ids contribute nothing.
    pub fn new<P, A, R>(principal: &P, action: A, resource: &R) -> Self
    where
        P: ToUid + ?Sized,
        A: AcceptsPrincipal<P::Entity>,
        A: CedarAction,
        R: ToUid + ?Sized,
        A: AcceptsResource<R::Entity>,
    {
        let mut entities = Vec::new();
        entities.extend(principal.__entity());
        entities.extend(resource.__entity());
        Self::from_parts(
            principal.uid(),
            A::uid().clone(),
            resource.uid(),
            action.to_context(),
        )
        .with_cedar_entities(entities)
    }

    /// A request for an action held by an [`ActionSet`]. The principal and resource types are
    /// checked at runtime against the action's `appliesTo`.
    pub fn from_dyn<S: ActionSet>(
        principal: &(impl DynUid + ?Sized),
        action: &S,
        resource: &(impl DynUid + ?Sized),
    ) -> Result<Self, Error> {
        let (principal_uid, resource_uid) = (principal.__dyn_uid(), resource.__dyn_uid());
        let (principals, resources) = action.__applies_to();
        for (role, uid, allowed) in [
            ("principal", &principal_uid, principals),
            ("resource", &resource_uid, resources),
        ] {
            let found = uid.type_name().to_string();
            if !allowed.contains(&found.as_str()) {
                return Err(Error::NotApplicable(NotApplicable {
                    action: action.uid().to_string(),
                    role,
                    found,
                    allowed: allowed.to_vec(),
                }));
            }
        }
        let mut entities = Vec::new();
        entities.extend(principal.__dyn_entity());
        entities.extend(resource.__dyn_entity());
        Ok(Self::from_parts(
            principal_uid,
            action.uid().clone(),
            resource_uid,
            action.to_context(),
        )
        .with_cedar_entities(entities))
    }

    /// A request from untyped parts. No compile-time checks: prefer [`Request::new`].
    pub fn from_parts(
        principal: EntityUid,
        action: EntityUid,
        resource: EntityUid,
        context: Context,
    ) -> Self {
        let inner = cedar_policy::Request::new(
            principal.clone(),
            action.clone(),
            resource.clone(),
            context.clone(),
            None,
        )
        .expect("typed-cedar: without a schema, Cedar requests can't fail to build");
        Self {
            inner,
            principal,
            action,
            resource,
            context,
            entities: Vec::new(),
        }
    }

    /// Adds an entity that travels with the request (e.g. an ancestor policies need).
    pub fn with_entity(mut self, entity: &(impl ToEntity + ?Sized)) -> Self {
        self.entities.push(entity.to_entity());
        self
    }

    /// Adds entities that travel with the request.
    pub fn with_entities<I>(mut self, entities: I) -> Self
    where
        I: IntoIterator,
        I::Item: IntoEntity,
    {
        self.entities
            .extend(entities.into_iter().map(IntoEntity::into_entity));
        self
    }

    fn with_cedar_entities(mut self, entities: Vec<Entity>) -> Self {
        self.entities.extend(entities);
        self
    }

    pub fn principal(&self) -> &EntityUid {
        &self.principal
    }

    pub fn action(&self) -> &EntityUid {
        &self.action
    }

    pub fn resource(&self) -> &EntityUid {
        &self.resource
    }

    pub fn context(&self) -> &Context {
        &self.context
    }

    /// The entities that travel with the request: full principal/resource values and anything
    /// added with [`with_entity`](Self::with_entity).
    pub fn entities(&self) -> &[Entity] {
        &self.entities
    }

    /// The Cedar request and the entities.
    pub fn into_parts(self) -> (cedar_policy::Request, Vec<Entity>) {
        (self.inner, self.entities)
    }

    /// The Cedar request, validated against `schema` (principal and resource types, context).
    pub fn to_cedar_checked(
        &self,
        schema: &cedar_policy::Schema,
    ) -> Result<cedar_policy::Request, Error> {
        Ok(cedar_policy::Request::new(
            self.principal.clone(),
            self.action.clone(),
            self.resource.clone(),
            self.context.clone(),
            Some(schema),
        )?)
    }
}

impl AsRef<cedar_policy::Request> for Request {
    fn as_ref(&self) -> &cedar_policy::Request {
        &self.inner
    }
}

impl From<Request> for cedar_policy::Request {
    /// The Cedar request. The collected entities are dropped; use
    /// [`Request::into_parts`] to keep them.
    fn from(r: Request) -> Self {
        r.inner
    }
}

/// Anything that names an entity, typed or not: every [`ToUid`] and a raw [`EntityUid`].
/// Used by the dynamic APIs.
pub trait DynUid {
    #[doc(hidden)]
    fn __dyn_uid(&self) -> EntityUid;
    #[doc(hidden)]
    fn __dyn_entity(&self) -> Option<Entity>;
}

impl<T: ToUid + ?Sized> DynUid for T {
    fn __dyn_uid(&self) -> EntityUid {
        self.uid()
    }
    fn __dyn_entity(&self) -> Option<Entity> {
        self.__entity()
    }
}

impl DynUid for EntityUid {
    fn __dyn_uid(&self) -> EntityUid {
        self.clone()
    }
    fn __dyn_entity(&self) -> Option<Entity> {
        None
    }
}

/// Anything that converts into a [`cedar_policy::Entity`]: references to [`ToEntity`] values and
/// Cedar entities themselves.
pub trait IntoEntity {
    fn into_entity(self) -> Entity;
}

impl<T: ToEntity + ?Sized> IntoEntity for &T {
    fn into_entity(self) -> Entity {
        self.to_entity()
    }
}

impl IntoEntity for Entity {
    fn into_entity(self) -> Entity {
        self
    }
}

impl IntoEntity for &Entity {
    fn into_entity(self) -> Entity {
        self.clone()
    }
}
