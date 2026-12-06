# 9. Testing

```toml
[dev-dependencies]
typed-cedar = { version = "0.1", features = ["testing"] }
```

Everything below lives in `typed_cedar::testing`.

## Code-first: the committed schema stays in sync

```rust
use typed_cedar::testing::assert_schema_file;

#[test]
fn schema_is_up_to_date() {
    assert_schema_file(PhotoAction::schema(), "schema/photoapp.cedarschema");
    assert_schema_file(PhotoAction::schema(), "schema/photoapp.cedarschema.json");   // `.json`: Cedar's JSON format
}
```

The first argument is what the code declares: a `SchemaBuilder` (06). The comparison is **semantic**: both sides are parsed and normalized, so formatting, ordering and comments in the file don't matter. `TYPED_CEDAR_UPDATE=1 cargo test` writes the file (also when it doesn't exist yet). On a mismatch you get a structural diff and, below it, the regenerated text:

```text
schema/photoapp.cedarschema is out of date with the Rust types:
  entity PhotoApp::Photo (photos::Photo): attribute `visibility` is not in the schema
  entity PhotoApp::User (users::User): attribute `jobLevel`: schema String, code Long
  action PhotoApp::Action::"legacyExport": in the schema, not in the code
run `TYPED_CEDAR_UPDATE=1 cargo test` to rewrite the file. The Rust types declare:
namespace PhotoApp {
  ...
```

Here "schema" is the file. With insta instead: `insta::assert_snapshot!(PhotoAction::schema().to_cedarschema()?)`.

## Code against a schema you don't own

No build.rs or codegen needed. This covers teams whose schema lives elsewhere (AVP, a platform repo).

```rust
use typed_cedar::testing::{assert_conforms, load_schema, Mode};

#[test]
fn code_conforms_to_platform_schema() {
    let schema = load_schema("../platform/schema.cedarschema");   // or .json; derefs to cedar_policy::Schema
    assert_conforms(PhotoAction::schema(), &schema, Mode::Subset);
}
```

The schema side can be a `&LoadedSchema`, schema text (`&str`, Cedar syntax or JSON), a `&serde_json::Value`, a `SchemaFragment`, or another `&SchemaBuilder`. A `cedar_policy::Schema` can't be compared; load the file instead. `conforms(&code, schema, mode)` returns `Result<(), ConformanceError>` instead of panicking.

Modes:
- `Mode::Exact`: the code declares exactly the schema.
- `Mode::Subset`: everything the code declares exists in the schema and is compatible. The schema may have more.

```text
Rust types do not conform to the schema:
  entity PhotoApp::User (users::User)
    attribute `jobLevel`: schema Long, code String
    attribute `manager`: optional in the schema, required in the code
  action PhotoApp::Action::"viewPhoto" (actions::ViewPhoto)
    principal `Admin` is not in the schema's appliesTo [User]
what the code declares:
  namespace PhotoApp {
    ...
```

Views (03) are not reachable from the roots, because actions name the entity *type*, not your row struct. List them explicitly so they are compared too:

```rust
assert_conforms(PhotoAction::schema().view::<UserRow>().view::<UserDto>(), &schema, Mode::Subset);
```

(In hybrid mode (08), views are checked at compile time instead.)

## Values: fixtures and real data validate

```rust
use typed_cedar::{ToEntity, testing::assert_valid};

#[test]
fn fixtures_are_valid() {
    let schema = PhotoAction::schema().build_schema().unwrap();
    assert_valid(&schema, [alice().to_entity(), bob().to_entity(), vacation_photo().to_entity()]);
}
```

The schema comes first; the entities are `cedar_policy::Entity`s or references to `ToEntity` values of one type (`[&alice, &bob]`).

```text
entities do not conform to the schema:
entity does not conform to the schema
  caused by: ...
```

The full Cedar error source chain is shown. Cedar's top-level message alone is just "entity does not conform to the schema".

## Policy scenarios

Unit tests for policies, typed end to end. `CheckExt` adds the assertions to a `Check`:

```rust
use typed_cedar::{Authorizer, testing::{CheckExt, load_policies, scenarios}};

fn authz() -> Authorizer {
    // Policy ids come from `@id("...")` annotations, or `<file stem>-<index>`.
    let schema = PhotoAction::schema().build_schema().unwrap();
    Authorizer::new(load_policies("policies/"), schema).unwrap()   // validates every policy against the schema
}

#[test]
fn owners_can_view_their_private_photos() {
    let alice = user("alice");
    let photo = Photo { owner: alice.id.clone(), private: true, ..photo("p1") };

    authz().check(&alice, ViewPhoto { authenticated: true, source_ip: ip("10.0.0.1") }, &photo)
        .assert_allowed();                                     // panics with the request, forbids and errors
}

#[test]
fn others_cannot_view_private_photos() {
    authz().check(&user("bob"), ViewPhoto { authenticated: true, source_ip: ip("10.0.0.1") }, &private_photo())
        .assert_denied();
}

#[test]
fn deny_is_not_caused_by_errors() {
    authz().check(&user("bob"), DeletePhoto, &private_photo())
        .assert_denied_by("block-private");                    // a specific policy id; fails on evaluation errors
}
```

`load_policies` takes a `.cedar` file or a directory (every `.cedar` file, sorted by name). The assertions also report a principal or resource missing from the entity store.

A table-driven form:

```rust
#[test]
fn photo_access_matrix() {
    let (alice, bob, photo) = (user("alice"), user("bob"), owned_by("alice"));
    scenarios(&authz())
        .allow(&alice, view(), &photo)
        .allow(&alice, DeletePhoto, &photo)
        .deny(&bob, DeletePhoto, &photo)
        .run();                                                // reports all failures at once
}
```

## Schema-first: the generated code is current

For checked-in codegen (07):

```rust
#[test]
fn generated_code_is_up_to_date() {
    typed_cedar_build::Config::new()                           // typed-cedar-build as a dev-dependency
        .schema("photoapp", "schema/photoapp.cedarschema")
        .out_file("src/authz/generated.rs")
        .check()                                               // "first difference at line N" report; TYPED_CEDAR_UPDATE=1 rewrites
        .unwrap();
}
```

The generated derives describe the schema they came from, so they can be compared too:

```rust
let schema = load_schema("schema/photoapp.cedarschema");
assert_conforms(generated::photo_app::Actions::schema(), &schema, Mode::Subset);
```

## Startup guard against a live schema

```rust
let live: String = fetch_schema_from_avp().await?;
typed_cedar::testing::assert_conforms_to(schema::photo_app::Actions::schema(), live.as_str())?;   // Subset mode; returns the report as an error
```
