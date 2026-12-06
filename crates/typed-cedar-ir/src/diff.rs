//! Structural comparison of two schemas: what Rust code declares against a target schema.

use std::collections::BTreeSet;

use crate::{ActionRef, EntityKind, EntityType, Record, Schema, Type, names};

/// How strictly [`diff`] compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The code declares exactly the schema: nothing missing, nothing extra.
    Exact,
    /// Everything the code declares exists in the schema and is compatible. The schema may
    /// declare more entity types, actions and optional attributes.
    Subset,
}

/// One difference, about one declaration.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Difference {
    pub subject: Subject,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Subject {
    Entity(String),
    Action(ActionRef),
    Common(String),
}

impl std::fmt::Display for Subject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Subject::Entity(n) => write!(f, "entity {n}"),
            Subject::Action(r) => write!(f, "action {r}"),
            Subject::Common(n) => write!(f, "type {n}"),
        }
    }
}

impl std::fmt::Display for Difference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.subject, self.detail)
    }
}

/// Compares what `code` declares against `schema`.
pub fn diff(code: &Schema, schema: &Schema, mode: Mode) -> Vec<Difference> {
    let mut out = Vec::new();

    for (name, ours) in code.entity_types() {
        let subject = Subject::Entity(name.clone());
        match schema.entity_type(&name) {
            None => out.push(Difference {
                subject,
                detail: if ours.kind == EntityKind::External {
                    "declared external in the code, but not in the schema".into()
                } else {
                    "in the code, not in the schema".into()
                },
            }),
            Some(_) if ours.kind == EntityKind::External => {}
            Some(theirs) => {
                let details = entity_shape(ours, code, theirs, schema, mode, false);
                out.extend(details.into_iter().map(|detail| Difference {
                    subject: subject.clone(),
                    detail,
                }));
            }
        }
    }

    for (r, ours) in code.actions() {
        let subject = Subject::Action(r.clone());
        let Some(theirs) = schema.action(&r) else {
            out.push(Difference {
                subject,
                detail: "in the code, not in the schema".into(),
            });
            continue;
        };
        let mut details = Vec::new();
        set_diff(
            &mut details,
            "parent action",
            &refs(&ours.member_of),
            &refs(&theirs.member_of),
            mode,
        );
        match (&ours.applies_to, &theirs.applies_to) {
            (None, None) => {}
            (Some(_), None) => {
                details.push("requestable in the code, an action group in the schema".into())
            }
            (None, Some(_)) => {
                details.push("an action group in the code, requestable in the schema".into())
            }
            (Some(a), Some(b)) => {
                let ns = r.namespace();
                for (what, ours, theirs) in [
                    ("principal", &a.principals, &b.principals),
                    ("resource", &a.resources, &b.resources),
                ] {
                    for p in ours.iter().filter(|p| !theirs.contains(p)) {
                        details.push(format!(
                            "{what} `{}` is not in the schema's appliesTo [{}]",
                            names::relative(p, ns),
                            theirs
                                .iter()
                                .map(|t| names::relative(t, ns))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                    if mode == Mode::Exact {
                        for p in theirs.iter().filter(|p| !ours.contains(p)) {
                            details.push(format!(
                                "{what} `{}` is in the schema's appliesTo, not in the code",
                                names::relative(p, ns)
                            ));
                        }
                    }
                }
                match (code.resolve(&a.context), schema.resolve(&b.context)) {
                    (Type::Record(x), Type::Record(y)) => {
                        record_diff(&mut details, "context attribute", &x, &y, ns, mode, false)
                    }
                    (x, y) => details.push(format!(
                        "context: schema {}, code {}",
                        y.display_in(ns),
                        x.display_in(ns)
                    )),
                }
            }
        }
        out.extend(details.into_iter().map(|detail| Difference {
            subject: subject.clone(),
            detail,
        }));
    }

    for (name, ours) in code.common_types() {
        let (ns, _) = names::split(&name);
        match schema.common_type(&name) {
            Some(theirs) => {
                let (a, b) = (code.resolve(&ours.ty), schema.resolve(&theirs.ty));
                if !compatible(&a, &b) {
                    out.push(Difference {
                        subject: Subject::Common(name.clone()),
                        detail: format!("schema {}, code {}", b.display_in(ns), a.display_in(ns)),
                    });
                }
            }
            None if mode == Mode::Exact => out.push(Difference {
                subject: Subject::Common(name.clone()),
                detail: "in the code, not in the schema".into(),
            }),
            None => {}
        }
    }

    if mode == Mode::Exact {
        for (name, e) in schema.entity_types() {
            if code.entity_type(&name).is_none() && e.kind != EntityKind::External {
                out.push(Difference {
                    subject: Subject::Entity(name),
                    detail: "in the schema, not in the code".into(),
                });
            }
        }
        for (r, _) in schema.actions() {
            if code.action(&r).is_none() {
                out.push(Difference {
                    subject: Subject::Action(r),
                    detail: "in the schema, not in the code".into(),
                });
            }
        }
    }

    out.sort();
    out
}

/// Compares one entity declaration against another, returning human-readable details.
/// `partial` skips "missing attribute" reports (views that omit attributes on purpose).
pub fn entity_shape(
    ours: &EntityType,
    code: &Schema,
    theirs: &EntityType,
    schema: &Schema,
    mode: Mode,
    partial: bool,
) -> Vec<String> {
    let mut details = Vec::new();
    set_diff(
        &mut details,
        "parent type",
        &ours.member_of.iter().cloned().collect(),
        &theirs.member_of.iter().cloned().collect(),
        mode,
    );
    match (&ours.kind, &theirs.kind) {
        (EntityKind::Enum(a), EntityKind::Enum(b)) => {
            let (a, b): (BTreeSet<_>, BTreeSet<_>) =
                (a.iter().cloned().collect(), b.iter().cloned().collect());
            for id in a.difference(&b) {
                details.push(format!("enum id {id:?} is not in the schema"));
            }
            for id in b.difference(&a) {
                details.push(format!("enum id {id:?} is in the schema, not in the code"));
            }
        }
        (
            EntityKind::Standard { attrs: a, tags: ta },
            EntityKind::Standard { attrs: b, tags: tb },
        ) => {
            let ns = "";
            record_diff(
                &mut details,
                "attribute",
                &resolve_record(code, a),
                &resolve_record(schema, b),
                ns,
                mode,
                partial,
            );
            match (ta, tb) {
                (None, None) => {}
                (Some(t), None) => details.push(format!("tags {t}: the schema declares no tags")),
                (None, Some(t)) if mode == Mode::Exact => {
                    details.push(format!("the schema declares tags {t}, the code none"))
                }
                (None, Some(_)) => {}
                (Some(x), Some(y)) => {
                    let (x, y) = (code.resolve(x), schema.resolve(y));
                    if !compatible(&x, &y) {
                        details.push(format!("tags: schema {y}, code {x}"));
                    }
                }
            }
        }
        (a, b) => details.push(format!(
            "a {} entity type in the code, a {} one in the schema",
            kind_name(a),
            kind_name(b)
        )),
    }
    details
}

fn kind_name(k: &EntityKind) -> &'static str {
    match k {
        EntityKind::Standard { .. } => "standard",
        EntityKind::Enum(_) => "enumerated",
        EntityKind::External => "external",
    }
}

fn resolve_record(s: &Schema, r: &Record) -> Record {
    match s.resolve(&Type::Record(r.clone())) {
        Type::Record(r) => r,
        _ => unreachable!(),
    }
}

fn refs(v: &[ActionRef]) -> BTreeSet<String> {
    v.iter().map(ToString::to_string).collect()
}

fn set_diff(
    details: &mut Vec<String>,
    what: &str,
    ours: &BTreeSet<String>,
    theirs: &BTreeSet<String>,
    mode: Mode,
) {
    for x in ours.difference(theirs) {
        details.push(format!("{what} `{x}` is not in the schema"));
    }
    if mode == Mode::Exact {
        for x in theirs.difference(ours) {
            details.push(format!("{what} `{x}` is in the schema, not in the code"));
        }
    }
}

fn record_diff(
    details: &mut Vec<String>,
    what: &str,
    ours: &Record,
    theirs: &Record,
    ns: &str,
    mode: Mode,
    partial: bool,
) {
    for (k, a) in &ours.attrs {
        let key = names::attr_display(k);
        match theirs.attrs.get(k) {
            None => details.push(format!("{what} `{key}` is not in the schema")),
            Some(b) => {
                if !compatible(&a.ty, &b.ty) {
                    details.push(format!(
                        "{what} `{key}`: schema {}, code {}",
                        b.ty.display_in(ns),
                        a.ty.display_in(ns)
                    ));
                }
                match (a.required, b.required) {
                    (true, false) => details.push(format!(
                        "{what} `{key}`: optional in the schema, required in the code"
                    )),
                    (false, true) => details.push(format!(
                        "{what} `{key}`: required in the schema, optional in the code"
                    )),
                    _ => {}
                }
            }
        }
    }
    if partial {
        return;
    }
    for (k, b) in &theirs.attrs {
        if !ours.attrs.contains_key(k) && (b.required || mode == Mode::Exact) {
            let req = if b.required { "required" } else { "optional" };
            details.push(format!(
                "{what} `{}` ({req}, {}) is missing in the code",
                names::attr_display(k),
                b.ty.display_in(ns)
            ));
        }
    }
}

/// Structural type equality (common types already resolved); records compare attribute by attribute.
fn compatible(a: &Type, b: &Type) -> bool {
    match (a, b) {
        (Type::Set(x), Type::Set(y)) => compatible(x, y),
        (Type::Record(x), Type::Record(y)) => {
            x.attrs.len() == y.attrs.len()
                && x.attrs.iter().all(|(k, xa)| {
                    y.attrs
                        .get(k)
                        .is_some_and(|ya| xa.required == ya.required && compatible(&xa.ty, &ya.ty))
                })
        }
        (x, y) => x == y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, AppliesTo, Attr};

    fn user(attrs: &[(&str, Type, bool)]) -> Schema {
        let mut s = Schema::default();
        let mut r = Record::default();
        for (k, t, req) in attrs {
            r.attrs.insert(
                (*k).into(),
                Attr {
                    ty: t.clone(),
                    required: *req,
                    doc: None,
                },
            );
        }
        s.namespace_mut("App")
            .entity_types
            .insert("User".into(), EntityType::standard(r));
        s
    }

    #[test]
    fn attribute_differences() {
        let schema = user(&[
            ("jobLevel", Type::Long, true),
            ("manager", Type::Entity("App::User".into()), false),
        ]);
        let code = user(&[
            ("jobLevel", Type::String, true),
            ("manager", Type::Entity("App::User".into()), true),
        ]);
        let d: Vec<String> = diff(&code, &schema, Mode::Subset)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            d,
            [
                "entity App::User: attribute `jobLevel`: schema Long, code String",
                "entity App::User: attribute `manager`: optional in the schema, required in the code",
            ]
        );
        assert!(diff(&schema, &schema, Mode::Exact).is_empty());
    }

    #[test]
    fn applies_to() {
        let mut schema = user(&[]);
        let mut code = user(&[]);
        for (s, p) in [
            (&mut schema, vec!["App::User"]),
            (&mut code, vec!["App::User", "App::Admin"]),
        ] {
            s.namespace_mut("App").actions.insert(
                "view".into(),
                Action {
                    member_of: vec![],
                    applies_to: Some(AppliesTo {
                        principals: p.into_iter().map(String::from).collect(),
                        resources: vec!["App::User".into()],
                        context: Type::Record(Record::default()),
                    }),
                    doc: None,
                    external: false,
                },
            );
        }
        let d: Vec<String> = diff(&code, &schema, Mode::Subset)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            d,
            [
                "action App::Action::\"view\": principal `Admin` is not in the schema's appliesTo [User]"
            ]
        );
    }
}
