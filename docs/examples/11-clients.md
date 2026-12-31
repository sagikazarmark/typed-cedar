# 11. Lightweight clients

A client can ask whether the current user may view a photo using just the action and the
resource ID. The server identifies the caller, builds the trusted context, loads entities
and authorizes the operation. A UI check is advisory: the server must enforce the policy
when performing the operation, even if the client never asked first.

## One model, two builds

Use the same `typed-cedar` dependency in the shared model, client and server. Here the
workspace uses a local checkout; replace the path with the same version in all three crates
when using a release that includes `engine`.

```toml
# Workspace Cargo.toml
[workspace.dependencies]
typed-cedar = { path = "../typed-cedar/crates/typed-cedar", default-features = false }
```

```toml
# shared/Cargo.toml and client/Cargo.toml
[dependencies]
typed-cedar.workspace = true
```

```toml
# server/Cargo.toml
[dependencies]
typed-cedar = { workspace = true, features = ["default"] }
```

Both `client` and `server` also depend on `shared`. Use ordinary derives in `shared`:

```rust
use typed_cedar::{Action, entity_type};

entity_type!(pub User = "PhotoApp::User"; pub Photo = "PhotoApp::Photo");

#[derive(Action)]
#[cedar(namespace = "PhotoApp", id = "viewPhoto", principal = User, resource = Photo)]
pub struct ViewPhoto {
    pub authenticated: bool,
}
```

Or use [schema-first generation](07-schema-first.md). `typed-cedar-build` can use Cedar
on the build host, including when cross-compiling. The same generated source works in both
builds. Only the engine build includes the parsed `schema()` accessor.

```rust
// client
use shared::{Photo, ViewPhoto};
use typed_cedar::{Action, ResourceOf, Uid};

fn check_target<A: Action, R: ResourceOf<A>>(
    resource: &Uid<R>,
) -> (&'static str, &'static str, &'static str, &str) {
    (A::NAMESPACE, A::ID, R::TYPE_NAME, resource.id())
}

let id = Uid::<Photo>::new("vacation.jpg");
let target = check_target::<ViewPhoto, _>(&id);
assert_eq!(target, ("PhotoApp", "viewPhoto", "PhotoApp::Photo", "vacation.jpg"));
// check_target::<ViewPhoto, _>(&Uid::<shared::User>::new("alice")); // compile error
```

`Uid` serializes as the bare ID. Include the resource type and action namespace separately
if your protocol needs them. The client never needs to construct `ViewPhoto`.

Cargo unifies features of the same dependency in a target build. Building the server enables
the engine implementations on the shared types automatically. A workspace-wide build, or any
client dependency enabling defaults, can also enable the engine. Build the client separately:

```sh
cargo check -p client --target wasm32-unknown-unknown
cargo tree -p client --target wasm32-unknown-unknown -e normal,no-proc-macro
```

The second command shows target dependencies only. `cedar-policy` should be absent.
See `tests/client` for an example using both `tests/identity` and `tests/schemafirst`.

## What is checked?

Both builds check `PrincipalOf`, `ResourceOf`, `ParentOf`, typed parent fields, enum ID
restrictions, derive syntax and [hybrid schema checks](08-hybrid.md), including value kinds.
An action or group's `member_of` list must name actions or action groups in either build.
Standard IDs support construction, comparison, ordering, hashing and bare-string serde.
`#[derive(EntityId)]` newtypes and enum entity variants convert to `Uid<E>` in either build.
For example, `let id: Uid<Visibility> = Visibility::Public.into();`.
An [action set](04-actions.md#actionset-all-actions-as-one-enum-the-dynamic-path) can list
IDs and parse unit actions without the engine.

The engine adds Cedar syntax parsing and display, schema generation, requests, loaders,
validation and authorization. It also checks conversion-specific requirements, such as
whether fields implement `CedarValue` and computed parents convert to `ParentUid`.

When mixing handwritten types and derives, remember that enabling `engine` also generates
schema implementations. For example, a handwritten `File` implementing just `EntityType`
can be the resource of a derived action in a lightweight build. Once the server enables
`engine`, the action's schema implementation needs `File: DescribeEntity` too. For a
marker type, `typed_cedar::entity_type!(pub File = "Docs::File");` supplies both.
Build the shared types with the server in CI to check those requirements.

## Migration from 0.1.0

- Default builds still enable Cedar with `ipaddr`, `decimal` and `datetime`. If you used
  `default-features = false` for an engine without extensions, add `features = ["engine"]`.
  Extension features alone do not enable Cedar. `testing` enables `engine`.
- Keep `Action` and `EntityType` for constants. Import `CedarAction` for `uid()` and
  `to_context()`, `CedarActionGroup` for group UIDs, and `CedarEntityType` for `type_name()`.
  Generic request helpers need `A: CedarAction`. Schema roots use `DescribeAction`,
  `DescribeEntity`, `DescribeActionGroup`, `DescribeActionSet`, `DescribeRecord` or
  `DescribeView`. Import `DescribeActionSet` for `action_entities()`.
- For manual implementations, put `type Entity` on `EntityRef` and `type Kind` on
  `ValueType`. Implement conversion traits only where needed. Normal derives do this for you.
- Update `typed-cedar-build` alongside `typed-cedar` and regenerate checked-in Rust before
  using it without the engine. Older output unconditionally references `cedar_policy::Schema`.
