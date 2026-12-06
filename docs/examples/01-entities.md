# 1. Entities

## Basic entity

```toml
# Cargo.toml
[package.metadata.typed-cedar]
namespace = "PhotoApp"        # crate-wide default namespace (see 06 for details)
```

```rust
use typed_cedar::{Entity, Uid};

/// A person using PhotoApp.              <- becomes @doc("A person using PhotoApp.")
#[derive(Entity)]
#[cedar(rename_all = "camelCase")]
pub struct User {
    #[cedar(id)]
    pub id: String,                       // the entity id; any `Display` type (String, Uuid, u64, a newtype)

    pub department: String,               // department: String
    pub job_level: i64,                   // jobLevel: Long
    pub is_active: bool,                  // isActive: Bool
    pub nickname: Option<String>,         // nickname?: String  (optional attribute)
    pub roles: Vec<String>,               // roles: Set<String>

    #[cedar(rename = "mgr")]
    pub manager: Option<Uid<User>>,       // mgr?: User  (entity reference, see 02)

    #[cedar(skip)]
    pub password_hash: String,            // invisible to policies
}
```

This derives the following schema (export: see 06; the exporter sorts attributes):

```cedar
namespace PhotoApp {
  @doc("A person using PhotoApp.")
  entity User {
    department: String,
    jobLevel: Long,
    isActive: Bool,
    nickname?: String,
    roles: Set<String>,
    mgr?: User,
  };
}
```

Using it:

```rust
use typed_cedar::{ToEntity, ToUid};

let alice = User { id: "alice".into(), department: "eng".into(), /* ... */ };
let entity: cedar_policy::Entity = alice.to_entity();     // infallible
let uid: cedar_policy::EntityUid = alice.uid();           // PhotoApp::User::"alice"
```

## Explicit type names

```rust
#[derive(Entity)]
#[cedar(name = "Billing::Account")]        // overrides the crate default namespace and the struct name
pub struct Account { #[cedar(id)] pub id: u64 }

#[derive(Entity)]
#[cedar(name = "Anonymous")]               // the empty namespace
pub struct Anonymous { #[cedar(id)] pub session: String }
```

## Records and common types

```rust
use typed_cedar::Record;

#[derive(Record)]                          // inlined wherever it's used
pub struct GeoPoint { pub lat: i64, pub lon: i64 }

#[derive(Record)]
#[cedar(common_type)]                      // emitted once as `type Address = {...};` and referenced by name
#[cedar(rename_all = "camelCase")]
pub struct Address {
    pub street: String,
    pub postal_code: String,
    pub location: Option<GeoPoint>,
}

#[derive(Entity)]
pub struct Album {
    #[cedar(id)] pub id: String,
    pub shipping: Address,                 // shipping: Address
    pub pins: Vec<GeoPoint>,               // pins: Set<{ lat: Long, lon: Long }>
}
```

```cedar
type Address = { street: String, postalCode: String, location?: { lat: Long, lon: Long } };
entity Album { shipping: Address, pins: Set<{ lat: Long, lon: Long }> };
```

## Enumerated entity types

```rust
#[derive(Entity)]
#[cedar(rename_all = "lowercase")]
pub enum Visibility { Public, Private, Unlisted }
```

```cedar
entity Visibility enum ["public", "private", "unlisted"];
```

```rust
#[derive(Entity)]
pub struct Photo {
    #[cedar(id)] pub id: String,
    pub visibility: Visibility,            // visibility: Visibility  (entity reference to an enum entity)
}

// In policies:  resource.visibility == PhotoApp::Visibility::"public"
```

Enum entity types cannot have attributes, parents or tags (a Cedar rule), so data-carrying variants are a compile error. There is no `Uid<Visibility>::new("garbage")`: the enum itself is the only way to reference a value. The derive adds:

```rust
Visibility::CEDAR_IDS;                 // ["public", "private", "unlisted"]
Visibility::Public.cedar_id();         // "public"
let v: Visibility = "private".parse()?;                     // FromStr: a Cedar id
let v = Visibility::try_from(&euid)?;                       // TryFrom<&EntityUid>: type and id checked
```

