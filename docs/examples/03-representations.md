# 3. Several structs per entity type

Real apps have a DB row, an API DTO and maybe JWT claims, all describing `PhotoApp::User`. The Cedar entity *type* is separate from the Rust *struct*.

Each entity type has exactly one **definition**, which owns its schema shape. In code-first mode that is:
- a `#[derive(Entity)]` struct without `entity = ...`; or
- an `entity_type!` (attribute-less); or
- in schema-first mode, the schema itself.

Any number of other structs are **views**: `#[derive(Entity)] #[cedar(entity = X)]`. A view produces entities of type `X`, and it is checked against the definition:
- with a registered schema, at compile time (08);
- otherwise by `assert_conforms` / `assert_valid` in tests (09).

## A canonical definition plus views

```rust
/// The definition: owns the shape of PhotoApp::User.
#[derive(Entity)]
#[cedar(rename_all = "camelCase")]
pub struct User {
    #[cedar(id)] pub id: UserId,
    #[cedar(parent)] pub groups: Vec<Uid<UserGroup>>,
    pub department: String,
    pub job_level: i64,
}

/// A sqlx row: no parents column, borrowed fields, extra columns.
#[derive(Entity, sqlx::FromRow)]
#[cedar(entity = User, rename_all = "camelCase")]
#[cedar(parents = Self::parents)]                 // computed parents (types come from User's definition; no member_of on views)
pub struct UserRow<'a> {
    #[cedar(id)] pub id: UserId,
    pub department: &'a str,                      // lifetimes are fine in views
    pub job_level: i32,                           // any type that maps to Long
    #[cedar(skip)] pub created_at: jiff::Timestamp,
    #[sqlx(skip)] #[cedar(skip)] pub group_ids: Vec<i64>,
}

impl UserRow<'_> {
    fn parents(&self) -> impl IntoIterator<Item = typed_cedar::ParentUid<User>> + '_ {
        self.group_ids.iter().map(|g| Uid::<UserGroup>::new(g.to_string()).into())
    }
}

/// An API DTO that happens to carry everything policies need.
#[derive(Entity, serde::Deserialize)]
#[cedar(entity = User, rename_all = "camelCase")]
pub struct UserDto {
    #[cedar(id)] pub id: UserId,
    #[cedar(parent)] pub groups: Vec<Uid<UserGroup>>,
    pub department: String,
    pub job_level: i64,
    #[cedar(skip)] pub avatar_url: String,
}
```

A view's parent fields and computed parents must be parent types of the definition (`ParentOf<User>`, see 02); anything else is a compile error.

Views are interchangeable everywhere an entity of type `User` is expected:

```rust
authz.check(&row, ViewPhoto { .. }, &photo);     // UserRow: ToUid<Entity = User>, so PrincipalOf<ViewPhoto> applies
authz.check(&dto, ViewPhoto { .. }, &photo);
```

## Computed attributes

```rust
#[derive(Entity)]
#[cedar(entity = User)]
#[cedar(attr(name = "jobLevel", with = Self::level))]           // computed attribute
#[cedar(attr(name = "department", with = Self::department))]
pub struct UserRecord { #[cedar(id)] pub id: UserId, #[cedar(skip)] pub hr: HrData }

impl UserRecord {
    fn level(&self) -> i64 { self.hr.grade.into() }
    fn department(&self) -> &str { &self.hr.dept }
}
```

The function takes `&self` and returns any attribute value, owned or borrowed. This is also the way to expose fields whose type has no Cedar equivalent, e.g. a `u64` converted with `i64::try_from`.

## Principals without a stored struct: JWT claims

```rust
/// The definition of PhotoApp::ServiceAccount: there is no DB row, only token claims.
#[derive(Entity, serde::Deserialize)]
#[cedar(rename_all = "camelCase")]
pub struct ServiceAccount {
    #[cedar(id)] pub sub: String,                                // the id comes from the `sub` claim
    pub scopes: Vec<String>,                                     // scopes: Set<String>
    #[cedar(parent)] pub tenant: Uid<Tenant>,
    #[cedar(skip)] pub exp: u64,                                 // skipped, so u64 is fine
}

let claims: ServiceAccount = verify_jwt(token)?;
authz.check(&claims, ListPhotos, &album).decide()?;
```

Without any attributes, an `entity_type!` marker plus `Uid` is enough:

```rust
typed_cedar::entity_type!(pub ApiKey);
let key: Uid<ApiKey> = Uid::new(key_id);
authz.check(&key, ListPhotos, &album).decide()?;
```

## Custom value types

A transparent newtype:

```rust
#[derive(typed_cedar::CedarValue)]
pub struct Cents(pub i64);                       // Long

#[derive(typed_cedar::CedarValue)]
pub struct Email(String);                        // String
```

Implementing `CedarValue` by hand, for your own types:

```rust
pub struct Semver(semver::Version);

impl typed_cedar::ValueType for Semver {
    type Kind = typed_cedar::kinds::Str;        // the Cedar type: String
}

impl typed_cedar::CedarValue for Semver {
    fn to_expr(&self) -> cedar_policy::RestrictedExpression {
        cedar_policy::RestrictedExpression::new_string(self.0.to_string())
    }
}
```

Foreign types you can't implement `CedarValue` for (the orphan rule), serde-style:

```rust
#[derive(Entity)]
pub struct Invoice {
    #[cedar(id)] pub id: String,
    #[cedar(with = cedar_money)]                 // a module with `Kind` + `to_expr`
    pub amount: money::Money,
    #[cedar(with = typed_cedar::with::display)] // any Display type as a String
    pub region: aws_types::region::Region,
}

mod cedar_money {
    pub type Kind = typed_cedar::kinds::Long;
    pub fn to_expr(m: &money::Money) -> cedar_policy::RestrictedExpression {
        cedar_policy::RestrictedExpression::new_long(m.minor_units())
    }
}
```
