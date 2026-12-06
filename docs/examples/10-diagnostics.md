# 10. Diagnostics

Compile errors are part of the API. The renderings below are real compiler output from the trybuild UI tests (`crates/typed-cedar/tests/ui` and `tests/schemafirst/tests/ui`), with long notes trimmed.

## Strategy

There are three layers. Each error is reported by the earliest layer that can be sure of it.

1. **The macro, on syntax alone.** This covers misuse of attributes, mapping rules, enum entities with data, more than one `tags` field, and similar. Errors are spanned `syn::Error`s in plain language.
2. **The macro, with the schema**, in hybrid mode (08). Unknown, missing or optional-mismatched attributes, unknown entity types and actions, enum ids, tags, `appliesTo`. It also catches type mismatches it can see in the tokens (`String` where the schema says `Long`; `Vec<String>` where it says `Set<User>`). Messages use **Cedar syntax**, with did-you-mean suggestions in the message text.
3. **rustc trait bounds**, as the backstop for what the macro can't resolve: type aliases, generics, your own `CedarValue` types, entity references through ids, parents. `#[diagnostic::on_unimplemented]` gives custom messages. The kind types are named like Cedar types (`kinds::Long`, `kinds::Set<kinds::Long>`, `kinds::Str` for `String`). rustc prints them with full paths, as below.

Const-eval assertions are not used. They fire in a later compile pass, after all type errors, and they can only span the first token of the type. Layer 2 already gives Cedar-syntax messages for the common cases.

Rule: layer 2 only reports a type mismatch when the field type is unambiguous, i.e. a known std type (strings, integers, `bool`, sets, IP addresses). Everything else is left to layer 3, so the macro never produces a false error. For example, a user type alias named `Flag` for `String` is deferred.

## Layer 1: the macro, syntax

```text
error: Cedar has no map type; use `#[cedar(tags)]` for entity tags (one per entity), or a `#[derive(Record)]` struct
 --> tests/ui/map_type.rs:7:12
  |
7 |     prefs: HashMap<String, String>,
  |            ^^^^^^^

error: enum entity types cannot carry data
       note: Cedar enumerated entity types are a fixed list of ids
       help: use `#[derive(CedarValue)] #[cedar(as_string)]` for a String attribute instead
 --> tests/ui/enum_data.rs:4:5
  |
4 |     Custom(String),
  |     ^^^^^^

error: `u64` may not fit in a Cedar Long (i64); use `i64`, or a computed attribute (`#[cedar(attr(name = "...", with = ...))]`) that converts it
 --> tests/ui/unsigned.rs:5:12
  |
5 |     bytes: u64,
  |            ^^^

error: Cedar has no floating-point type; use `typed_cedar::types::Decimal` (4 decimal places) instead of `f64`
 --> tests/ui/unsigned.rs:6:12
  |
6 |     ratio: f64,
  |            ^^^

error: nested `Option` has no Cedar equivalent; an attribute is either present or absent
 --> tests/ui/unsigned.rs:7:12
  |
7 |     maybe: Option<Option<String>>,
  |            ^^^^^^
```

One line each (spans omitted):

```text
error: `#[cedar(id)]` is missing: an entity needs exactly one id field
error: an entity can have at most one `#[cedar(tags)]` field
error: unknown rule "camelcase"; expected one of: lowercase, UPPERCASE, PascalCase, camelCase, snake_case, SCREAMING_SNAKE_CASE, kebab-case, SCREAMING-KEBAB-CASE
error: unknown option `principals`; did you mean `principal`?
error: an action needs `principal = [...]` (who can do it); for a parent-only action use `#[derive(ActionGroup)]`
```

## Layer 2: the macro, with the schema (Cedar syntax)

```text
error: entity `PhotoApp::Photo` is missing required attribute `private: Bool`
       help: add a field (e.g. `pub private: ...`), compute it with `#[cedar(attr(name = "private", with = ...))]`, or mark the struct `#[cedar(partial)]`
 --> tests/ui/fail/attributes.rs:6:8
  |
