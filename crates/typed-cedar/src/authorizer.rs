//! The authorizer facade.

use std::collections::{HashMap, HashSet};

use cedar_policy::{Entities, Entity, EntityUid, PolicyId, PolicySet, Response, Schema};

use crate::{
    ActionSet, CedarAction, Error, Request, ToEntity, ToUid,
    action::{AcceptsPrincipal, AcceptsResource},
    error::PolicyErrors,
    loader::{EntityLoader, Loader, is_action, load_closure_async},
    request::{DynUid, IntoEntity},
};

/// Policies plus a schema, ready to answer typed requests.
///
/// The schema is mandatory: it supplies the action entities (so `action in ...` works), every
/// policy is validated against it, and every entity store and request is checked against it.
/// Missing entities are the most common Cedar bug (they lead to a silent deny), so decisions
/// report a principal or resource that wasn't in the store.
#[derive(Clone, Debug)]
pub struct Authorizer {
    policies: PolicySet,
    schema: Schema,
    cedar: cedar_policy::Authorizer,
}

impl Authorizer {
    /// Validates `policies` against `schema` (strict mode) and builds the authorizer.
    pub fn new(policies: PolicySet, schema: Schema) -> Result<Self, Error> {
        let result = cedar_policy::Validator::new(schema.clone())
            .validate(&policies, cedar_policy::ValidationMode::default());
        if !result.validation_passed() {
            let errors = result
                .validation_errors()
                .map(ToString::to_string)
                .collect();
            return Err(Error::Policies(PolicyErrors { errors }));
        }
        Ok(Self::new_unvalidated(policies, schema))
    }

    /// Builds the authorizer without validating the policies.
    pub fn new_unvalidated(policies: PolicySet, schema: Schema) -> Self {
        Self {
            policies,
            schema,
            cedar: cedar_policy::Authorizer::new(),
        }
    }

    pub fn policies(&self) -> &PolicySet {
        &self.policies
    }

    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    /// Checks `action` by `principal` on `resource`. Wrong combinations don't compile.
    pub fn check<P, A, R>(&self, principal: &P, action: A, resource: &R) -> Check<'_>
    where
        P: ToUid + ?Sized,
        A: AcceptsPrincipal<P::Entity>,
        A: CedarAction,
        R: ToUid + ?Sized,
        A: AcceptsResource<R::Entity>,
    {
        self.authorize(Request::new(principal, action, resource))
    }

    /// Checks an action held by an [`ActionSet`]; principal and resource types are checked at
    /// runtime (the error surfaces from [`Check::decide`]).
    pub fn check_dyn<S: ActionSet>(
        &self,
        principal: &(impl DynUid + ?Sized),
        action: &S,
        resource: &(impl DynUid + ?Sized),
    ) -> Check<'_> {
        Check::new(self, Request::from_dyn(principal, action, resource))
    }

    /// Checks an action by uid with a context from any `Serialize` value. The context is parsed
    /// with the schema's types and validated at runtime instead of compile time.
    pub fn check_with_context<T: serde::Serialize>(
        &self,
        principal: &(impl DynUid + ?Sized),
        action: &EntityUid,
        context: crate::SerdeContext<T>,
        resource: &(impl DynUid + ?Sized),
    ) -> Check<'_> {
        let request = context.to_context(&self.schema, action).map(|ctx| {
            let mut r = Request::from_parts(
                principal.__dyn_uid(),
                action.clone(),
                resource.__dyn_uid(),
                ctx,
            );
            if let Some(e) = principal.__dyn_entity() {
                r = r.with_entities([e]);
            }
            if let Some(e) = resource.__dyn_entity() {
                r = r.with_entities([e]);
            }
            r
        });
        Check::new(self, request)
    }

    /// Checks a request built elsewhere.
    pub fn authorize(&self, request: Request) -> Check<'_> {
        Check::new(self, Ok(request))
    }

    /// Starts an entity store to reuse across many checks.
    pub fn entities(&self) -> StoreBuilder<'_> {
        StoreBuilder {
            authz: self,
            entities: Vec::new(),
        }
    }

    fn store(&self, entities: Vec<Entity>) -> Result<Entities, Error> {
        Ok(Entities::from_entities(
            dedup(entities),
            Some(&self.schema),
        )?)
    }
}

fn dedup(entities: Vec<Entity>) -> Vec<Entity> {
    let mut seen: HashMap<EntityUid, usize> = HashMap::new();
    let mut out: Vec<Entity> = Vec::with_capacity(entities.len());
    for e in entities {
        match seen.get(&e.uid()) {
            Some(&i) => out[i] = e, // the later value wins
            None => {
                seen.insert(e.uid(), out.len());
                out.push(e);
            }
        }
    }
    out
}

