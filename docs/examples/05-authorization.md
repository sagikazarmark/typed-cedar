# 5. Requests and authorization

Three layers. Each one is built from the one below it, and you can stop at any of them:

| Layer | You get | You bring |
|---|---|---|
| Pieces: `uid()`, `to_context()`, `to_entity()` | single `cedar_policy` values | everything else |
| `Request` | a type-checked `cedar_policy::Request`, plus the entities you passed | your own authorizer, policies and entity store |
| `Authorizer` | a decision | policies and a schema |

## Requests

`Request::new` takes the same arguments as `authz.check`, with the same compile-time checks, and needs nothing else: no schema, no policies.

```rust
use typed_cedar::Request;

let req = Request::new(&alice, ViewPhoto { authenticated: true, source_ip }, &photo);
Request::new(&photo, ViewPhoto { .. }, &alice);   // compile error: `Photo` is not a valid principal for action `ViewPhoto`
```

`Request` is an owned value: the uids, the context, and the entities of any full values you passed (`alice` and `photo` here; nothing for ids). It isn't generic, so you can store it, send it to another task, or log it.

```rust
let cedar_req: &cedar_policy::Request = req.as_ref();                    // AsRef: borrow, e.g. for cedar_policy::Authorizer::is_authorized
let cedar_req: cedar_policy::Request = req.into();                       // From<Request> for cedar_policy::Request (drops the collected entities)
let cedar_req: cedar_policy::Request = req.to_cedar_checked(&schema)?;   // validates the types and the context against the schema
let entities: &[cedar_policy::Entity] = req.entities();                  // [alice, photo]

let (cedar_req, entities) = req.into_parts();                            // owned, both

// Accessors, e.g. for logging or audit records:
req.principal();   // &EntityUid: PhotoApp::User::"alice"
req.action();      // &EntityUid: PhotoApp::Action::"viewPhoto"
req.resource();    // &EntityUid
req.context();     // &cedar_policy::Context
```

Any API that takes `impl Into<cedar_policy::Request>` accepts a `Request` directly. There is no conversion the other way: a plain `cedar_policy::Request` has no types to check.

With your own authorizer setup:

```rust
let req = Request::new(&alice, ViewPhoto { .. }, &photo).with_entity(&album);   // extra entities travel with the request
let (cedar_req, entities) = req.into_parts();

let entities = cedar_policy::Entities::from_entities(entities, Some(&schema))?;   // with a schema, Cedar adds the action entities
let response = cedar_policy::Authorizer::new().is_authorized(&cedar_req, &policies, &entities);
```

Without a schema there are no action entities in the store, so `action in PhotoApp::Action::"readOnly"` is silently false. Add them with `PhotoAction::action_entities()` (04).

Dynamic actions (an `ActionSet`, see 04) check principal and resource types at runtime instead:

```rust
let req = Request::from_dyn(&user, &action, &resource_uid)?;   // Err(Error::NotApplicable(..)) names the action and the allowed types
```

### The pieces

```rust
use typed_cedar::{CedarAction, ToEntity, ToUid};

let action_uid: &cedar_policy::EntityUid = ViewPhoto::uid();
let ctx: cedar_policy::Context = ViewPhoto { .. }.to_context();
let uid: cedar_policy::EntityUid = alice.uid();                       // any ToUid: values, Uid<E>, id newtypes
let entity: cedar_policy::Entity = alice.to_entity();
let json: serde_json::Value = alice.to_entity().to_json_value()?;     // Cedar entity JSON (e.g. for AVP)
```

## The `Authorizer`

`Authorizer` = `Request` + a schema + an entity store + `cedar_policy::Authorizer`. It also handles the things that go wrong when you wire those up by hand: action entities in the store, policy validation, missing entities.

```rust
use typed_cedar::Authorizer;

let schema: cedar_policy::Schema = PhotoAction::schema().build_schema()?;   // or generated (07), or parsed
let policies: cedar_policy::PolicySet = std::fs::read_to_string("policies.cedar")?.parse()?;

// The schema is mandatory: it supplies the action entities (so `action in ...` works),
// and policies are validated against it (strict mode).
let authz = Authorizer::new(policies, schema)?;      // Err(Error::Policies(..)) if a policy doesn't validate
// Authorizer::new_unvalidated(policies, schema) skips policy validation.
```

`authz.check(p, a, r)` is shorthand for `authz.authorize(Request::new(p, a, r))`, so a `Request` built elsewhere (in middleware, say) goes through the same path:

```rust
let decision = authz.authorize(req).in_store(&store).decide()?;
```

A single check:

