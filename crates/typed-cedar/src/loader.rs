//! Loading the entities a request needs, on demand.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    future::Future,
    pin::Pin,
    sync::Arc,
};

use cedar_policy::{Entity, EntityUid};

use crate::{EntityType, Error, ToEntity, Uid, error::BoxError};

type SyncLoadFn = Arc<dyn Fn(&[EntityUid]) -> Result<Vec<Entity>, Error> + Send + Sync>;
type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;
type AsyncLoadFn =
    Arc<dyn Fn(Vec<EntityUid>) -> BoxFuture<Result<Vec<Entity>, Error>> + Send + Sync>;

/// Loads entities on demand, one function per entity type.
///
/// [`Check::load_with`](crate::Check::load_with) loads the principal and the resource, then
/// their parents, repeatedly, until nothing new is referenced. The principal's and resource's
/// types must have a loader (otherwise the check fails naming the type, rather than silently
/// denying); parents of a type without a loader are left out of the store.
///
/// ```ignore
/// let loader = Loader::new()
///     .entity::<User, _, _>(|ids: &[Uid<User>]| db.users_by_ids(ids))
///     .try_entity::<Photo, _, _, _>(|ids| db.try_photos_by_ids(ids));
/// ```
#[derive(Clone, Default)]
pub struct Loader {
    loaders: HashMap<&'static str, SyncLoadFn>,
}

impl std::fmt::Debug for Loader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loader")
            .field("types", &self.loaders.keys().collect::<Vec<_>>())
            .finish()
    }
}

fn typed<E: EntityType>(uids: &[EntityUid]) -> Vec<Uid<E>> {
    uids.iter()
        .map(|u| Uid::new_unchecked(u.id().unescaped().to_owned()))
        .collect()
}

impl Loader {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an infallible loader for entity type `E`.
    pub fn entity<E, F, I>(mut self, f: F) -> Self
    where
        E: EntityType,
        F: Fn(&[Uid<E>]) -> I + Send + Sync + 'static,
        I: IntoIterator,
        I::Item: ToEntity,
    {
        self.loaders.insert(
            E::TYPE_NAME,
            Arc::new(move |uids| {
                Ok(f(&typed::<E>(uids))
                    .into_iter()
                    .map(|v| v.to_entity())
                    .collect())
            }),
        );
        self
    }

    /// Registers a fallible loader for entity type `E`.
    pub fn try_entity<E, F, I, Err>(mut self, f: F) -> Self
    where
        E: EntityType,
        F: Fn(&[Uid<E>]) -> Result<I, Err> + Send + Sync + 'static,
        I: IntoIterator,
        I::Item: ToEntity,
        Err: Into<BoxError>,
    {
        self.loaders.insert(
            E::TYPE_NAME,
            Arc::new(move |uids| match f(&typed::<E>(uids)) {
                Ok(items) => Ok(items.into_iter().map(|v| v.to_entity()).collect()),
                Err(e) => Err(Error::Load {
                    type_name: E::TYPE_NAME.to_owned(),
                    source: e.into(),
                }),
            }),
        );
        self
    }

    /// Loads the closure of `start` (minus `known`) under the parent relation. `required` (the
    /// principal and resource) must have loaders unless known.
    pub(crate) fn load_closure(
        &self,
        known: &mut HashSet<EntityUid>,
        required: &[EntityUid],
        start: Vec<EntityUid>,
    ) -> Result<Vec<Entity>, Error> {
        require_loaders(required, known, |ty| self.loaders.contains_key(ty))?;
        let mut loaded = Vec::new();
        let mut frontier = start;
        loop {
            let batch = next_batch(known, std::mem::take(&mut frontier));
            if batch.is_empty() {
                return Ok(loaded);
            }
            for (ty, uids) in batch {
                let Some(f) = self.loaders.get(ty.as_str()) else {
                    continue;
                };
                for e in f(&uids)? {
                    frontier.extend(parents_of(&e));
                    known.insert(e.uid());
                    loaded.push(e);
                }
            }
        }
    }
}

/// An entity source with async loading, e.g. a database. Implement it directly to load
/// several types in one query, or use [`AsyncLoader`].
pub trait EntityLoader: Send + Sync {
    type Error: Into<BoxError>;

    /// Loads the entities with these uids. Uids of any type can be requested; return the ones
    /// that exist (missing ones are left out of the store).
    fn load(
        &self,
        uids: &[EntityUid],
    ) -> impl Future<Output = Result<Vec<Entity>, Self::Error>> + Send;

    /// Whether entities of this type can be loaded. A check whose principal or resource type
    /// isn't handled fails; parents of unhandled types aren't requested.
    fn handles(&self, type_name: &str) -> bool {
        let _ = type_name;
        true
    }
}

