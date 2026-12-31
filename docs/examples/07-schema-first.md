# 7. Schema-first: adopting an existing schema

You already have `schema/photoapp.cedarschema`, shared with other services or stored in AVP. Rust is generated from it.

## Setup

```toml
# Cargo.toml
[dependencies]
typed-cedar = "0.1"

[build-dependencies]
typed-cedar-build = "0.1"
```

```rust
// build.rs
fn main() {
    typed_cedar_build::Config::new()
        .schema("photoapp", "schema/photoapp.cedarschema")   // a name -> a file (.cedarschema or .json)
        .compile()                                           // writes $OUT_DIR/typed-cedar/photoapp.rs and photoapp.hybrid.json
        .unwrap();                                           // + cargo:rerun-if-changed
}
```

A schema error fails the build with `schema/photoapp.cedarschema is not a valid Cedar schema:` followed by Cedar's message chain.

```rust
// src/authz.rs
#[typed_cedar::schema("photoapp")]      // include!s the generated source, plus the compile-time check callbacks (08)
pub mod schema {}
```

## The schema...

```cedar
namespace PhotoApp {
  type RequestInfo = { sourceIp: ipaddr, mfa: Bool };

  entity UserGroup;
  entity User in [UserGroup] { department: String, jobLevel: Long, manager?: User } tags String;
  entity Album in [Album];
  entity Photo in [Album] { owner: User, private: Bool };
  entity Visibility enum ["public", "private"];
  external entity Tenant;

  action readOnly;
  action viewPhoto in [readOnly] appliesTo {
    principal: [User],
    resource: [Photo],
    context: { authenticated: Bool, sourceIp: ipaddr },
  };
  action editPhoto appliesTo { principal: [User], resource: [Photo], context: RequestInfo };
}
```

## ...becomes ordinary derive-annotated Rust

This is what `cargo expand` or a checked-in output (below) shows (abbreviated; `tests/schemafirst/src/structs.rs` is a real one):

```rust
pub mod schema {
    /// The Cedar schema this module was generated from.
    pub const SCHEMA_SOURCE: &str = "...";
    /// The schema, parsed once.
    pub fn schema() -> &'static cedar_policy::Schema { /* LazyLock */ }

    pub mod photo_app {
        #[derive(::typed_cedar::Record, Clone, Debug)]
        #[cedar(common_type = "RequestInfo", namespace = "PhotoApp", __generated)]
        pub struct RequestInfo {
            pub mfa: bool,
            #[cedar(rename = "sourceIp")]
            pub source_ip: ::std::net::IpAddr,
        }

        // Entity types: markers by default (your own structs map onto them, see 08)
        ::typed_cedar::entity_type!(pub Album = "PhotoApp::Album" in [Album]);
        ::typed_cedar::entity_type!(pub Photo = "PhotoApp::Photo" in [Album]);
        ::typed_cedar::entity_type!(pub external Tenant = "PhotoApp::Tenant");
        ::typed_cedar::entity_type!(pub User = "PhotoApp::User" in [UserGroup]);
        ::typed_cedar::entity_type!(pub UserGroup = "PhotoApp::UserGroup");

        #[derive(::typed_cedar::Entity, Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[cedar(name = "PhotoApp::Visibility", __generated)]
        pub enum Visibility {
            #[cedar(rename = "public")]
            Public,
            #[cedar(rename = "private")]
            Private,
        }

        #[derive(::typed_cedar::Action, Clone, Debug)]
        #[cedar(id = "editPhoto", namespace = "PhotoApp", principal = [User], resource = [Photo], context = RequestInfo, __generated)]
        pub struct EditPhoto(pub RequestInfo);

        #[derive(::typed_cedar::ActionGroup, Clone, Copy, Debug, Default)]
        #[cedar(id = "readOnly", namespace = "PhotoApp", __generated)]
        pub struct ReadOnly;

        #[derive(::typed_cedar::Action, Clone, Debug)]
        #[cedar(id = "viewPhoto", namespace = "PhotoApp", principal = [User], resource = [Photo], member_of = [ReadOnly], __generated)]
        pub struct ViewPhoto {
            pub authenticated: bool,
            #[cedar(rename = "sourceIp")]
            pub source_ip: ::std::net::IpAddr,
        }

        /// Every action of namespace `PhotoApp` with an `appliesTo`.
        #[derive(::typed_cedar::ActionSet, Clone, Debug)]
        pub enum Actions { EditPhoto(EditPhoto), ViewPhoto(ViewPhoto) }   // not `Action`: that would clash with the trait
    }

    // + hidden `macro_rules!` callbacks carrying the schema for compile-time checks (08)
}
```

