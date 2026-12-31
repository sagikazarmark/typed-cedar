# typed-cedar: examples by use case

User code for every use case ([design.md](../design.md)). Snippets are abbreviated (`..` elides fields, helpers like `alice()` are assumed). Working, tested versions live in `tests/photoapp` and `tests/identity` (code-first) and `tests/schemafirst` (schema-first and hybrid).

Every example uses one domain: the PhotoApp from the Cedar documentation.

## Pick a direction

| You have... | Source of truth | Read |
|---|---|---|
| no schema yet, Rust types | Rust code; the schema is generated and committed | [01](01-entities.md) – [05](05-authorization.md), [06](06-code-first-schema.md) |
| an existing `.cedarschema` (shared, AVP, other services) | the schema; Rust is generated and/or checked against it | [07](07-schema-first.md), [08](08-hybrid.md) |
| an existing schema *and* your own domain structs | the schema; your structs are checked at compile time | [08](08-hybrid.md) |
| either, and want CI to catch drift | both | [09](09-testing.md) |

Both directions use the same derives and runtime. Generated code is ordinary `#[derive(...)]` source, so everything in 01–05 applies to schema-first projects too.

## Contents

1. [Entities](01-entities.md): attributes, records and common types, enum entities, tags, extension types, value mapping
2. [Ids and references](02-ids-and-references.md): `Uid<E>`, id newtypes, entity references, parents
3. [Several structs per entity type](03-representations.md): DB rows, DTOs, lifetimes, computed attributes, principals without a struct, custom value types
4. [Actions](04-actions.md): action structs, context, groups, `ActionSet`, dynamic dispatch
5. [Requests and authorization](05-authorization.md): typed `Request` (usable on its own), `Authorizer`, entity stores, `EntityLoader` (sync and async)
6. [Code-first schema](06-code-first-schema.md): `SchemaBuilder`, export, namespaces, a shared entities crate
7. [Schema-first](07-schema-first.md): build.rs, the generated module, custom ids, checked-in codegen, `SerdeContext`
8. [Hybrid](08-hybrid.md): your own structs checked against the schema at compile time
9. [Testing](09-testing.md): schema snapshots, conformance, fixtures, policy scenarios
10. [Diagnostics](10-diagnostics.md): the compile errors users will see
11. [Lightweight clients](11-clients.md): share types with a client without linking Cedar