/// [`Loader`]'s async counterpart: one async function per entity type.
///
/// ```ignore
/// let loader = AsyncLoader::new()
///     .entity::<User, _, _, _>(|ids: Vec<Uid<User>>| async move { db.users_by_ids(&ids).await });
/// ```
#[derive(Clone, Default)]
pub struct AsyncLoader {
    loaders: HashMap<&'static str, AsyncLoadFn>,
}

impl std::fmt::Debug for AsyncLoader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AsyncLoader")
            .field("types", &self.loaders.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl AsyncLoader {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an infallible async loader for entity type `E`.
    pub fn entity<E, F, Fut, I>(mut self, f: F) -> Self
    where
        E: EntityType,
        F: Fn(Vec<Uid<E>>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = I> + Send + 'static,
        I: IntoIterator,
        I::Item: ToEntity,
    {
        self.loaders.insert(
            E::TYPE_NAME,
            Arc::new(move |uids| {
                let fut = f(typed::<E>(&uids));
                Box::pin(async move { Ok(fut.await.into_iter().map(|v| v.to_entity()).collect()) })
            }),
        );
        self
    }

    /// Registers a fallible async loader for entity type `E`.
    pub fn try_entity<E, F, Fut, I, Err>(mut self, f: F) -> Self
    where
        E: EntityType,
        F: Fn(Vec<Uid<E>>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<I, Err>> + Send + 'static,
        I: IntoIterator,
        I::Item: ToEntity,
        Err: Into<BoxError>,
    {
        self.loaders.insert(
            E::TYPE_NAME,
            Arc::new(move |uids| {
                let fut = f(typed::<E>(&uids));
                Box::pin(async move {
                    match fut.await {
                        Ok(items) => Ok(items.into_iter().map(|v| v.to_entity()).collect()),
                        Err(e) => Err(Error::Load {
                            type_name: E::TYPE_NAME.to_owned(),
                            source: e.into(),
                        }),
                    }
                })
            }),
        );
        self
    }
}

impl EntityLoader for AsyncLoader {
    type Error = Error;

    async fn load(&self, uids: &[EntityUid]) -> Result<Vec<Entity>, Error> {
        let mut by_type: BTreeMap<String, Vec<EntityUid>> = BTreeMap::new();
        for u in uids {
            by_type
                .entry(u.type_name().to_string())
                .or_default()
                .push(u.clone());
        }
        let mut out = Vec::new();
        for (ty, uids) in by_type {
            let Some(f) = self.loaders.get(ty.as_str()) else {
                continue;
            };
            out.extend(f(uids).await?);
        }
        Ok(out)
    }

    fn handles(&self, type_name: &str) -> bool {
        self.loaders.contains_key(type_name)
    }
}

/// Loads the closure of `start` with an async loader.
pub(crate) async fn load_closure_async<L: EntityLoader>(
    loader: &L,
    known: &mut HashSet<EntityUid>,
    required: &[EntityUid],
    start: Vec<EntityUid>,
) -> Result<Vec<Entity>, Error> {
    require_loaders(required, known, |ty| loader.handles(ty))?;
    let mut loaded = Vec::new();
    let mut frontier = start;
    loop {
        let batch: Vec<EntityUid> = next_batch(known, std::mem::take(&mut frontier))
            .into_iter()
            .filter(|(ty, _)| loader.handles(ty))
            .flat_map(|(_, uids)| uids)
            .collect();
        if batch.is_empty() {
            return Ok(loaded);
        }
        let entities = loader.load(&batch).await.map_err(|e| Error::Load {
            type_name: batch
                .first()
                .map(|u| u.type_name().to_string())
                .unwrap_or_default(),
            source: e.into(),
        })?;
        for e in entities {
            frontier.extend(parents_of(&e));
            known.insert(e.uid());
            loaded.push(e);
        }
    }
}

/// The uids still to load, grouped by type; marks them known (so missing entities aren't
/// requested again). Action entities come from the schema and are skipped.
fn next_batch(
    known: &mut HashSet<EntityUid>,
    frontier: Vec<EntityUid>,
) -> BTreeMap<String, Vec<EntityUid>> {
    let mut batch: BTreeMap<String, Vec<EntityUid>> = BTreeMap::new();
    for u in frontier {
        if is_action(&u) || !known.insert(u.clone()) {
            continue;
        }
        batch.entry(u.type_name().to_string()).or_default().push(u);
    }
    batch
}

fn require_loaders(
    required: &[EntityUid],
    known: &HashSet<EntityUid>,
    handles: impl Fn(&str) -> bool,
) -> Result<(), Error> {
    for u in required
        .iter()
        .filter(|u| !is_action(u) && !known.contains(*u))
    {
        let ty = u.type_name().to_string();
        if !handles(&ty) {
            return Err(Error::MissingLoader { type_name: ty });
        }
    }
    Ok(())
}

pub(crate) fn is_action(u: &EntityUid) -> bool {
    u.type_name().basename() == "Action"
}

pub(crate) fn parents_of(e: &Entity) -> Vec<EntityUid> {
    let (_, _, parents) = e.clone().into_inner();
    parents.into_iter().collect()
}
