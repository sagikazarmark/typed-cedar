# 4. Actions

**Each action is a struct, and its fields are the action's context.** A Rust enum (`ActionSet`) can wrap them for dynamic use.

## A single action

```rust
use typed_cedar::Action;

#[derive(Action)]
#[cedar(id = "viewPhoto")]                                    // action id; defaults to the struct name ("ViewPhoto")
#[cedar(principal = [User, ServiceAccount], resource = Photo)] // appliesTo
#[cedar(rename_all = "camelCase")]
pub struct ViewPhoto {
    pub authenticated: bool,                                   // context: { authenticated: Bool, sourceIp: ipaddr }
    pub source_ip: std::net::IpAddr,
}

#[derive(Action)]
#[cedar(id = "deletePhoto", principal = User, resource = Photo)]
pub struct DeletePhoto;                                         // unit struct: empty context
```

```cedar
action viewPhoto appliesTo {
  principal: [User, ServiceAccount],
  resource: [Photo],
  context: { authenticated: Bool, sourceIp: ipaddr },
};
action deletePhoto appliesTo { principal: [User], resource: [Photo] };
```

The context is part of the action value, so a request can't be built with the wrong context:

```rust
authz.check(&alice, ViewPhoto { authenticated: true, source_ip }, &photo);
authz.check(&alice, DeletePhoto, &photo);
```

Context fields support what record fields do (`rename`, `skip`, `with`, `flatten`) and every attribute type: `Option`, sets, records, entity references and extension types.

```rust
use typed_cedar::types::Datetime;

#[derive(Action)]
#[cedar(principal = User, resource = Album, rename_all = "camelCase")]
pub struct SharePhoto {
    pub recipient: UserId,                  // context.recipient: User
    pub expires_at: Option<Datetime>,       // context.expiresAt?: datetime
    pub reason: String,
}
```

## Shared context types

Many actions sharing one context, via a common type in the schema:

```rust
#[derive(typed_cedar::Record)]
#[cedar(common_type, rename_all = "camelCase")]
pub struct RequestInfo { pub source_ip: std::net::IpAddr, pub mfa: bool }

#[derive(Action)]
#[cedar(principal = User, resource = Photo, context = RequestInfo)]   // context: RequestInfo
pub struct EditPhoto(pub RequestInfo);                                 // a tuple struct holding the context

// Or shared fields plus extra ones:
#[derive(Action)]
#[cedar(principal = User, resource = Photo)]
pub struct CommentOnPhoto {
    #[cedar(flatten)] pub info: RequestInfo,   // sourceIp, mfa ...
    pub text_length: i64,                      // ... plus textLength
}
```

## Action groups

Groups are parents of actions. Policies use `action in PhotoApp::Action::"readOnly"`.

```rust
use typed_cedar::ActionGroup;

#[derive(ActionGroup)]
#[cedar(id = "readOnly")]
pub struct ReadOnly;

#[derive(ActionGroup)]
#[cedar(id = "photoActions", member_of = [AllActions])]    // groups can nest
pub struct PhotoActions;

#[derive(ActionGroup)]
#[cedar(id = "all")]
pub struct AllActions;

#[derive(Action)]
#[cedar(id = "viewPhoto", principal = User, resource = Photo, member_of = [ReadOnly, PhotoActions])]
pub struct ViewPhoto { /* ... */ }
```

```cedar
action readOnly;
action all;
action photoActions in [all];
action viewPhoto in [readOnly, photoActions] appliesTo { ... };
```

Groups can't be requested; `authz.check(&alice, ReadOnly, &photo)` is a compile error ("`ReadOnly` is not a requestable action"). If one of your groups is *also* requestable in the schema (it has its own `appliesTo`), make it an `Action` instead. Actions can be parents too: `member_of = [SomeAction]` accepts both.

Cross-namespace parents work, because the parent is a Rust type: `member_of = [platform::actions::Audited]`.

## `ActionSet`: all actions as one enum (the dynamic path)

```rust
use typed_cedar::ActionSet;

#[derive(ActionSet)]
pub enum PhotoAction {
    ViewPhoto(ViewPhoto),
    DeletePhoto(DeletePhoto),
    SharePhoto(SharePhoto),
}
```

In both builds, the derive generates:
- `From<ViewPhoto> for PhotoAction` and the like;
- `PhotoAction::CEDAR_IDS` (every action id) and `action.cedar_id()`;
- `PhotoAction::from_id(..)` and `FromStr` for unit actions. For an action with context,
  these return `ActionIdError::NeedsContext`. Construct the action with its fields and
  convert it with `.into()` instead.

With `engine`, it also generates:
- the `ActionSet` trait: `uid(&self)` and `to_context(&self)`;
- the `DescribeActionSet` trait: `schema()` and `action_entities()` (action entities, including the group hierarchy);
- `PhotoAction::schema()` as an inherent function too: a `SchemaBuilder` with every variant as a root (see 06);
- `TryFrom<&EntityUid>` for unit actions;
- `PhotoAction::from_id_and_context(..)`, which needs every action type to implement `serde::Deserialize` (with field names matching the Cedar names).

Dynamic checks, e.g. HTTP middleware mapping routes to actions:

```rust
async fn authorize(
    State(authz): State<Authorizer>,
    Extension(user): Extension<User>,
    route: MatchedRoute,
) -> Result<(), StatusCode> {
    let (action, resource): (PhotoAction, cedar_policy::EntityUid) = route_to_action(&route)?;

    // Principal and resource types are checked at runtime against appliesTo (from the derive, not a string lookup).
    // With a statically known action you'd get a compile error instead.
    // Err(Error::NotApplicable) from decide() names the action and the allowed types.
    let decision = authz.check_dyn(&user, &action, &resource).decide()      // or Request::from_dyn(..)? without the authorizer (05)
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    decision.require_allow().map_err(|_| StatusCode::FORBIDDEN)
}

// Parse by Cedar id (unit actions directly; context-carrying actions from a JSON context):
let a = PhotoAction::from_id("deletePhoto")?;                              // Ok(PhotoAction::DeletePhoto(DeletePhoto))
PhotoAction::from_id("viewPhoto");                                         // Err(ActionIdError::NeedsContext(..))
let a = PhotoAction::from_id_and_context("viewPhoto", serde_json::json!({
    "authenticated": true, "sourceIp": "10.0.0.1"
}))?;                                                                       // every action derives serde::Deserialize
```

Several `ActionSet`s can coexist (per module or service) and can contain the same action types.

## Why structs and not one enum?

| | Struct per action (+ `ActionSet`) | One enum with variants |
|---|---|---|
| `appliesTo` checked at compile time | yes: `PrincipalOf<ViewPhoto>` impls | no: variants aren't types, so it's a runtime check |
| Typed context | yes: the struct's fields | partly: variant fields, only after matching |
| Dynamic dispatch | `ActionSet` enum | native |
| Actions shared across sets/crates | yes | no |
| Boilerplate | one item per action | one item for all |

The enum gives up the compile-time guarantees, which are the reason to use this crate. With `ActionSet` you get both.
