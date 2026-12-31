# typed-cedar: design

Status: **v5, implemented.** The code below follows the implementation; snippets are abbreviated (`..` elides fields). Working, tested versions live in `tests/photoapp`, `tests/identity`, `tests/schemafirst` and `tests/client`. **Example code for every use case: [examples/](examples/README.md).**

Targets `cedar-policy` 4.15 (MSRV 1.89).

**Revision history**
- v1: first sketch.
- v2: revised after a design review and a rustc prototype of the type-level mechanics (see [Appendix A](#appendix-a-verified-mechanics)).
- v3:
  - scope is the whole plan (no phased MVP);
  - both directions are first-class;
  - decisions recorded for actions, namespaces and diagnostics;
  - hybrid schema data travels via a `macro_rules!` callback, so it works across crates.
- v4: implemented; the docs follow the real API.
- v5: separate metadata, engine conversions and schema description; support lightweight clients.

## TL;DR

| Idea | Verdict | How |
|---|---|---|
| Derive entities and actions | Yes | `#[derive(Entity)]`, `#[derive(Action)]`. The action's fields are its context. |
| Typed ids (`UserId` → `EntityUid`) | Yes | Generic `Uid<User>`, plus `#[derive(EntityId)]` newtypes. Anything that names an entity can go into a request. |
| `appliesTo` as macros | Yes | `#[cedar(principal = [User, Service], resource = Photo)]`. Wrong combinations are **compile errors**. |
| Code-first: schema from Rust | Yes | Walk from the action roots; export with `SchemaBuilder::to_cedarschema()` (or `build()` for a `SchemaFragment`). |
| Schema-first: `.cedarschema` → Rust | Yes | build.rs codegen (cynic-style). It emits *derive-annotated source*, so there is one implementation path. |
| Hybrid: own structs checked against the schema | Yes, novel | At compile time: macro checks in Cedar syntax, plus marker types + `Represents<K>` as the rustc backstop. Also at test time: `assert_conforms`. |
| Testing | Yes | Schema snapshot, structural conformance diff, value validation, typed policy scenarios. |

Three things matter more than the original list:
1. **Separate the Cedar entity type from the Rust struct.** A DB row, an API DTO and a JWT-claims struct can all be `PhotoApp::User`.
2. **An `Authorizer` facade with a mandatory schema.** Typed requests are useless if the entity store silently misses the principal or the action hierarchy. That is the #1 real-world Cedar bug, and it shows up as a silent deny.
3. **Compile-time diagnostics are the product.** Every error is spanned, with did-you-mean suggestions and `#[diagnostic::on_unimplemented]` messages. trybuild UI tests pin them down.

## Principles

1. **One runtime model.** Derives implement the traits. Codegen emits derive-annotated Rust, never hand-expanded impls. Hybrid derives implement the same traits *and* prove they match a schema.
2. **Compile errors over runtime errors.** Conversions are infallible wherever possible, with one `typed_cedar::Error` for the rest.
3. **Typed references everywhere.** Entity references, parents, principals and resources are Rust types, never strings.
4. **Stable Cedar APIs only.** Use `cedar-policy`'s public API and the documented JSON schema format. Stay away from `cedar-policy-core` internals: they are `pub` but carry no stability promise, and core is pinned with `=`.
5. **No global magic.** A schema is assembled from explicit roots. No `inventory`.

## Crate layout

```
typed-cedar          runtime: traits, Uid<E>, value types, SchemaBuilder, Authorizer, loaders, testing; re-exports macros
typed-cedar-macros   proc macros; no cedar-policy dependency (fast to build)
typed-cedar-ir       internal schema model: JSON (de)serialization, Cedar-syntax printer, structural diff, codegen names
typed-cedar-build    build.rs / xtask helper: parses .cedarschema or JSON, writes generated source
```

Users depend on `typed-cedar` only, plus `typed-cedar-build` as a build dependency for schema-first. `typed-cedar-ir` is not a public API. A proc-macro crate can't export anything but macros, hence the split, as with serde/serde_derive and clap/clap_derive. Optional parts (`engine`, `testing`, jiff, ...) are features, not crates.

The default `engine` feature adds whole traits and implementations. It never adds requirements
to a metadata trait. A client can depend on the same types with defaults disabled (see
[lightweight clients](examples/11-clients.md)). The derives and generated schema accessor
use a `macro_rules!` gate defined by `typed-cedar`: the selected target dependency controls
expansion, not features of the consuming crate or build host. The IR and Cedar can still run
on the build host without being linked for the target.

Possible later split: a small `typed-cedar-core` crate holding only the traits generated code implements. Shared entity crates would then depend on that rarely-changing crate, so a breaking change to the authorizer or the loaders wouldn't break them. Not worth it before the traits settle.

---

## 1. Runtime model

These are the traits a user sees. Internal plumbing is `#[doc(hidden)]`.

```rust
/// Type level: one Cedar entity type ("PhotoApp::User"). Implemented by a marker type, which is often
/// the entity struct itself.
pub trait EntityType: 'static {
    const TYPE_NAME: &'static str;                     // validated at macro time
}
pub trait CedarEntityType: EntityType {
    fn type_name() -> &'static cedar_policy::EntityTypeName;  // per-type LazyLock (EntityTypeName can't be const, cedar#1828)
}
pub trait DescribeEntity: EntityType {
    #[doc(hidden)] fn __describe(generator: &mut SchemaGen);
}

/// Anything that names one entity of a known type: Uid<E>, #[derive(EntityId)] newtypes, entity values, &T.
pub trait EntityRef {
    type Entity: EntityType;
}
pub trait ToUid: EntityRef<Entity: CedarEntityType> {
    fn entity_id(&self) -> cedar_policy::EntityId;
    fn uid(&self) -> cedar_policy::EntityUid;          // provided
    /// `Some` for entity values (the derive overrides it), `None` for ids. This is how `Request::new`
    /// collects the entities of full values without specialization.
    #[doc(hidden)] fn __entity(&self) -> Option<cedar_policy::Entity> { None }
}

/// Value level: a Rust value that becomes a cedar_policy::Entity.
pub trait ToEntity: ToUid {
    fn to_entity(&self) -> cedar_policy::Entity;       // infallible; see "Value mapping"
}

/// A requestable action. Not a ToUid: all actions of a namespace share the `NS::Action` type.
/// Its on_unimplemented message is "`{Self}` is not a requestable action" (e.g. for a group).
pub trait Action {
    const NAMESPACE: &'static str;
    const ID: &'static str;
}
pub trait CedarAction: Action {
    fn uid() -> &'static cedar_policy::EntityUid;
    fn to_context(&self) -> cedar_policy::Context;     // the action's fields are its context
}
pub trait DescribeAction: Action {
    #[doc(hidden)] fn __describe(generator: &mut SchemaGen);
}

/// A parent-only action (no appliesTo). It cannot be requested.
pub trait ActionGroup {
    const NAMESPACE: &'static str;
    const ID: &'static str;
}
pub trait CedarActionGroup: ActionGroup {
    fn uid() -> &'static cedar_policy::EntityUid;
}

#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a valid principal for action `{A}`",
    label = "not a valid principal for `{A}`",
    note = "add it to the action's `principal = [...]` list (or to `appliesTo` in the schema)"
)]
pub trait PrincipalOf<A: Action>: EntityType {}
pub trait ResourceOf<A: Action>: EntityType {}         // same diagnostics

/// A Rust type usable as an attribute, context or tag value. Implement it (or use `with = ...`) for your own types.
pub trait ValueType {
    /// The Cedar type, as a kind marker (kinds::Long, kinds::Set<kinds::Str>, kinds::Entity<User>, ...):
    /// drives schema generation and the hybrid `Represents<K>` checks.
    type Kind;
}
pub trait CedarValue: ValueType {
    fn to_expr(&self) -> cedar_policy::RestrictedExpression;
}

/// `P` may be a parent of `E` (`entity E in [P]`); checked for parent fields and computed parents.
pub trait ParentOf<E: EntityType>: EntityType {}
```

`Request::new` and `Authorizer::check` require `CedarAction`, whereas `SchemaBuilder::action`
requires `DescribeAction`. The latter walks referenced `DescribeEntity`, `DescribeRecord` and
`DescribeActionGroup` implementations. The schema builder checks `kinds::Kind` when it needs
to register a value type; hybrid checks compare the markers directly, even without `engine`.

### Typed ids

```rust
use typed_cedar::Uid;

let alice: Uid<User> = Uid::new("alice");                    // standard (non-enum) entity types only
let euid: cedar_policy::EntityUid = alice.clone().into();   // PhotoApp::User::"alice"
let back = Uid::<User>::try_from(&euid)?;                   // Err on a type-name mismatch

#[derive(EntityId)]
#[cedar(entity = User)]
pub struct UserId(pub uuid::Uuid);                          // inner: Display (+ FromStr for parsing back)
```

`Uid<E>` implements `Clone`/`Eq`/`Hash`/`Ord`/`Display` manually, so `E` doesn't need them. With serde it (de)serializes as the bare id string. Enum entities have no `Uid::new`: their values are the ids (`Status::Draft.cedar_id()`).

### Value mapping

| Rust | Cedar |
|---|---|
| `String`, `&str`, `Box<str>`, `Cow<str>` | `String` |
| `i64`, `i32`, `i16`, `i8`, `u32`, `u16`, `u8` | `Long` |
| `u64`, `usize`, `u128`, `i128`, `isize` | compile error: use `i64`, or a computed attribute (`#[cedar(attr(name = "...", with = ...))]`) that converts |
| `f32`, `f64` | compile error: use `typed_cedar::types::Decimal` |
| `bool` | `Bool` |
| `Option<T>`, attribute level only | optional attribute `attr?: T` |
| `Vec<T>`, `HashSet<T>`, `BTreeSet<T>`, `[T; N]` | `Set<T>` (order and duplicates are not preserved) |
| `Uid<E>`, `#[derive(EntityId)]` types | entity reference to `E` |
| `#[derive(Record)]` struct | record: inline, or `type X = {...}` with `#[cedar(common_type)]` |
| `std::net::IpAddr`, `typed_cedar::types::{IpNet, Decimal, Datetime, Duration}` | the extension types (validated on construction) |
| features `jiff` / `time` / `rust_decimal` / `ipnet` | the matching extension type |

Compile errors with a hint, instead of silent `String`:
- `HashMap<String, T>`: "use `#[cedar(tags)]` or a record";
- data-carrying enums: Cedar has no sum types;
- nested `Option`;
- `Vec<Option<T>>`;
- types without a `CedarValue` impl: rustc reports "`T` can't be used as a Cedar value", with hints.

A unit enum must say what it is:
- `#[derive(Entity)]` makes it an enum entity type;
- `#[derive(CedarValue)] #[cedar(as_string)]` makes it a `String`.

`#[derive(CedarValue)]` on an enum without `as_string` is a compile error listing both.

For foreign types (orphan rule): `#[cedar(with = path::to::module)]` on the field, serde-style. The module provides `type Kind` and `fn to_expr`.

Extension features mirror cedar-policy's (`ipaddr`, `decimal`, `datetime`, on by default).

---

## 2. Code-first derives

### Entities

```rust
use typed_cedar::{Entity, EntityId, Record, Uid};

#[derive(Entity)]                           // the struct is also the EntityType marker (the common case)
#[cedar(rename_all = "camelCase")]          // namespace from [package.metadata.typed-cedar]; or name = "PhotoApp::User"
pub struct User {
    #[cedar(id)]
    pub id: UserId,

    #[cedar(parent)]                        // any number of parent fields: Uid<_>, Option<Uid<_>>, collections
    pub groups: Vec<Uid<UserGroup>>,
    #[cedar(parent, attr)]                  // a parent that is also an attribute
    pub org: Uid<Org>,                      // => entity User in [UserGroup, Org] { org: Org, ... }

    pub department: String,
    pub job_level: i64,
    pub manager: Option<UserId>,            // manager?: User
    pub address: Address,

    #[cedar(tags)]                          // at most one; value type = tag type
    pub labels: BTreeMap<String, String>,

    #[cedar(skip)]
    pub password_hash: String,
}

#[derive(Record)]
#[cedar(common_type)]                       // => type Address = { street: String, ip?: ipaddr };
pub struct Address { pub street: String, pub ip: Option<std::net::IpAddr> }

#[derive(Entity)]
#[cedar(rename_all = "lowercase")]
pub enum Status { Draft, Published }        // entity Status enum ["draft", "published"]; no attrs, parents or tags (enforced)
```

Several Rust structs can map to one Cedar type, lifetimes included. Parents and attributes can be computed, so DB rows don't need extra fields:

```rust
#[derive(Entity, sqlx::FromRow)]
#[cedar(entity = User)]                                     // a view: produces entities of an existing type
#[cedar(parents = Self::parents)]                           // computed parents (ParentUid<User>; types from the definition)
#[cedar(attr(name = "isAdmin", with = Self::is_admin))]     // computed attribute
pub struct UserRow<'a> {
    #[cedar(id)] pub id: &'a str,
    pub department: &'a str,
}
```

If no struct owns the type (JWT principals, external ids), declare a marker:

```rust
typed_cedar::entity_type!(pub ServiceAccount = "PhotoApp::ServiceAccount");
```

`ParentOf` impls (which make `ParentUid<E>` and view parent fields type-check) follow one rule: a `#[cedar(parent)]` field typed `Uid<X>` (also inside `Option`, `Vec`, sets, arrays, `Box`) declares `X`; every other parent type is listed in `member_of = [X]`. That covers id newtypes (`#[cedar(parent)] pub teams: Vec<TeamId>` needs `member_of = [Team]`) and computed parents. A parent field whose type isn't covered is a compile error at the field: `` `Team` is not a parent type of `User` ``. (The impls can't come from `<T as ParentFieldType>::Parent`: such projections don't reliably normalize during coherence.)

### Actions: the fields are the context

```rust
#[derive(Action)]
#[cedar(id = "viewPhoto", principal = [User, ServiceAccount], resource = Photo, member_of = [ReadActions])]
#[cedar(rename_all = "camelCase")]
pub struct ViewPhoto {
    pub authenticated: bool,
    pub source_ip: std::net::IpAddr,
}

#[derive(Action)]
#[cedar(principal = User, resource = Photo)]
pub struct DeletePhoto;                     // a unit struct means an empty context

#[derive(ActionGroup)]
#[cedar(id = "readActions")]
pub struct ReadActions;                     // groups may also have member_of; groups can't be requested

// Shared context instead of fields: #[cedar(context = CommonCtx)] or a #[cedar(flatten)] field.
```

The dynamic path: a plain Rust enum over existing action types, for HTTP/gRPC middleware that maps a route to an action.

```rust
#[derive(ActionSet)]
pub enum PhotoAction {
    ViewPhoto(ViewPhoto),
    DeletePhoto(DeletePhoto),
}
// PhotoAction::schema() -> SchemaBuilder (all variants are roots), action_entities(), CEDAR_IDS,
// cedar_id(), from_id / FromStr / TryFrom<&EntityUid> for unit-context actions, from_id_and_context
// (every action must impl serde::Deserialize), and dynamic principal/resource checking.
```

### Requests and authorizing

Three layers, each built on the one below: the pieces (`uid()`, `to_context()`, `to_entity()`), a typed `Request`, and the `Authorizer`. `Request` is usable on its own with any authorizer setup.

```rust
// Same compile-time PrincipalOf/ResourceOf checks as authz.check; needs no schema or policies.
let req = typed_cedar::Request::new(&alice, ViewPhoto { authenticated: true, source_ip }, &photo);
let cedar_req: &cedar_policy::Request = req.as_ref();                    // AsRef; From<Request> for cedar_policy::Request gives .into()
let cedar_req: cedar_policy::Request = req.to_cedar_checked(&schema)?;
let (cedar_req, entities) = req.into_parts();                            // entities: the full values passed (alice, photo)
let req = typed_cedar::Request::from_dyn(&user, &photo_action, &resource_uid)?;   // ActionSet: runtime appliesTo check
```

`Request` is owned and not generic: a `cedar_policy::Request` built without a schema (so `AsRef` and `From` cost nothing), plus the collected entities, converted eagerly. So it can be stored, moved across tasks and logged, and `Authorizer` takes it as input:

```rust
let authz = typed_cedar::Authorizer::new(policies, schema)?;  // the schema is mandatory: it supplies action entities and validation

let decision = authz
    .check(&alice, ViewPhoto { authenticated: true, source_ip }, &photo) // full values are added to the store automatically
    .with_entities([&engineering, &album])                               // ancestors etc.
    .decide()?;                                                          // -> Decision + diagnostics

// Refs work too; then the caller supplies the entities: a prepared store or a loader.
// `decision.missing_entities()` reports a principal or resource that wasn't in the store.
let decision = authz.check(&alice_id, DeletePhoto, &photo_id).in_store(&store).decide()?;
let decision = authz.check(&alice_id, DeletePhoto, &photo_id).load_with(&loader)?.decide()?;

// check(p, a, r) is shorthand for authorize(Request::new(p, a, r)):
let decision = authz.authorize(req).in_store(&store).decide()?;
```

Wrong combinations do not compile. The bound sits on the action, so rustc points at the action argument (abbreviated):

```text
error[E0277]: `Photo` is not a valid principal for action `ViewPhoto`
   |     let _ = authz.check(&photo, ViewPhoto, &alice);
   |                   -----         ^^^^^^^^^ not a valid principal for `ViewPhoto`
   = note: add it to the action's `principal = [...]` list (or to `appliesTo` in the schema)
help: the trait `PrincipalOf<ViewPhoto>` is implemented for `User`
```

### Schema export

```rust
let builder = PhotoAction::schema()         // roots pull in principals, resources, contexts, attribute refs, parents, common types
    .entity::<Admin>()                      // types not reachable from any action
    .external::<Tenant>();                  // `external entity Tenant;` (RFC 116): owned by another crate's fragment
let fragment = builder.build()?;            // conflicts / RFC 70 shadowing => error naming both Rust types
println!("{}", builder.to_cedarschema()?);  // also: to_json_value(), build_schema()
```

- Doc comments become `@doc("...")` annotations.
- `to_cedarschema()` uses typed-cedar's own printer, not Cedar's: names relative to their namespace, bare primitives (`String`, `Long`, `Bool`), sorted declarations. `__cedar::` is used only when a declaration in the namespace shadows an extension type name.
- A builder with `external::<T>()` builds an incomplete schema. Link it with the owner's schema through Cedar: `cedar_policy::Schema::schema_link_complete([photos.build_schema()?, identity.build_schema()?])?` (`Schema::from_schema_fragments` doesn't link externals; it reports a duplicate entity type). To combine builders into one schema without externals, use `SchemaBuilder::merge`.

### Namespaces

- The crate-wide default comes from `[package.metadata.typed-cedar] namespace = "PhotoApp"`. The macro reads it from `CARGO_MANIFEST_DIR`.
  - It resolves the full name at macro time and bakes it in as a literal. So each crate, including a shared entities crate, uses its own default, and downstream crates see resolved names.
  - `[package.metadata]` survives `cargo publish` (checked in registry sources). `[workspace.metadata]` does not, so it is deliberately not read.
  - The macro emits an `include_bytes!` of the Cargo.toml so a change triggers a rebuild.
- `name = "Other::User"` overrides it per type.
- No namespace at all means the empty namespace, where actions are `Action::"x"`.
- Namespaces chosen at runtime (per tenant) are a **non-goal**.

---

## 3. Testing

```rust
use typed_cedar::testing::*;

#[test]
fn schema_is_up_to_date() {       // code-first: committed schema; semantic comparison; TYPED_CEDAR_UPDATE=1 rewrites
    assert_schema_file(PhotoAction::schema(), "schema/app.cedarschema");
}

#[test]
fn code_matches_shared_schema() { // schema is the source of truth (shared, AVP): no build.rs, no codegen needed
    let schema = load_schema("schema/app.cedarschema");          // LoadedSchema: derefs to cedar_policy::Schema
    assert_conforms(PhotoAction::schema(), &schema, Mode::Subset);
    // Structural diff (missing/extra attribute, type mismatch, optional mismatch, memberOf, appliesTo)
    // plus what the code declares, in Cedar syntax.
}

#[test]
fn fixtures_are_valid() {         // values: Entities::from_entities(.., Some(&schema)); prints the error source chain
    assert_valid(&schema, [alice().to_entity(), photo().to_entity()]);
}

#[test]
fn owners_can_view_private_photos() {   // CheckExt (in the glob import) adds the assertions to `Check`
    let schema = PhotoAction::schema().build_schema().unwrap();
    let authz = Authorizer::new(load_policies("policies/"), schema).unwrap();
    authz.check(&alice, ViewPhoto { .. }, &photo).assert_allowed();
    authz.check(&bob, ViewPhoto { .. }, &photo).assert_denied();
}
```

---

## 4. Schema-first codegen

```rust
// build.rs
fn main() {
    typed_cedar_build::Config::new()
        .schema("app", "schema/app.cedarschema")
        .entity_structs(false)                      // default: markers only, apps keep their own structs
        .id_type("PhotoApp::User", "crate::ids::UserId")
        .compile()                                  // $OUT_DIR/typed-cedar/app.rs + app.hybrid.json, rerun-if-changed
        .unwrap();                                  // invalid schema: "<path> is not a valid Cedar schema: ..." + Cedar's chain
    // .out_file("src/authz/generated.rs").generate() instead: checked-in, readable, rust-analyzer friendly
}
```

```rust
#[typed_cedar::schema("app")]                      // include!s the generated source (rustc tracks the file)
pub mod schema {}

// or, for the checked-in variant (exactly one schema; the file is its own module, formatted with
// rustfmt using the crate's edition and rustfmt.toml, falling back to prettyplease):
pub mod generated;
```

The output is **derive-annotated Rust** (one implementation path; readable when checked in). From the PhotoApp schema:

```rust
pub mod schema {
    pub const SCHEMA_SOURCE: &str = "...";                            // the schema in Cedar syntax
    pub fn schema() -> &'static cedar_policy::Schema;                 // parsed once
    pub mod photo_app {
        ::typed_cedar::entity_type!(pub User = "PhotoApp::User" in [UserGroup]);  // markers (entity structs opt-in)
        ::typed_cedar::entity_type!(pub Photo = "PhotoApp::Photo" in [Album]);

        #[derive(::typed_cedar::Entity, Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[cedar(name = "PhotoApp::Status", __generated)]
        pub enum Status { #[cedar(rename = "draft")] Draft, #[cedar(rename = "published")] Published }

        #[derive(::typed_cedar::Record, Clone, Debug)]
        #[cedar(common_type = "Address", namespace = "PhotoApp", __generated)]
        pub struct Address { pub ip: Option<::std::net::IpAddr>, pub street: String }

        #[derive(::typed_cedar::Action, Clone, Debug)]
        #[cedar(id = "viewPhoto", namespace = "PhotoApp", principal = [User], resource = [Photo], member_of = [ReadActions], __generated)]
        pub struct ViewPhoto { pub authenticated: bool, #[cedar(rename = "sourceIp")] pub source_ip: ::std::net::IpAddr }

        #[derive(::typed_cedar::ActionSet, Clone, Debug)]
        pub enum Actions { ViewPhoto(ViewPhoto) }                     // not `Action`: that would clash with the trait
    }
}
```

`__generated` marks derives on generated code: they skip the compile-time schema checks (the code came from the schema).

Generated names:
- fields are `snake_case`, with a per-field `#[cedar(rename = "...")]` when the Cedar name differs (and `#[serde(rename)]` when a serde derive was added);
- Rust keywords get a `_` suffix (`type_`);
- inline record attributes become structs named `<Owner><Field>` (`UserHome`);
- non-record common types become `pub type X = ...;`;
- `@doc` annotations become `///` docs.

External types (`"external": true` in the resolved JSON) become markers without data.

## 5. Hybrid: compile-time checked derives

```rust
#[derive(Entity)]
#[cedar(schema = crate::authz::schema, entity = User)]     // a Rust path to the generated module: works across crates
pub struct UserRow {                                        // (or [package.metadata.typed-cedar] schema = "crate::authz::schema")
    #[cedar(id)] pub id: UserId,
    pub job_level: String,                                  // schema says Long
}
```

**How the schema reaches the derive.**
1. The schema module carries the schema (as JSON) in hidden `macro_rules!` callbacks, one per schema module: `#[typed_cedar::schema("name")]` (or the checked-in file) emits a crate-local `__typed_cedar_ir!` (via `pub(crate) use`) and a `#[macro_export]`ed `__typed_cedar_ir_<module>!` for other crates.
2. A derive with `schema = path` expands to a call of `path::__typed_cedar_ir!` for `crate::`/`self::`/`super::` paths, and of `::<first segment>::__typed_cedar_ir_<last segment>!` otherwise. Both copies are needed: a `#[macro_export]` macro defined by a macro expansion can't be named by path in its own crate, and a non-exported one can't be re-exported. Since exported macros share the crate root, schema modules of one crate need distinct names (rustc reports a duplicate `__typed_cedar_ir_<module>` otherwise). "Other crates" includes workspace members, integration tests, examples and binaries of the same package.
3. The callback invokes the internal proc macro `typed_cedar::__private::__check` with the schema prepended to the derive input.

So no files are read: it works for a downstream crate without a build.rs (tested in `tests/schemafirst/tests/ui/pass/cross_crate.rs`), and rustc tracks everything. This is the cross-crate pattern used by `ambassador` and `macro_rules_attribute`.

Entity paths in `entity = ...`, `principal = ...` and `resource = ...` resolve by matching the end of the generated Rust path (`User`, `photo_app::User`, or a full path); ambiguous or unknown names are errors with suggestions.

The crate default `[package.metadata.typed-cedar] schema = "crate::authz::schema"` applies to every target of the package: for integration tests, binaries and examples a `crate::` prefix is rewritten to `::<lib name>::`.

Diagnostics come in three layers (recommended; see [examples/10](examples/10-diagnostics.md)):

1. **Macro, syntax only.** Mapping rules and attribute misuse.
2. **Macro, with the schema IR**, in Cedar syntax. It checks:
   - unknown attributes (did-you-mean) and missing required attributes;
   - `Option<_>` vs. required;
   - tags and enum ids (parents are checked by rustc, through `ParentOf`);
   - that actions exist and aren't groups, that their principals and resources are a subset of the schema's `appliesTo`, and their context attributes;
   - type mismatches visible in the tokens. It only reports these for unambiguous std types (strings, integers, `bool`, sets, IP addresses), so it never raises a false positive.
3. **rustc backstop.** The macro emits a call-form assertion that rustc proves through `Represents<K>`, with the span on the user's field type. This covers aliases, generics, custom `CedarValue` types and entity references. rustc output (abbreviated):

```text
error[E0277]: this field has Cedar type `typed_cedar::kinds::Str`, but the schema declares `typed_cedar::kinds::Bool`
   |     private: Flag,
   |              ^^^^ does not match the schema
   = note: required for `String` to implement `typed_cedar::hybrid::Represents<typed_cedar::kinds::Bool>`

error[E0277]: entity reference to `schema::photo_app::Album` used where the schema expects an entity of type `schema::photo_app::User`
   |     owner: Uid<Album>,
   |            ^^^^^^^^^^ wrong entity type
```

## 6. Scope

**v1 is the complete plan**: everything in sections 1–5 and in [examples/](examples/README.md). Specifically:

- **Code-first:**
  - runtime traits, `Uid`, value mapping, extension types and their ecosystem features;
  - `#[derive(Entity, EntityId, Record, CedarValue, Action, ActionGroup, ActionSet)]`, `entity_type!`;
  - definitions and views, computed attributes and parents, `with = ...`;
  - `SchemaBuilder` (roots, `external`, `view`, `merge`, export in Cedar syntax and JSON);
  - namespaces from Cargo metadata.
- **Runtime:**
  - typed `Request` (`new`, `from_dyn`, `AsRef` / `From` for `cedar_policy::Request`, `to_cedar_checked`, `into_parts`), usable without the authorizer;
  - `Authorizer` (`check`, `check_dyn`, `check_with_context`, `authorize(Request)`, entity stores, `Decision`);
  - `EntityLoader` / `Loader` / `AsyncLoader`;
- **Schema-first:**
  - `typed-cedar-build` (`compile`, `out_file` + `generate` / `check`, `entity_structs`, `id_type`, `derive` / `derive_for`, `module_name`);
  - `#[typed_cedar::schema]`, `SerdeContext`.
- **Hybrid:** checked derives for entities (definitions, views, enums), records and actions, with the three diagnostic layers.
- **Testing:**
  - `load_schema`, `load_policies`;
  - `assert_schema_file`, `assert_conforms` / `conforms` / `assert_conforms_to`, `assert_valid`;
  - scenarios (`CheckExt`: `assert_allowed` / `assert_denied` / `assert_denied_by`; `scenarios(..)` tables);
  - trybuild UI tests for the diagnostics.

Implementation order (followed):
1. runtime + derives;
2. `SchemaBuilder` + testing;
3. `Authorizer` + loaders;
4. IR + codegen;
5. hybrid checks.

**Not in v1:**

| Item | Decision |
|---|---|
| `FromEntity` / round-trips | Later (doubles the test surface) |
| `euid!(PhotoApp::User::"alice")`, macro-checked | Later |
| Typed template linking, build-time policy validation, AVP `EntitiesDefinition` adapter | Later / separate feature |
| TPE list queries (`authz.query::<ViewPhoto>(&alice)`) | Reserve the API shape only |
| Loading driven by `entity-manifest` slicing | Later (experimental in Cedar) |
| `actions!` DSL, `#[derive(Actions)]` hodei-style, `inventory`, `include_schema!` (parser in the macro), proptest | Cut |
| Honoring `#[serde(...)]` attributes | Cut; maybe an opt-in `#[cedar(serde_names)]` for rename/skip only |
| Namespaces chosen at runtime (multi-tenant) | Non-goal |

## Implementation notes

- **Schema IR (`typed-cedar-ir`).** The build crate validates with `Schema::from_cedarschema_str` (or `from_json_value`), then reads `schema_str_to_json_with_resolved_types` into our own serde IR. Known quirks:
  - primitives, extension types and common types all arrive as `{"type": name}`, sometimes with a `__cedar::` prefix;
  - external types arrive as attribute-less standard types with `"external": true`.
- **Entity validation errors.** The detail lives in `source()` of `EntitiesError::InvalidEntity`. Test helpers print the whole chain.
- **Extension constructors.** `RestrictedExpression::new_ip` and friends don't validate. Our value types do, so `to_entity` can stay infallible.
- **File tracking.** `include!` for generated code, `include_str!` for the `.hybrid.json` the schema attribute reads, and `include_bytes!` of the Cargo.toml the derives read. `proc_macro::tracked::path` is still unstable.

- **Definitions vs. views.** Each entity type has one definition that owns its schema shape: a `#[derive(Entity)]` struct without `entity =`, an `entity_type!`, or the schema. Views (`entity = X`) produce entities of type `X`.
  - Views are compile-checked in hybrid mode; their parent fields are always checked against the definition's parent types (`ParentOf`).
  - Otherwise they are checked in tests: views aren't reachable from roots, so they are listed with `.view::<T>()`.
- **Cross-crate impls.** `impl PrincipalOf<LocalAction> for dep::User` passes the orphan rule, because the local type parameter comes first (used by `tests/photoapp` with `identity::User`).

## Decisions

1. **Scope:** the whole plan is v1 (section 6).
2. **Directions:** schema-first (adopting an existing schema) and code-first (generating it) are both first-class, and they share one runtime.
3. **Actions:** one struct per action; its fields are the context. A unit struct means no context; `context = T` (a common type) is for shared contexts; `#[cedar(flatten)]` combines them. `#[derive(ActionSet)]` enums wrap action structs for dynamic dispatch. Groups are `#[derive(ActionGroup)]` and cannot be requested.
4. **Namespaces:** `[package.metadata.typed-cedar]` at the package level, resolved per crate at macro time. This works for shared and dependency crates, published or not.
5. **Diagnostics:** three layers (syntax, schema in Cedar syntax, rustc `Represents<K>` backstop). Const-eval assertions are not used.
6. **Entity references** in attributes and parents must be typed (`Uid<E>`, `EntityId` newtypes, enum entities). `#[cedar(id)]` accepts any `Display` type.

---

## Appendix A: verified mechanics

Results of the pre-implementation prototype (hand-written expansions, no macros), built with rustc 1.100.1 and cedar-policy 4.15. The implementation follows them, except where noted below the table.

| Mechanism | Result |
|---|---|
| `PrincipalOf<A>` / `ResourceOf<A>` + `on_unimplemented`; `{A}` renders | PASS: one error per bad argument; rustc lists the valid types |
| `Uid<E>`; `From<Uid<E>> for EntityUid` (orphan OK); per-type `LazyLock<EntityTypeName>` | PASS (a single static per type, checked by pointer equality) |
| Hybrid via marker types + `Represents<K>` + `SameMarker<M>` (for the entity message) | PASS: precise field-type spans; nested types report the leaf type |
| Hybrid via const `Shape` trees + `assert!` | PASS: Cedar-syntax messages, but a later pass, and only the first token is spanned |
| `Option` as optional attribute without `impl CedarValue for Option<T>` | PASS: a field-level `AttrValue` trait with two blanket impls |
| Set-like blankets (`Vec`, `HashSet`, `BTreeSet`, `[T; N]`, `Box<[T]>`) + entity blanket | PASS: no overlap |
| `impl Represents<EntityOf<Local>> for rt::Uid<Local>` in the user crate | E0117 as expected → blanket impl in the runtime via `SchemaEntity` |
| "a non-`Option` also satisfies an optional attribute" blanket | E0119: conflicts with the `Option` impl; handle at the name level instead |
| `impl PrincipalOf<app::Action> for common::User` in the app crate (a shared entities crate) | PASS: compiles and builds a real `Request` |

Lesson: `&str` const generics aren't stable, so the v1 notation `EntityOf<"PhotoApp::User">` was impossible. Marker types replace it.

Implementation notes: the hybrid bounds go through helper traits on the field's *kind* (`KindEq<K>`, `EntityKindOf<E>` / `SameEntity<E>`) rather than associated-type equality, so rustc shows the custom messages. The `check` bounds sit on the action (`A: AcceptsPrincipal<P::Entity>`), so rustc resolves the action first and the error spans the action argument.