6 | struct PhotoRow {
  |        ^^^^^^^^

error: attribute `privat` is not declared for entity `PhotoApp::Photo`; did you mean `private`?
  --> tests/ui/fail/attributes.rs:10:5
   |
10 |     privat: bool,
   |     ^^^^^^

error: attribute `manager` is optional in the schema (`manager?: User`)
       help: use `Option<schemafirst::authz::schema::photo_app::User>`
  --> tests/ui/fail/missing.rs:10:14
   |
10 |     manager: schemafirst::authz::schema::photo_app::User,
   |              ^^^^^^^^^^^

error: attribute `owner` is required in the schema (`owner: User`); remove the `Option`
 --> tests/ui/fail/attributes.rs:9:12
  |
9 |     owner: Option<Uid<User>>,
  |            ^^^^^^

error: attribute `viewers` is declared as `Set<User>`, but this field is a `Set<String>`
       note: in the schema: `viewers: Set<User>`
  --> tests/ui/fail/attributes.rs:11:14
   |
11 |     viewers: Vec<String>,
   |              ^^^

error: action `viewPhoto` does not apply to principal type `PhotoApp::Album`
       note: schema: `action viewPhoto appliesTo { principal: [User], ... }`
 --> tests/ui/fail/actions.rs:5:28
  |
5 | #[cedar(principal = [User, Album], resource = Photo, rename_all = "camelCase")]
  |                            ^^^^^
```

More, one line each:

```text
error: `Usr` is not an entity type of the schema; did you mean `User`?
error: entity `PhotoApp::User` is missing required attributes `balance: decimal`, `jobLevel: Long`, `joined: datetime`, `type: String`
error: action `viewPhotos` is not declared in the schema (namespace `PhotoApp`); did you mean `viewPhoto`?
error: `PhotoApp::Action::"readOnly"` is an action group in the schema (no appliesTo); use `#[derive(ActionGroup)]`
error: enum id "privat" is not declared for `PhotoApp::Visibility` (schema: ["public", "private", "friends-only"]); did you mean "private"?
error: `PhotoApp::Visibility` is missing enum ids ["private", "friends-only"] declared in the schema
```

## Layer 3: rustc

A wrong principal or resource for an action, in code-first or schema-first mode. The span is on the action argument, because the bound is on the action:

```text
error[E0277]: `Photo` is not a valid principal for action `ViewPhoto`
  --> tests/ui/wrong_principal.rs:15:33
   |
15 |     let _ = authz.check(&photo, ViewPhoto, &alice);
   |                   -----         ^^^^^^^^^ not a valid principal for `ViewPhoto`
   |                   |
   |                   required by a bound introduced by this call
   |
help: the trait `PrincipalOf<ViewPhoto>` is not implemented for `Photo`
   = note: add it to the action's `principal = [...]` list (or to `appliesTo` in the schema)
help: the trait `PrincipalOf<ViewPhoto>` is implemented for `User`
  --> tests/ui/wrong_principal.rs:6:21
   |
 6 | #[cedar(principal = User, resource = Photo)]
   |                     ^^^^
```

A type mismatch the macro can't see (an alias, a custom type):

```text
error[E0277]: this field has Cedar type `typed_cedar::kinds::Str`, but the schema declares `typed_cedar::kinds::Bool`
  --> tests/ui/fail/backstop.rs:17:14
   |
17 |     private: Flag,
   |              ^^^^ does not match the schema
   |
   = help: the trait `typed_cedar::hybrid::KindEq<typed_cedar::kinds::Bool>` is not implemented for `typed_cedar::kinds::Str`
   = note: required for `String` to implement `typed_cedar::hybrid::Represents<typed_cedar::kinds::Bool>`

error[E0277]: this field has Cedar type `Set<Long>`, but the schema declares `Set<Entity<schemafirst::authz::schema::photo_app::User>>`
  --> tests/ui/fail/backstop.rs:18:14
   |
18 |     viewers: Vec<Count>,
   |              ^^^^^^^^^^ does not match the schema
```

A parent field whose type isn't a declared parent type (an id newtype not listed in `member_of`, or a view parent the definition doesn't have):

```text
error[E0277]: `Team` is not a parent type of `Unlisted`
  --> tests/ui/parent_ids.rs:43:12
   |
43 |     teams: Vec<TeamId>,
   |            ^^^ not a parent type of `Unlisted`
   |
   = note: `Unlisted` declares its parent types with `#[cedar(parent)]` fields typed `Uid<X>` and with `member_of = [...]` (or `in [...]` in the schema); parent fields of other types (id newtypes) need their type in `member_of`
```

A wrong entity reference:

```text
error[E0277]: entity reference to `schemafirst::authz::schema::photo_app::Album` used where the schema expects an entity of type `schemafirst::authz::schema::photo_app::User`
  --> tests/ui/fail/backstop.rs:16:12
   |
16 |     owner: Uid<Album>,
   |            ^^^^^^^^^^ wrong entity type
```

Requesting an action group:

```text
error[E0277]: `ReadOnly` is not a requestable action
  --> tests/ui/wrong_principal.rs:16:33
   |
16 |     let _ = authz.check(&alice, ReadOnly, &photo);
   |                   -----         ^^^^^^^^ not an action
   |
   = note: action groups (`#[derive(ActionGroup)]`) are parents of actions; check one of their member actions instead
```

A value type without a `CedarValue` impl:

```text
error[E0277]: `schemafirst::authz::schema::photo_app::User` can't be used as a Cedar value
  --> tests/ui/fail/missing.rs:10:14
   |
10 |     manager: schemafirst::authz::schema::photo_app::User,
   |              ^^^^^^^^^^^ not a Cedar value
   |
   = note: Cedar values: strings, integers up to i64/u32, bool, sets, typed ids (`Uid<E>`, `#[derive(EntityId)]`), `#[derive(Record)]` structs and extension types
   = note: for your own types implement `typed_cedar::CedarValue`; for foreign types use `#[cedar(with = path::to::module)]`
```
