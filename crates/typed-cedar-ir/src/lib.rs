//! Internal schema model shared by the `typed-cedar` crates.
//!
//! **Not a public API.** Depend on `typed-cedar`; this crate may change in any release.
//!
//! The model mirrors a Cedar schema with every type reference resolved and fully qualified:
//! - entity and common type names are full names (`PhotoApp::User`; `User` in the empty namespace);
//! - common type references stay references ([`Type::Common`]); [`Schema::resolve`] expands them.
//!
//! It is produced by `typed-cedar`'s schema generator (code-first) and parsed from Cedar's
//! "JSON with resolved types" export (schema-first), so both directions compare like for like.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

pub mod case;
pub mod codegen;
mod diff;
mod json;
pub mod names;
mod print;
#[cfg(feature = "tokens")]
pub mod tokens;

pub use diff::{Difference, Mode, Subject, diff, entity_shape};
pub use json::JsonError;

/// A whole schema: namespaces keyed by name (`""` is the empty namespace).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schema {
    pub namespaces: BTreeMap<String, Namespace>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Namespace {
    /// Keyed by basename.
    pub common_types: BTreeMap<String, CommonType>,
    /// Keyed by basename.
    pub entity_types: BTreeMap<String, EntityType>,
    /// Keyed by action id.
    pub actions: BTreeMap<String, Action>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommonType {
    pub ty: Type,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntityType {
    /// Full names of the parent types.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub member_of: Vec<String>,
    pub kind: EntityKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntityKind {
    Standard {
        attrs: Record,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tags: Option<Type>,
    },
    Enum(Vec<String>),
    External,
}

impl EntityType {
    pub fn standard(attrs: Record) -> Self {
        Self {
            member_of: Vec::new(),
            kind: EntityKind::Standard { attrs, tags: None },
            doc: None,
        }
    }

    /// The attributes of a standard entity type (empty for enum and external types).
    pub fn attrs(&self) -> Option<&Record> {
        match &self.kind {
            EntityKind::Standard { attrs, .. } => Some(attrs),
            _ => None,
        }
    }

    pub fn tags(&self) -> Option<&Type> {
        match &self.kind {
            EntityKind::Standard { tags, .. } => tags.as_ref(),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub member_of: Vec<ActionRef>,
    /// `None` for action groups (no `appliesTo`, or empty principal and resource lists).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applies_to: Option<AppliesTo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub external: bool,
}

/// A reference to an action: its entity type (`PhotoApp::Action`) and id.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ActionRef {
    pub ty: String,
    pub id: String,
}

impl ActionRef {
    pub fn new(namespace: &str, id: &str) -> Self {
        Self {
            ty: names::join(namespace, "Action"),
            id: id.to_owned(),
        }
    }

    /// The namespace of the action (`PhotoApp` for `PhotoApp::Action`).
    pub fn namespace(&self) -> &str {
        self.ty.rsplit_once("::").map_or("", |(ns, _)| ns)
    }
}

impl std::fmt::Display for ActionRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}::\"{}\"", self.ty, self.id.escape_default())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliesTo {
    pub principals: Vec<String>,
    pub resources: Vec<String>,
    /// A [`Type::Record`] or a [`Type::Common`] reference to a record.
    pub context: Type,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Type {
    String,
    Long,
    Bool,
    Set(Box<Type>),
    /// Full entity type name.
    Entity(String),
    /// `ipaddr`, `decimal`, `datetime` or `duration`.
    Extension(String),
    Record(Record),
    /// Full common type name.
    Common(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub attrs: BTreeMap<String, Attr>,
}

impl Record {
    pub fn is_empty(&self) -> bool {
        self.attrs.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attr {
    pub ty: Type,
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
}

impl Attr {
    pub fn required(ty: Type) -> Self {
        Self {
            ty,
            required: true,
            doc: None,
        }
    }
}

/// The extension type names Cedar knows.
pub const EXTENSION_TYPES: [&str; 4] = ["ipaddr", "decimal", "datetime", "duration"];

impl Schema {
    pub fn namespace_mut(&mut self, ns: &str) -> &mut Namespace {
        self.namespaces.entry(ns.to_owned()).or_default()
    }

    pub fn entity_type(&self, full_name: &str) -> Option<&EntityType> {
        let (ns, base) = names::split(full_name);
        self.namespaces.get(ns)?.entity_types.get(base)
    }

    pub fn common_type(&self, full_name: &str) -> Option<&CommonType> {
        let (ns, base) = names::split(full_name);
        self.namespaces.get(ns)?.common_types.get(base)
    }

    pub fn action(&self, r: &ActionRef) -> Option<&Action> {
        self.namespaces.get(r.namespace())?.actions.get(&r.id)
    }

    /// Every entity type, as `(full name, declaration)`.
    pub fn entity_types(&self) -> impl Iterator<Item = (String, &EntityType)> {
        self.namespaces.iter().flat_map(|(ns, n)| {
            n.entity_types
                .iter()
                .map(move |(base, e)| (names::join(ns, base), e))
        })
    }

    /// Every common type, as `(full name, declaration)`.
    pub fn common_types(&self) -> impl Iterator<Item = (String, &CommonType)> {
        self.namespaces.iter().flat_map(|(ns, n)| {
            n.common_types
                .iter()
                .map(move |(base, c)| (names::join(ns, base), c))
        })
    }

    /// Every action, as `(reference, declaration)`.
    pub fn actions(&self) -> impl Iterator<Item = (ActionRef, &Action)> {
        self.namespaces.iter().flat_map(|(ns, n)| {
            n.actions
                .iter()
                .map(move |(id, a)| (ActionRef::new(ns, id), a))
        })
    }

    /// Expands common type references (recursively) so types compare structurally.
    /// Unknown references are left as they are.
    pub fn resolve(&self, ty: &Type) -> Type {
        self.resolve_depth(ty, 0)
    }

    fn resolve_depth(&self, ty: &Type, depth: usize) -> Type {
        if depth > 64 {
            return ty.clone();
        }
        match ty {
            Type::Common(name) => match self.common_type(name) {
                Some(c) => self.resolve_depth(&c.ty, depth + 1),
                None => ty.clone(),
            },
            Type::Set(t) => Type::Set(Box::new(self.resolve_depth(t, depth + 1))),
            Type::Record(r) => Type::Record(Record {
                attrs: r
                    .attrs
                    .iter()
                    .map(|(k, a)| {
                        (
                            k.clone(),
                            Attr {
                                ty: self.resolve_depth(&a.ty, depth + 1),
                                ..a.clone()
                            },
                        )
                    })
                    .collect(),
            }),
            other => other.clone(),
        }
    }

    /// Adds every declaration of `other`. Identical duplicates are fine; conflicting ones are
    /// returned as the full names that conflict.
    pub fn merge(&mut self, other: Schema) -> Result<(), Vec<String>> {
        let mut conflicts = Vec::new();
        for (ns, theirs) in other.namespaces {
            let ours = self.namespace_mut(&ns);
            for (k, v) in theirs.common_types {
                merge_entry(&mut ours.common_types, k, v, &ns, &mut conflicts);
            }
            for (k, v) in theirs.entity_types {
                match ours.entity_types.get(&k) {
                    // An external declaration is satisfied by a definition (and vice versa).
                    Some(e) if e.kind == EntityKind::External => {
                        ours.entity_types.insert(k, v);
                    }
                    Some(_) if v.kind == EntityKind::External => {}
                    _ => merge_entry(&mut ours.entity_types, k, v, &ns, &mut conflicts),
                }
            }
            for (k, v) in theirs.actions {
                merge_entry(&mut ours.actions, k, v, &ns, &mut conflicts);
            }
        }
        if conflicts.is_empty() {
            Ok(())
        } else {
            Err(conflicts)
        }
    }

    /// The names of all entity types referenced anywhere but not declared.
    pub fn undeclared_entity_types(&self) -> BTreeSet<String> {
        let mut referenced = BTreeSet::new();
        for (_, e) in self.entity_types() {
            referenced.extend(e.member_of.iter().cloned());
            if let EntityKind::Standard { attrs, tags } = &e.kind {
                collect_record_refs(attrs, &mut referenced);
                if let Some(t) = tags {
                    collect_refs(t, &mut referenced);
                }
            }
        }
        for (_, c) in self.common_types() {
            collect_refs(&c.ty, &mut referenced);
        }
        for (_, a) in self.actions() {
            if let Some(at) = &a.applies_to {
                referenced.extend(at.principals.iter().cloned());
                referenced.extend(at.resources.iter().cloned());
                collect_refs(&at.context, &mut referenced);
            }
        }
        referenced.retain(|n| self.entity_type(n).is_none());
        referenced
    }
}

fn merge_entry<V: PartialEq>(
    map: &mut BTreeMap<String, V>,
    k: String,
    v: V,
    ns: &str,
    conflicts: &mut Vec<String>,
) {
    match map.get(&k) {
        Some(existing) if *existing != v => conflicts.push(names::join(ns, &k)),
        Some(_) => {}
        None => {
            map.insert(k, v);
        }
    }
}

fn collect_record_refs(r: &Record, out: &mut BTreeSet<String>) {
    for a in r.attrs.values() {
        collect_refs(&a.ty, out);
    }
}

fn collect_refs(t: &Type, out: &mut BTreeSet<String>) {
    match t {
        Type::Entity(n) => {
            out.insert(n.clone());
        }
        Type::Set(t) => collect_refs(t, out),
        Type::Record(r) => collect_record_refs(r, out),
        _ => {}
    }
}

impl Type {
    /// Renders the type in Cedar schema syntax, with names relative to `ns`.
    pub fn display_in<'a>(&'a self, ns: &'a str) -> impl std::fmt::Display + 'a {
        DisplayType { ty: self, ns }
    }
}

impl std::fmt::Display for Type {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        DisplayType { ty: self, ns: "" }.fmt(f)
    }
}

struct DisplayType<'a> {
    ty: &'a Type,
    ns: &'a str,
}

impl std::fmt::Display for DisplayType<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let rel = |name: &str| names::relative(name, self.ns).to_owned();
        match self.ty {
            Type::String => f.write_str("String"),
            Type::Long => f.write_str("Long"),
            Type::Bool => f.write_str("Bool"),
            Type::Set(t) => write!(f, "Set<{}>", t.display_in(self.ns)),
            Type::Entity(n) | Type::Common(n) => f.write_str(&rel(n)),
            Type::Extension(n) => f.write_str(n),
            Type::Record(r) => {
                f.write_str("{ ")?;
                for (i, (k, a)) in r.attrs.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    let q = if a.required { "" } else { "?" };
                    write!(
                        f,
                        "{}{q}: {}",
                        names::attr_display(k),
                        a.ty.display_in(self.ns)
                    )?;
                }
                f.write_str(" }")
            }
        }
    }
}