/// An entity store, validated against the authorizer's schema, including action entities.
#[derive(Clone, Debug)]
pub struct EntityStore {
    entities: Entities,
}

impl EntityStore {
    pub fn entities(&self) -> &Entities {
        &self.entities
    }

    pub fn into_entities(self) -> Entities {
        self.entities
    }

    pub fn contains(&self, uid: &EntityUid) -> bool {
        self.entities.get(uid).is_some()
    }
}

/// Entity stores usable with [`Check::in_store`]: [`EntityStore`] and Cedar's own `Entities`.
pub trait Store {
    #[doc(hidden)]
    fn __entities(&self) -> &Entities;
}

impl Store for EntityStore {
    fn __entities(&self) -> &Entities {
        &self.entities
    }
}

impl Store for Entities {
    fn __entities(&self) -> &Entities {
        self
    }
}

/// Builds an [`EntityStore`].
#[derive(Debug)]
pub struct StoreBuilder<'a> {
    authz: &'a Authorizer,
    entities: Vec<Entity>,
}

impl StoreBuilder<'_> {
    pub fn with_entity(mut self, entity: &(impl ToEntity + ?Sized)) -> Self {
        self.entities.push(entity.to_entity());
        self
    }

    pub fn with_entities<I>(mut self, entities: I) -> Self
    where
        I: IntoIterator,
        I::Item: IntoEntity,
    {
        self.entities
            .extend(entities.into_iter().map(IntoEntity::into_entity));
        self
    }

    /// Validates the entities against the schema and adds the action entities.
    pub fn build(self) -> Result<EntityStore, Error> {
        Ok(EntityStore {
            entities: self.authz.store(self.entities)?,
        })
    }
}

/// One authorization check being assembled.
#[must_use = "a check does nothing until `decide()` is called"]
#[derive(Debug)]
pub struct Check<'a> {
    authz: &'a Authorizer,
    request: Result<Request, Error>,
    extra: Vec<Entity>,
    store: Option<&'a Entities>,
}

impl<'a> Check<'a> {
    fn new(authz: &'a Authorizer, request: Result<Request, Error>) -> Self {
        Self {
            authz,
            request,
            extra: Vec::new(),
            store: None,
        }
    }

    /// The request being checked.
    pub fn request(&self) -> Result<&Request, &Error> {
        self.request.as_ref()
    }

    /// Adds an entity policies need (an ancestor, an attribute's target, ...).
    pub fn with_entity(mut self, entity: &(impl ToEntity + ?Sized)) -> Self {
        self.extra.push(entity.to_entity());
        self
    }

    /// Adds entities policies need.
    pub fn with_entities<I>(mut self, entities: I) -> Self
    where
        I: IntoIterator,
        I::Item: IntoEntity,
    {
        self.extra
            .extend(entities.into_iter().map(IntoEntity::into_entity));
        self
    }

    /// Uses a prepared store. Entities added to the check go on top of it.
    pub fn in_store(mut self, store: &'a impl Store) -> Self {
        self.store = Some(store.__entities());
        self
    }

    /// What to load: the entities already known, the uids that must be loadable (principal and
    /// resource), and where to start (those plus the parents of provided entities).
    fn load_plan(&self, request: &Request) -> (HashSet<EntityUid>, Vec<EntityUid>, Vec<EntityUid>) {
        let provided = || request.entities().iter().chain(&self.extra);
        let mut known: HashSet<EntityUid> = provided().map(Entity::uid).collect();
        if let Some(store) = self.store {
            known.extend(store.iter().map(Entity::uid));
        }
        let required = vec![request.principal().clone(), request.resource().clone()];
        let mut start = required.clone();
        start.extend(provided().flat_map(crate::loader::parents_of));
        (known, required, start)
    }

    /// Loads the principal, the resource and their ancestors with `loader` (skipping entities
    /// the check already has).
    pub fn load_with(mut self, loader: &Loader) -> Result<Self, Error> {
        let request = self.request.as_ref().map_err(clone_err)?;
        let (mut known, required, start) = self.load_plan(request);
        let loaded = loader.load_closure(&mut known, &required, start)?;
        self.extra.extend(loaded);
        Ok(self)
    }

    /// [`load_with`](Self::load_with) for async loaders.
    pub async fn load_with_async(mut self, loader: &impl EntityLoader) -> Result<Self, Error> {
        let request = self.request.as_ref().map_err(clone_err)?;
        let (mut known, required, start) = self.load_plan(request);
        let loaded = load_closure_async(loader, &mut known, &required, start).await?;
        self.extra.extend(loaded);
        Ok(self)
    }

