# 2. Ids and references

## `Uid<E>`: the built-in typed id

```rust
use typed_cedar::Uid;

let alice: Uid<User> = Uid::new("alice");
let photo: Uid<Photo> = Uid::new("vacation.jpg");

// Into Cedar
let euid: cedar_policy::EntityUid = alice.clone().into();       // PhotoApp::User::"alice"
assert_eq!(alice.to_string(), r#"PhotoApp::User::"alice""#);    // Display = Cedar syntax
assert_eq!(alice.id(), "alice");                                 // the bare id

// Back from Cedar (type-checked)
let back: Uid<User> = Uid::try_from(&euid)?;
let err = Uid::<Photo>::try_from(&euid).unwrap_err();           // expected PhotoApp::Photo, found PhotoApp::User

// Parse from Cedar syntax
let u: Uid<User> = r#"PhotoApp::User::"alice""#.parse()?;
```

`Uid<E>` is `Clone + Eq + Ord + Hash + Send + Sync` whatever `E` is. It serializes as
the bare id string. For standard entity types it also deserializes from that string.
Construction and bare IDs work [without the engine](11-clients.md). Cedar conversions, `Display`
and parsing Cedar syntax require `engine`.

`Uid::new` exists only for standard entity types. For enum entities (01), use a variant
directly or convert it to a typed id, for example in a generated context field:

```rust
let visibility: Uid<Visibility> = Visibility::Public.into();
assert_eq!(visibility.id(), "public");
```

## Your own id newtypes

```rust
use typed_cedar::EntityId;

#[derive(EntityId, Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cedar(entity = User)]
pub struct UserId(pub uuid::Uuid);              // inner type: Display (to Cedar) + FromStr (back from Cedar)

let id = UserId(uuid::Uuid::new_v4());
let euid: cedar_policy::EntityUid = id.into();  // PhotoApp::User::"6f1c..."
let uid: Uid<User> = id.into();                 // and to the generic form
let back = UserId::try_from(&euid)?;            // type name checked, then FromStr

#[derive(Entity)]
pub struct User {
    #[cedar(id)] pub id: UserId,                // the entity's id (its bare id is used, not Cedar syntax)
    pub manager: Option<UserId>,                // manager?: User
}
```

Anything that names an entity implements `ToUid`, and that is what every API takes:

```rust
fn audit(subject: &impl typed_cedar::ToUid) { println!("{}", subject.uid()); }

audit(&alice_uid);      // Uid<User>
audit(&user_id);        // UserId
audit(&alice);          // a full User value
```

## Entity references in attributes

Entity references must use a typed id: `Uid<E>`, an `EntityId` newtype, or an enum entity. A raw `String` or `Uuid` field is always a `String` attribute, never an accidental reference.

```rust
#[derive(Entity)]
pub struct Photo {
    #[cedar(id)] pub id: String,
    pub owner: UserId,                    // owner: User
    pub shared_with: Vec<Uid<User>>,      // sharedWith: Set<User>
    pub album: Option<Uid<Album>>,        // album?: Album
    pub visibility: Visibility,           // visibility: Visibility (enum entity)
}
```

## Parents (`in` / `memberOf`)

Any number of parent fields: single, optional or collections. Their types form `memberOfTypes`.

```rust
#[derive(Entity)]
pub struct User {
    #[cedar(id)] pub id: UserId,

    #[cedar(parent)]
    pub groups: Vec<Uid<UserGroup>>,      // in [UserGroup, ...]
    #[cedar(parent)]
    pub team: Option<Uid<Team>>,          //    ..., Team, ...
    #[cedar(parent, attr)]                // a parent that is also an attribute
    pub org: Uid<Org>,                    //    ..., Org]   and   org: Org
}
```

```cedar
entity User in [UserGroup, Team, Org] { org: Org };
```

The derive also implements `ParentOf<User>` for each parent type, which `ParentUid<User>` (below) and views (03) rely on. The rule: a parent field typed `Uid<X>` (also inside `Option`, `Vec`, sets, arrays, `Box`) declares `X`; any other parent type goes in `member_of = [X]`. So a parent field of an id newtype needs its type listed:

```rust
#[derive(Entity)]
#[cedar(member_of = [Org])]
pub struct User {
    #[cedar(id)] pub id: UserId,
    #[cedar(parent)] pub org: OrgId,          // OrgId doesn't name `Org` in the tokens
}
```

Forgetting it is a compile error at the field:

```text
error[E0277]: `Org` is not a parent type of `User`
  --> src/lib.rs:12:30
   |
12 |     #[cedar(parent)] pub org: OrgId,
   |                              ^^^^^ not a parent type of `User`
   |
   = note: `User` declares its parent types with `#[cedar(parent)]` fields typed `Uid<X>` and with `member_of = [...]` (or `in [...]` in the schema); parent fields of other types (id newtypes) need their type in `member_of`
```

Recursive hierarchies work naturally:

```rust
#[derive(Entity)]
pub struct Album {
    #[cedar(id)] pub id: String,
    #[cedar(parent)] pub parent: Option<Uid<Album>>,   // entity Album in [Album];
}
```

Computed parents, for when the struct doesn't store them (e.g. DB rows; see 03). On a definition they need `member_of` for their types:

```rust
#[derive(Entity)]
#[cedar(member_of = [UserGroup, Org], parents = Self::parents)]
pub struct User { #[cedar(id)] pub id: UserId, pub org_id: i64, #[cedar(skip)] pub group_ids: Vec<i64> }

impl User {
    fn parents(&self) -> impl IntoIterator<Item = typed_cedar::ParentUid<Self>> + '_ {
        // ParentUid<Self> accepts only the declared member_of types: Uid<Team> is a compile error.
        self.group_ids.iter().map(|g| Uid::<UserGroup>::new(g.to_string()).into())
            .chain([Uid::<Org>::new(self.org_id.to_string()).into()])
    }
}
```

## Declaring an entity type without a struct

For types you only ever reference (groups that come from an IdP, tenants owned by another service):

```rust
typed_cedar::entity_type!(pub UserGroup);                       // PhotoApp::UserGroup (crate default namespace)
typed_cedar::entity_type!(pub Tenant = "Platform::Tenant");     // explicit name
typed_cedar::entity_type!(pub Org in [Tenant]);                  // with memberOf types

let g: Uid<UserGroup> = Uid::new("admins");
```

Several declarations can share one call, separated by `;` (`entity_type!(pub User; pub Photo);`), and `pub external X = "NS::X"` declares an external type (Cedar RFC 116).

`entity_type!` declares an attribute-less entity type. To give it attributes, use `#[derive(Entity)]` on a struct (03 covers several structs for one type).
