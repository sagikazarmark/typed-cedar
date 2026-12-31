# typed-cedar

[![GitHub Workflow Status](https://img.shields.io/github/actions/workflow/status/sagikazarmark/typed-cedar/ci.yaml?style=flat-square)](https://github.com/sagikazarmark/typed-cedar/actions/workflows/ci.yaml)
[![OpenSSF Scorecard](https://api.securityscorecards.dev/projects/github.com/sagikazarmark/typed-cedar/badge?style=flat-square)](https://securityscorecards.dev/viewer/?uri=github.com/sagikazarmark/typed-cedar)
[![crates.io](https://img.shields.io/crates/v/typed-cedar?style=flat-square)](https://crates.io/crates/typed-cedar)
[![docs.rs](https://img.shields.io/docsrs/typed-cedar?style=flat-square)](https://docs.rs/typed-cedar)

**Typed [Cedar](https://www.cedarpolicy.com) entities, actions, requests and schemas for Rust.**

> [!WARNING]
> This project is in early development and its API may change without notice.

Cedar's Rust API is stringly typed: entity uids are parsed from strings, contexts are JSON, and
a principal an action doesn't apply to is only caught at runtime, if at all. typed-cedar maps
Rust types onto Cedar declarations, so those mistakes become compile errors.

## Features

- 🦀 **Derives** for entities, actions, action groups, records and values: `#[derive(Entity, Action, Record, CedarValue)]`
- 🛡️ **Compile-time checks**: a wrong principal, resource, context or entity reference doesn't compile
- 📜 **Code-first**: generate the Cedar schema from your Rust types, and keep a committed `.cedarschema` in sync with a snapshot test
- 🏗️ **Schema-first**: generate Rust from an existing `.cedarschema` or JSON schema (e.g. from Amazon Verified Permissions), in `build.rs` or as a checked-in file
- 🔗 **Hybrid**: keep your own structs (database rows, DTOs, token claims) and have them checked against a schema at compile time
- 💬 **Errors in Cedar terms**: ``attribute `jobLevel` is declared as `Long`, but this field is a `String` ``, with did-you-mean suggestions
- 🆔 **Typed uids**: `Uid<User>`, id newtypes and enumerated entity types as Rust enums
- 🪶 **Lightweight clients**: share typed IDs, actions and compile-time checks with a WASM client without linking `cedar-policy`
- 🪞 **Several structs per entity type**: views with computed attributes and parents
- 📦 **Entity loaders**, sync and async, that fetch the principal, the resource and their ancestors
- 🧩 **Extension types**: `ipaddr`, `decimal`, `datetime` and `duration`, with optional `jiff`, `time`, `rust_decimal`, `ipnet` and `uuid` support
- 🧪 **Testing helpers**: schema snapshots, conformance to a schema you don't own, and policy scenarios

## Quickstart

```shell
cargo add typed-cedar
```

Describe entities and actions with derives, and authorize with a schema generated from them:

```rust
use typed_cedar::{Action, Authorizer, Entity, Uid};

#[derive(Entity)]
#[cedar(rename_all = "camelCase")]
pub struct User {
    #[cedar(id)]
    pub id: String,
    pub job_level: i64,
}

#[derive(Entity)]
pub struct Photo {
    #[cedar(id)]
    pub id: String,
    pub owner: Uid<User>,
}

#[derive(Action)]
#[cedar(id = "viewPhoto", principal = User, resource = Photo)]
pub struct ViewPhoto {
    pub authenticated: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let schema = typed_cedar::SchemaBuilder::new().action::<ViewPhoto>().build_schema()?;
    let policies = r#"
        permit (principal, action == Action::"viewPhoto", resource)
        when { resource.owner == principal && context.authenticated };
    "#;
    // Policies are validated against the schema.
    let authz = Authorizer::new(policies.parse()?, schema)?;

    let alice = User { id: "alice".into(), job_level: 3 };
    let photo = Photo { id: "vacation.jpg".into(), owner: Uid::new("alice") };
    let decision = authz.check(&alice, ViewPhoto { authenticated: true }, &photo).decide()?;
    assert!(decision.is_allowed());

    // authz.check(&photo, ViewPhoto { authenticated: true }, &alice);
    // error[E0277]: `Photo` is not a valid principal for action `ViewPhoto`
    Ok(())
}
```

### Starting from a schema

```shell
cargo add typed-cedar
cargo add --build typed-cedar-build
```

```rust
// build.rs
fn main() {
    typed_cedar_build::Config::new()
        .schema("photoapp", "schema/photoapp.cedarschema")
        .compile()
        .unwrap();
}
```

```rust
// src/authz.rs
#[typed_cedar::schema("photoapp")]
pub mod schema {}

// Your own struct, checked against the schema at compile time.
#[derive(typed_cedar::Entity)]
#[cedar(schema = crate::authz::schema, entity = User, rename_all = "camelCase")]
pub struct UserRow {
    #[cedar(id)]
    pub id: String,
    pub job_level: String,
}
```

```text
error: attribute `jobLevel` is declared as `Long`, but this field is a `String`
       note: in the schema: `jobLevel: Long`
  |
  |     pub job_level: String,
  |                    ^^^^^^
```

### Sharing types with a client

The default `engine` feature provides Cedar conversions, schema generation and authorization.
Set `default-features = false` in both the client and the shared types crate to use the same
derives without the engine. A client can check the action/resource pairing without constructing
the action's trusted context:

```rust
use typed_cedar::{Action, ResourceOf, Uid};

fn check_target<A: Action, R: ResourceOf<A>>(
    resource: &Uid<R>,
) -> (&'static str, &'static str, &'static str, &str) {
    (A::NAMESPACE, A::ID, R::TYPE_NAME, resource.id())
}
```

See [Lightweight clients](https://github.com/sagikazarmark/typed-cedar/blob/main/docs/examples/11-clients.md)
for Cargo setup, feature unification and migration from 0.1.0.

## Documentation

Guides by use case, each with examples:

1. 🦀 [Entities](https://github.com/sagikazarmark/typed-cedar/blob/main/docs/examples/01-entities.md): attributes, records and common types, enum entities, tags, extension types
2. 🆔 [Ids and references](https://github.com/sagikazarmark/typed-cedar/blob/main/docs/examples/02-ids-and-references.md): `Uid<E>`, id newtypes, entity references, parents
3. 🪞 [Several structs per entity type](https://github.com/sagikazarmark/typed-cedar/blob/main/docs/examples/03-representations.md): database rows, DTOs, borrowed fields, computed attributes
4. 🎬 [Actions](https://github.com/sagikazarmark/typed-cedar/blob/main/docs/examples/04-actions.md): action structs, contexts, action groups, action sets, dynamic dispatch
5. 📦 [Requests and authorization](https://github.com/sagikazarmark/typed-cedar/blob/main/docs/examples/05-authorization.md): `Request`, `Authorizer`, entity stores, sync and async loaders
6. 📜 [Code-first schema](https://github.com/sagikazarmark/typed-cedar/blob/main/docs/examples/06-code-first-schema.md): `SchemaBuilder`, export, namespaces, shared entity crates
7. 🏗️ [Schema-first](https://github.com/sagikazarmark/typed-cedar/blob/main/docs/examples/07-schema-first.md): `build.rs`, the generated code, custom ids, checked-in code, AVP
8. 🔗 [Hybrid](https://github.com/sagikazarmark/typed-cedar/blob/main/docs/examples/08-hybrid.md): your own structs checked against a schema at compile time
9. 🧪 [Testing](https://github.com/sagikazarmark/typed-cedar/blob/main/docs/examples/09-testing.md): schema snapshots, conformance, fixtures, policy scenarios
10. 💬 [Diagnostics](https://github.com/sagikazarmark/typed-cedar/blob/main/docs/examples/10-diagnostics.md): the compile errors you'll see, and what they mean
11. 🪶 [Lightweight clients](https://github.com/sagikazarmark/typed-cedar/blob/main/docs/examples/11-clients.md): sharing types between a client and a server

The [design document](https://github.com/sagikazarmark/typed-cedar/blob/main/docs/design.md) covers how Rust maps onto Cedar and how the compile-time checks work.
API reference: [docs.rs/typed-cedar](https://docs.rs/typed-cedar) and [docs.rs/typed-cedar-build](https://docs.rs/typed-cedar-build).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](https://github.com/sagikazarmark/typed-cedar/blob/main/LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](https://github.com/sagikazarmark/typed-cedar/blob/main/LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