    /// Validates the request and entities against the schema and evaluates the policies.
    ///
    /// Errors only on schema violations (request, context or entities); a deny is a
    /// [`Decision`].
    pub fn decide(self) -> Result<Decision, Error> {
        let authz = self.authz;
        let request = self.request?;
        let cedar_request = request.to_cedar_checked(&authz.schema)?;
        let (_, mut entities) = request.into_parts();
        entities.extend(self.extra);

        let owned;
        let store: &Entities = match self.store {
            None => {
                owned = authz.store(entities)?;
                &owned
            }
            Some(store) => {
                let missing_actions = cedar_request
                    .action()
                    .is_some_and(|a| store.get(a).is_none());
                if entities.is_empty() && !missing_actions {
                    store
                } else {
                    let mut extra = dedup(entities);
                    if missing_actions {
                        let actions = authz.schema.action_entities()?;
                        extra.extend(
                            actions
                                .into_iter()
                                .filter(|a| store.get(&a.uid()).is_none()),
                        );
                    }
                    owned = store.clone().upsert_entities(extra, Some(&authz.schema))?;
                    &owned
                }
            }
        };

        let missing: Vec<EntityUid> = [cedar_request.principal(), cedar_request.resource()]
            .into_iter()
            .flatten()
            .filter(|u| !is_action(u) && store.get(u).is_none())
            .cloned()
            .collect();
        #[cfg(feature = "tracing")]
        for m in &missing {
            tracing::warn!(entity = %m, "entity is not in the store; policies that read its attributes or ancestors won't match");
        }

        let response = authz
            .cedar
            .is_authorized(&cedar_request, &authz.policies, store);
        Ok(Decision { response, missing })
    }
}

fn clone_err(e: &Error) -> Error {
    // Request construction errors are the only ones stored in a check; re-render them.
    match e {
        Error::NotApplicable(n) => Error::NotApplicable(n.clone()),
        other => Error::Schema(crate::SchemaError::new(other.to_string(), None)),
    }
}

/// The outcome of a check.
#[derive(Clone, Debug)]
pub struct Decision {
    response: Response,
    missing: Vec<EntityUid>,
}

impl Decision {
    pub fn is_allowed(&self) -> bool {
        self.response.decision() == cedar_policy::Decision::Allow
    }

    pub fn decision(&self) -> cedar_policy::Decision {
        self.response.decision()
    }

    /// `Ok` if allowed; otherwise the determining policies and errors.
    pub fn require_allow(&self) -> Result<(), Denied> {
        if self.is_allowed() {
            Ok(())
        } else {
            Err(Denied {
                reasons: self.reasons().cloned().collect(),
                errors: self.errors().map(ToString::to_string).collect(),
                missing: self.missing.clone(),
            })
        }
    }

    /// The determining policies: the permits that allowed, or the forbids that denied.
    pub fn reasons(&self) -> impl Iterator<Item = &PolicyId> {
        self.response.diagnostics().reason()
    }

    /// Policy evaluation errors (e.g. a missing attribute). Erroring policies are skipped.
    pub fn errors(&self) -> impl Iterator<Item = &cedar_policy::AuthorizationError> {
        self.response.diagnostics().errors()
    }

    /// The principal or resource, if it wasn't in the entity store. Policies reading its
    /// attributes or ancestors can't match, which usually means a silent deny.
    pub fn missing_entities(&self) -> &[EntityUid] {
        &self.missing
    }

    /// Cedar's response.
    pub fn response(&self) -> &Response {
        &self.response
    }
}

/// A denied check, with the explanation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Denied {
    /// The forbid policies that denied (empty if no permit matched).
    pub reasons: Vec<PolicyId>,
    /// Policy evaluation errors.
    pub errors: Vec<String>,
    /// Entities missing from the store.
    pub missing: Vec<EntityUid>,
}

impl std::fmt::Display for Denied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.reasons.is_empty() {
            f.write_str("denied: no policy permits the request")?;
        } else {
            let ids: Vec<String> = self.reasons.iter().map(ToString::to_string).collect();
            write!(f, "denied by {}", ids.join(", "))?;
        }
        if !self.errors.is_empty() {
            write!(
                f,
                " ({} policy error(s): {})",
                self.errors.len(),
                self.errors.join("; ")
            )?;
        }
        if !self.missing.is_empty() {
            let m: Vec<String> = self.missing.iter().map(ToString::to_string).collect();
            write!(f, " (not in the entity store: {})", m.join(", "))?;
        }
        Ok(())
    }
}

impl std::error::Error for Denied {}
