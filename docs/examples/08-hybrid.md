# 8. Hybrid: your own structs, checked against the schema at compile time

The schema is the source of truth (07). Entity data lives in your own structs: DB rows, DTOs, claims (03). The derive proves each struct matches the schema, at compile time.

## Setup

The same as 07: build.rs + `#[typed_cedar::schema("photoapp")] pub mod schema {}`. Then point derives at the schema module:

```rust
use crate::authz::schema::photo_app::{User, UserGroup, Photo, Visibility};

#[derive(typed_cedar::Entity, sqlx::FromRow)]
#[cedar(schema = crate::authz::schema)]          // a Rust path to the generated module: works across crates
#[cedar(entity = User, rename_all = "camelCase")]  // the schema's marker; it owns the shape
pub struct UserRow {
    #[cedar(id)] pub id: String,
    #[cedar(parent)] #[sqlx(skip)] pub groups: Vec<Uid<UserGroup>>,
    pub department: String,
    pub job_level: i32,
    pub manager: Option<Uid<User>>,
    #[cedar(tags)] #[sqlx(json)] pub labels: BTreeMap<String, String>,
    #[cedar(skip)] pub created_at: jiff::Timestamp,
}
```

A crate-wide default removes the `schema = ...` line:

```toml
[package.metadata.typed-cedar]
schema = "crate::authz::schema"     # every Entity, Record and Action derive in this crate is checked against it
```

It applies to every target of the package: in integration tests, binaries and examples, `crate::` is rewritten to `::<lib name>::`.

What gets checked against `entity User in [UserGroup] { department: String, jobLevel: Long, manager?: User } tags String`:

| Check | Where | Example error |
|---|---|---|
| the entity type exists | macro | `` `Usr` is not an entity type of the schema; did you mean `User`? `` |
| every required attribute is present | macro | `` entity `PhotoApp::User` is missing required attribute `jobLevel: Long` `` |
| no unknown attributes | macro | `` attribute `departmnet` is not declared for entity `PhotoApp::User`; did you mean `department`? `` |
| `Option<_>` matches optional / required | macro | `` attribute `manager` is optional in the schema (`manager?: User`) `` (help: use `Option<..>`) |
| field types match | macro (obvious cases), then rustc | `` attribute `jobLevel` is declared as `Long`, but this field is a `String` ``, or `` this field has Cedar type `typed_cedar::kinds::Str`, but the schema declares `typed_cedar::kinds::Long` `` |
| entity references point at the right type | rustc | `` entity reference to `..::Photo` used where the schema expects an entity of type `..::User` `` |
| parents are within `memberOfTypes` | rustc | `` `Team` is not a parent type of `..::User` `` |
| tags type matches; no tags where none declared | macro + rustc | `` `PhotoApp::Photo` declares no tags in the schema `` |
| enum ids match (`#[derive(Entity)]` enums) | macro | `` enum id "privat" is not declared for `PhotoApp::Visibility` (schema: ["public", "private"]); did you mean "private"? `` |
| a missing attribute is intentional | opt-out | `#[cedar(partial)]`: a view that omits attributes (Cedar rejects such entities at runtime when it validates the store) |

Errors point at the offending field. See 10 for full renderings.

## Several structs, one schema type

```rust
#[derive(typed_cedar::Entity)]
#[cedar(entity = User)]                                // the crate default schema applies
pub struct UserDto { /* checked the same way */ }

#[derive(typed_cedar::Entity)]
#[cedar(entity = Photo, partial)]                      // only some attributes; the rest is left out on purpose
pub struct PhotoSummary { #[cedar(id)] pub id: String, pub owner: Uid<User> }
```

Entity paths in `entity = ...` (and in `principal` / `resource`, below) resolve by matching the end of the generated Rust path: `User`, `photo_app::User` or a full path. An ambiguous name is an error asking you to qualify it.

## Contexts and actions

Generated action structs (07) are already correct. When you write your own action types against a schema (e.g. to add derives or methods), they are checked too:

```rust
#[derive(typed_cedar::Action)]
#[cedar(id = "viewPhoto", namespace = "PhotoApp")]    // must exist in the schema (and not be a group)
#[cedar(principal = User, resource = Photo)]           // must be a subset of the schema's appliesTo
#[cedar(rename_all = "camelCase")]
pub struct ViewPhoto {
    pub authenticated: bool,                           // context attributes checked like entity attributes
    pub source_ip: std::net::IpAddr,
}
```

`namespace = ...` is needed unless the crate sets `[package.metadata.typed-cedar] namespace`.

```text
error: action `viewPhoto` does not apply to principal type `PhotoApp::Album`
       note: schema: `action viewPhoto appliesTo { principal: [User], ... }`
```

Leaving out principals or resources is fine. A subset is still sound, so you can write a narrower action type.

## Records and common types

```rust
#[derive(typed_cedar::Record, serde::Deserialize)]
#[cedar(common_type = "PhotoApp::RequestInfo", rename_all = "camelCase")]   // checked against `type RequestInfo = {...}`
pub struct RequestInfo { pub source_ip: std::net::IpAddr, pub mfa: bool }
```

A bare `common_type = "RequestInfo"` is resolved in the crate's default namespace (or `namespace = "..."`). Inline records (no `common_type`) are checked where they are used.

## Across crates

```rust
// crates/authz-schema: owns schema/photoapp.cedarschema + build.rs
#[typed_cedar::schema("photoapp")] pub mod photoapp {}

// crates/photo-service: no build.rs
#[derive(typed_cedar::Entity)]
#[cedar(schema = authz_schema::photoapp, entity = authz_schema::photoapp::photo_app::Photo)]
pub struct PhotoRow { /* checked against the shared schema */ }
```

Mechanism (design.md §5):
1. The schema module carries the schema (as JSON) in hidden `macro_rules!` callbacks, one per schema module: a crate-local `__typed_cedar_ir!` and a `#[macro_export]`ed `__typed_cedar_ir_<module>!`.
2. The derive expands to a call of that macro: `path::__typed_cedar_ir!` for `crate::` / `self::` / `super::` paths, `::authz_schema::__typed_cedar_ir_photoapp!` for another crate's. Other crates include workspace members and the package's own integration tests and binaries. Schema modules of one crate need distinct names, because the exported macros share the crate root.
3. The macro hands the schema to an internal proc macro (`typed_cedar::__private::__check`) that does the checking.

No files are read, so there are no `OUT_DIR` issues across crates, and rustc tracks everything.

## Adopting a schema in an existing codebase

1. Add build.rs + the `schema` module (07).
2. Add `#[cedar(schema = ..., entity = ...)]` to the structs you already have. The compiler lists every mismatch.
3. Fix the mismatches, or mark structs `#[cedar(partial)]` while migrating.
4. Delete hand-written `cedar_policy::Entity::new(...)` code.

Without build.rs, the same comparison runs as a test: `assert_conforms(MyActions::schema().view::<UserRow>(), &schema, Mode::Subset)` (09).