Declarations are sorted by name. `__generated` tells the derives the code came from the schema, so they skip the compile-time schema checks (08).

Using it, with typed ids alone and no structs yet:

```rust
use authz::schema::{self, photo_app::*};
use typed_cedar::{Authorizer, Uid};

let authz = Authorizer::new(policies, schema::schema().clone())?;
let alice: Uid<User> = Uid::new("alice");
let photo: Uid<Photo> = Uid::new("vacation.jpg");

authz.check(&alice, ViewPhoto { authenticated: true, source_ip }, &photo)
    .load_with(&loader)?
    .decide()?;

authz.check(&photo, ViewPhoto { .. }, &alice);   // compile error: `Photo` is not a valid principal for action `ViewPhoto`
```

Entity data comes from your own structs mapped onto the markers. They are checked at compile time (see 08).

## Options

```rust
typed_cedar_build::Config::new()
    .schema("photoapp", "schema/photoapp.cedarschema")
    .entity_structs(true)                                  // also generate data structs for entity types (below)
    .id_type("PhotoApp::User", "crate::ids::UserId")       // use your id newtype wherever User is referenced
    .derive(["PartialEq"])                                 // extra derives on every generated struct and enum
    .derive_for("PhotoApp::RequestInfo", ["serde::Deserialize"])   // on one declaration (entity, common type or action)
    .module_name("PhotoApp", "photos")                     // namespace -> module name (default: snake_case segments)
    .compile()?;
```

With a serde derive (via `derive` or `derive_for`), renamed fields also get `#[serde(rename = "...")]`.

With `.entity_structs(true)`, entity types with attributes or tags become structs instead of markers:

```rust
#[derive(::typed_cedar::Entity, Clone, Debug)]
#[cedar(name = "PhotoApp::User", member_of = [UserGroup], __generated)]
pub struct User {
    #[cedar(id)]
    pub id: crate::ids::UserId,                              // the id_type mapping, otherwise String
    #[cedar(parent)]
    pub parents: ::std::vec::Vec<::typed_cedar::Uid<UserGroup>>,  // several parent types: one `parents_<type>` field each
    pub department: ::std::string::String,
    #[cedar(rename = "jobLevel")]
    pub job_level: i64,
    pub manager: ::core::option::Option<crate::ids::UserId>,  // entity references: Uid<X>, or the id_type
    #[cedar(tags)]
    pub tags: ::std::collections::BTreeMap<::std::string::String, ::std::string::String>,
}
```

Generated names and types:
- fields are `snake_case`, with a per-field `#[cedar(rename = "cedarName")]` when the Cedar name differs;
- Rust keywords get a `_` suffix (`type` becomes `pub type_: ...` with `#[cedar(rename = "type")]`);
- inline record attributes become generated structs named `<Owner><Field>` (`home?: { city: String }` on `User` becomes `UserHome`);
- `Set<T>` becomes `Vec<T>`, `ipaddr` `std::net::IpAddr`, `decimal` / `datetime` / `duration` `typed_cedar::types::{Decimal, Datetime, Duration}`;
- common types that aren't records become `pub type X = ...;`;
- `@doc("...")` annotations become `///` docs.

## Checked-in code instead of `OUT_DIR`