```rust
let decision = authz
    .check(&alice, ViewPhoto { authenticated: true, source_ip }, &photo)  // full values go into the store automatically
    .with_entity(&album)                                                  // other entities policies need
    .with_entities(&alice_groups)                                         // references to ToEntity values, or cedar_policy::Entity
    .decide()?;                                                           // Err only on schema / request validation failure

if decision.is_allowed() { /* ... */ }
decision.decision();                      // cedar_policy::Decision
decision.require_allow()?;                // -> Result<(), Denied>: determining forbids, errors, missing entities
let ids: Vec<_> = decision.reasons().collect();    // determining policy ids
let errs: Vec<_> = decision.errors().collect();    // evaluation errors (e.g. missing attribute)
decision.missing_entities();              // principal / resource not in the store
decision.response();                      // Cedar's Response
```

Passing ids instead of values means the caller supplies the entities:

```rust
let decision = authz
    .check(&alice_id, DeletePhoto, &photo_id)       // Uid<User>, PhotoId
    .in_store(&store)                               // an EntityStore (below) or a cedar_policy::Entities you maintain
    .decide()?;
// decision.missing_entities() lists the principal or resource if it isn't in the store (and with
// feature "tracing" a warning is logged). Missing entities otherwise lead to a silent deny, the most
// common Cedar bug.
```

Reusing a prepared entity store across many checks:

```rust
let entities = authz.entities()
    .with_entity(&alice)
    .with_entities(&photos)
    .build()?;                                       // EntityStore: validated against the schema, includes action entities

for photo in &photos {
    let allowed = authz.check(&alice, ViewPhoto { .. }, photo).in_store(&entities).decide()?.is_allowed();
}
```

Entities added to a check (`with_entity`, full values passed as principal or resource) go on top of the store.

## Entity loading

Load entities on demand, including the ancestor closure, instead of assembling the store by hand.

### Typed loaders per entity type

```rust
use typed_cedar::{Loader, Uid};

let loader = Loader::new()
    .entity::<User, _, _>(|ids: &[Uid<User>]| db.users_by_ids(ids))            // any IntoIterator of ToEntity values
    .entity::<UserGroup, _, _>(|ids: &[Uid<UserGroup>]| db.groups_by_ids(ids))
    .entity::<Photo, _, _>(|ids: &[Uid<Photo>]| db.photos_by_ids(ids))
    .try_entity::<Album, _, _, _>(|ids: &[Uid<Album>]| db.try_albums_by_ids(ids)); // fallible: Result<_, impl Into<BoxError>>

let decision = authz
    .check(&alice_id, ViewPhoto { .. }, &photo_id)
    .load_with(&loader)?            // -> Result<Check>: loads principal + resource, then their parents, repeatedly, until no new uids
    .decide()?;
```

`Loader::entity` keys loaders by `E::TYPE_NAME`. Rules:
- the principal's and resource's types must have a loader unless those entities were provided (as full values, `with_entity`, or the store); otherwise `load_with` fails with `Error::MissingLoader` naming the type, not a silent deny;
- parent types without a loader are skipped;
- parents of provided entities are followed too, and entities the check already has aren't loaded again;
- a failing `try_entity` loader gives `Error::Load` with the type name and your error as its source.

### Async

```rust
let loader = AsyncLoader::new()
    .entity::<User, _, _, _>(|ids: Vec<Uid<User>>| async move { db.users_by_ids(&ids).await })
    .entity::<Photo, _, _, _>(|ids: Vec<Uid<Photo>>| async move { db.photos_by_ids(&ids).await });
    // .try_entity::<E, _, _, _, _>(..) for fallible loaders

let decision = authz.check(&alice_id, ViewPhoto { .. }, &photo_id)
    .load_with_async(&loader).await?
    .decide()?;
```

### Implementing the loader trait directly

```rust
impl typed_cedar::EntityLoader for MyStore {
    type Error = sqlx::Error;                        // anything Into<BoxError>
    async fn load(&self, uids: &[cedar_policy::EntityUid]) -> Result<Vec<cedar_policy::Entity>, Self::Error> {
        // one query per type, dispatched on uid.type_name(); return the ones that exist
    }
    fn handles(&self, type_name: &str) -> bool {     // optional; default: every type
        matches!(type_name, "PhotoApp::User" | "PhotoApp::Photo" | "PhotoApp::UserGroup")
    }
}

let decision = authz.check(&alice_id, ViewPhoto { .. }, &photo_id).load_with_async(&store).await?.decide()?;
```

`handles` plays the role of the registered types: a principal or resource type it rejects is `Error::MissingLoader`, and parents of rejected types aren't requested. The trait's future is `Send`, so it works in axum or tonic handlers.