## A unit enum as a plain String

```rust
use typed_cedar::CedarValue;

#[derive(CedarValue)]
#[cedar(as_string, rename_all = "kebab-case")]
pub enum Plan { Free, Pro, Enterprise }    // "free" | "pro" | "enterprise", Cedar type String

#[derive(Entity)]
pub struct Account { #[cedar(id)] pub id: u64, pub plan: Plan }   // plan: String
```

A unit enum has to say which one it is (`#[derive(Entity)]` or `#[derive(CedarValue)] #[cedar(as_string)]`). `#[derive(CedarValue)]` without `as_string` is a compile error listing both; an enum field without either derive fails with "`Plan` can't be used as a Cedar value".

## Entity tags

```rust
use std::collections::BTreeMap;

#[derive(Entity)]
pub struct Document {
    #[cedar(id)] pub id: String,
    #[cedar(tags)]                         // at most one tags field; keys are always strings
    pub labels: BTreeMap<String, Vec<String>>,
}
```

```cedar
entity Document tags Set<String>;
// in policies: resource.hasTag("team") && resource.getTag("team").contains(principal.team)
```

`HashMap<String, T>` also works as a tags field. Outside a tags field, a map is a compile error ("Cedar has no map type; use `#[cedar(tags)]` for entity tags (one per entity), or a `#[derive(Record)]` struct").

## Extension types

```rust
use typed_cedar::types::{Decimal, Datetime, Duration, IpNet};

#[derive(Entity)]
pub struct Device {
    #[cedar(id)] pub id: String,
    pub last_ip: std::net::IpAddr,         // ipaddr
    pub allowed_range: IpNet,              // ipaddr (CIDR); IpNet::parse("10.0.0.0/8")? validates
    pub trust_score: Decimal,              // decimal; Decimal::parse("0.8500")? (max 4 decimal places, checked)
    pub enrolled_at: Datetime,             // datetime
    pub session_ttl: Duration,             // duration
}
```

With crate features, common ecosystem types work directly:

```toml
typed-cedar = { version = "0.1", features = ["jiff", "time", "rust_decimal", "ipnet", "uuid"] }
```

```rust
#[derive(Entity)]
pub struct Device {
    #[cedar(id)] pub id: uuid::Uuid,                    // any Display type works as an id; feature "uuid" also makes it a String attribute
    pub enrolled_at: jiff::Timestamp,                   // datetime
    pub session_ttl: std::time::Duration,               // duration (feature "datetime", on by default)
    pub trust_score: rust_decimal::Decimal,             // decimal, rounded to 4 decimal places
    pub allowed_range: ipnet::IpNet,                    // ipaddr
}
```

The extension features mirror cedar-policy's (`ipaddr`, `decimal`, `datetime`, all on by default).

## Value mapping summary

| Rust field type | Cedar | Notes |
|---|---|---|
| `String`, `&str`, `Box<str>`, `Cow<str>` | `String` | |
| `i64`, `i32`, `i16`, `i8`, `u32`, `u16`, `u8` | `Long` | |
| `u64`, `usize`, `isize`, `i128`, `u128` | compile error | use `i64`, or a computed attribute (`#[cedar(attr(name = "...", with = ...))]`) that converts |
| `f32`, `f64` | compile error | use `typed_cedar::types::Decimal` |
| `bool` | `Bool` | |
| `Option<T>` | optional attribute | attribute level only; `Option<Option<T>>` and `Vec<Option<T>>` are compile errors |
| `Vec<T>`, `HashSet<T>`, `BTreeSet<T>`, `[T; N]`, `Box<[T]>` | `Set<T>` | order and duplicates are not preserved |
| `Uid<E>`, `#[derive(EntityId)]` types, enum entities | `E` | |
| `#[derive(Record)]` | record / common type | |
| `#[derive(CedarValue)]` newtype or `as_string` enum | the inner type / `String` | |
| extension types (see above) | `ipaddr`, `decimal`, `datetime`, `duration` | |
| `HashMap`, `BTreeMap` | compile error | except as a `#[cedar(tags)]` field |
| data-carrying enum | compile error | Cedar has no sum types |