The generated code is readable and rust-analyzer friendly, and no build.rs runs for consumers. You can also use it as a one-time scaffold that you then own and edit (keep it honest with 08 or 09).

```rust
// xtask/src/main.rs  (or a test, or build.rs)
typed_cedar_build::Config::new()
    .schema("photoapp", "schema/photoapp.cedarschema")    // out_file takes exactly one schema
    .out_file("src/authz/generated.rs")
    .generate()?;
```

The file is a module of its own: it contains `schema()`, `SCHEMA_SOURCE`, the namespace modules and the compile-time check callbacks. It is formatted with `rustfmt` (or `$RUSTFMT`), using the crate's edition and `rustfmt.toml`, so `cargo fmt --check` accepts it. If rustfmt isn't installed, it falls back to prettyplease and the module needs `#[rustfmt::skip]`. `check()` compares code, not formatting, so a file generated with rustfmt passes on a machine without it (and after `cargo fmt` with any config).

```rust
// src/authz.rs
pub mod generated;                     // `mod <file stem>;`; derives point at it with `schema = crate::authz::generated`
```

```rust
#[test]
fn generated_code_is_up_to_date() {          // CI guard for the checked-in variant
    typed_cedar_build::Config::new()
        .schema("photoapp", "schema/photoapp.cedarschema")
        .out_file("src/authz/generated.rs")
        .check()                             // Err if the file is missing or its code is stale (formatting and comments are ignored); TYPED_CEDAR_UPDATE=1 rewrites
        .unwrap();
}
```

A stale file reports where it diverges:

```text
src/authz/generated.rs is out of date with its schema (first difference at line 42:
  file:
    pub department: ::std::string::String,
  generated:
    pub dept: ::std::string::String,
    ...); run with TYPED_CEDAR_UPDATE=1 to regenerate it
```

## `SerdeContext`: any `Serialize` type as a context

With a schema, Cedar parses JSON contexts using the declared types: plain strings for `ipaddr`, `{type, id}` objects for entities. So any serde type works as an action's context, without a context derive:

```rust
use typed_cedar::{CedarAction, SerdeContext};

#[derive(serde::Serialize)]
struct ViewCtx { authenticated: bool, #[serde(rename = "sourceIp")] source_ip: String }

let decision = authz
    .check_with_context(&alice, schema::photo_app::ViewPhoto::uid(), SerdeContext(ViewCtx { .. }), &photo)
    .decide()?;   // the context is validated against the schema at runtime instead of compile time
```

## Schema stored in AVP or a database

```rust
// build.rs: from JSON (e.g. exported from AVP with `aws verifiedpermissions get-schema`)
typed_cedar_build::Config::new().schema("photoapp", "schema/photoapp.json").compile()?;

// runtime: generated code embeds the build-time schema; to use a fetched schema instead
let live: String = fetch_schema_from_avp().await?;                     // JSON or Cedar syntax
typed_cedar::testing::assert_conforms_to(schema::photo_app::Actions::schema(), live.as_str())?;   // feature "testing"
let authz = Authorizer::new(policies, cedar_policy::Schema::from_json_str(&live)?)?;
```

`assert_conforms_to` is a startup guard: it returns the differences (as a `ConformanceError`) if the generated code no longer matches the live schema. It compares what the code declares (a `SchemaBuilder`, here the generated action set) with schema text, a `serde_json::Value`, a `SchemaFragment` or a `LoadedSchema`; it doesn't take a `cedar_policy::Schema`.

## Multiple schemas and crates

```rust
// build.rs
typed_cedar_build::Config::new()
    .schema("photoapp", "schema/photoapp.cedarschema")
    .schema("billing", "schema/billing.cedarschema")
    .compile()?;

// src/lib.rs
#[typed_cedar::schema("photoapp")] pub mod photo_schema {}
#[typed_cedar::schema("billing")]  pub mod billing_schema {}
```

The generated module is public, so a shared `authz-schema` crate can own the build.rs, and services depend on it like any other crate. Downstream crates need no build script.
