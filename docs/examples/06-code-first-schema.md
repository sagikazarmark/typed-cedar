# 6. Code-first: generating the schema from Rust

## Assembling the schema

The schema is collected by walking from roots. Actions pull in:
- their principal, resource and context types;
- the entity references in attributes;
- parents, common types and action groups.

```rust
use typed_cedar::SchemaBuilder;

let builder = SchemaBuilder::new()
    .action_set::<PhotoAction>()      // every action in the set is a root
    .action::<AdminReindex>()         // or individual actions
    .action_group::<AllActions>()     // groups are otherwise reached through their members
    .entity::<AuditLog>()             // entity types not reachable from any action
    .common_type::<Address>();        // common types nothing references

let text: String = builder.to_cedarschema()?;                    // human-readable schema
let json: serde_json::Value = builder.to_json_value()?;          // JSON schema (e.g. for AVP)
let fragment: cedar_policy::SchemaFragment = builder.build()?;
let schema: cedar_policy::Schema = builder.build_schema()?;      // ready for Authorizer::new
```

Shorthand: `PhotoAction::schema()` is `SchemaBuilder::new().action_set::<PhotoAction>()`.

`build()` fails with a `SchemaError` listing every problem, naming the Rust types involved, when:
- two definitions claim the same Cedar type ("entity PhotoApp::User is defined by both `crate::User` and `crate::legacy::User`");
- a type in a namespace shadows one in the empty namespace (Cedar RFC 70).

## Writing the schema file

The recommended way is a test that keeps the committed file in sync (see 09):

```rust
#[test]
fn schema_is_up_to_date() {
    typed_cedar::testing::assert_schema_file(PhotoAction::schema(), "schema/photoapp.cedarschema");
}
// TYPED_CEDAR_UPDATE=1 cargo test   rewrites the file
```

Or from an xtask or binary:

```rust
fn main() -> anyhow::Result<()> {
    std::fs::write("schema/photoapp.cedarschema", PhotoAction::schema().to_cedarschema()?)?;
    Ok(())
}
```

Output for the examples in 01–04 (abbreviated; `tests/photoapp/photoapp.cedarschema` is a full one):

```cedar
namespace PhotoApp {
  type Address = {
    location?: {
      lat: Long,
      lon: Long
    },
    postalCode: String,
    street: String
  };

  type RequestInfo = {
    mfa: Bool,
    sourceIp: ipaddr
  };

  entity Album in [Album];

  entity Photo in [Album] {
    owner: User,
    sharedWith: Set<User>,
    visibility: Visibility
  };

  @doc("A person using PhotoApp.")
  entity User in [UserGroup, Team, Org] {
    department: String,
    jobLevel: Long,
    manager?: User,
    org: Org
  } tags String;

  entity UserGroup;

  entity Visibility enum ["public", "private", "unlisted"];

  action "editPhoto" appliesTo {
    principal: [User],
    resource: [Photo],
    context: RequestInfo
  };

  action "readOnly";

  action "viewPhoto" in ["readOnly"] appliesTo {
    principal: [User, ServiceAccount],
    resource: [Photo],
    context: {
      authenticated: Bool,
      sourceIp: ipaddr
    }
  };
}
```

`to_cedarschema()` uses typed-cedar's own printer, not Cedar's: names are relative to their namespace, primitives are bare (`String`, `Long`, `Bool`), and declarations and attributes are sorted, so the output is stable. The `__cedar::` prefix is used only when a declaration in the namespace shadows an extension type name (`entity decimal;`).

## Namespaces

```toml
# Cargo.toml of the crate that contains the derives
[package.metadata.typed-cedar]
namespace = "PhotoApp"
```

How it resolves:
- `#[derive(Entity)] struct User` gives `PhotoApp::User`, and `#[derive(Action)] struct ViewPhoto` gives `PhotoApp::Action::"ViewPhoto"`.
- `#[cedar(name = "Billing::Invoice")]` overrides it per type, and `#[cedar(namespace = "Billing")]` keeps the struct name.
- With no metadata and no attribute, the type is in the empty namespace (`User`, `Action::"ViewPhoto"`).

The macro reads this from the Cargo.toml of the crate being compiled (`CARGO_MANIFEST_DIR`). It resolves the full name at macro time and bakes it into the generated code as a literal. So:

- Each crate uses **its own** default. A dependency's types keep the namespace their crate declared, and downstream crates see the resolved names.
- It works for **published crates**: `[package.metadata]` survives `cargo publish` (verified in the registry sources).
- Only `[package.metadata]` is read, deliberately. `[workspace.metadata]` is stripped when a crate is published, so a workspace-level default would silently change type names for anyone using the crate from crates.io. Set it in each crate (a one-liner).
- Changing the metadata triggers a rebuild: the macro emits an `include_bytes!` of the Cargo.toml it read.

## A shared entities crate

```
workspace/
├── crates/identity/      # shared entity types: User, UserGroup, Org (namespace "Identity")
├── crates/photos/        # photo service: Photo, Album + actions (namespace "PhotoApp")
└── crates/billing/       # billing service: Invoice + actions (namespace "Billing")
```

```toml
# crates/identity/Cargo.toml
[package.metadata.typed-cedar]
namespace = "Identity"
```

```rust
// crates/identity/src/lib.rs
#[derive(typed_cedar::Entity)]
pub struct User { #[cedar(id)] pub id: UserId, #[cedar(parent)] pub org: Uid<Org> }   // Identity::User
typed_cedar::entity_type!(pub Org);                                                 // Identity::Org
```

```rust
// crates/photos/src/lib.rs   (namespace "PhotoApp")
use identity::User;

#[derive(typed_cedar::Entity)]
pub struct Photo { #[cedar(id)] pub id: String, pub owner: Uid<User> }   // owner: Identity::User

#[derive(typed_cedar::Action)]
#[cedar(principal = User, resource = Photo)]       // generates `impl PrincipalOf<ViewPhoto> for identity::User`
pub struct ViewPhoto;                              // (orphan-rule OK: ViewPhoto is local; verified)
```

```cedar
namespace Identity { entity Org; entity User in [Org]; }
namespace PhotoApp {
  entity Photo { owner: Identity::User };
  action ViewPhoto appliesTo { principal: [Identity::User], resource: [Photo] };
}
```

Each service generates its own schema, which includes the shared types it reaches. To own only your part and leave the shared types to another fragment (Cedar RFC 116 external declarations):

```rust
let photos = SchemaBuilder::new()
    .action_set::<PhotoAction>()
    .external::<identity::User>();     // emitted as `external entity User;` in namespace Identity; attributes not followed
let identity = SchemaBuilder::new().entity::<identity::User>();

// `photos` alone is an incomplete schema. Cedar's linker resolves the external declaration
// against the owner's definition:
let full: cedar_policy::Schema = cedar_policy::Schema::schema_link_complete([
    photos.build_schema()?,
    identity.build_schema()?,
])?;
```

`external::<E>()` needs only `EntityType` because it emits the name. The owner uses
`entity::<E>()`, which requires `DescribeEntity` to emit the definition.

`cedar_policy::Schema::from_schema_fragments` does not link externals: it reports a duplicate entity type.

Without externals, combine builders instead (e.g. in a platform crate that owns the full schema): libraries expose `pub fn schema() -> SchemaBuilder` for their part, and `SchemaBuilder::merge(other)` combines them into one schema:

```rust
let full = identity::schema().merge(photos::schema()).merge(billing::schema()).build_schema()?;
```
