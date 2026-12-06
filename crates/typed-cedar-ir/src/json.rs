//! Conversion between the model and Cedar's JSON schema format.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::{
    Action, ActionRef, AppliesTo, Attr, CommonType, EntityKind, EntityType, Namespace, Record,
    Schema, Type, names,
};

/// A JSON schema the model can't represent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonError(pub String);

impl std::fmt::Display for JsonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "unsupported JSON schema: {}", self.0)
    }
}

impl std::error::Error for JsonError {}

fn err<T>(msg: impl Into<String>) -> Result<T, JsonError> {
    Err(JsonError(msg.into()))
}

const PRIMITIVES: [(&str, Type); 4] = [
    ("String", Type::String),
    ("Long", Type::Long),
    ("Bool", Type::Bool),
    ("Boolean", Type::Bool),
];

impl Schema {
    /// Parses a Cedar JSON schema. Best used on Cedar's "JSON with resolved types" export
    /// (`schema_str_to_json_with_resolved_types`), but plain JSON schemas work too: unqualified
    /// names are resolved like Cedar does (the current namespace first, then the empty one).
    pub fn from_json(value: &Value) -> Result<Self, JsonError> {
        let Some(obj) = value.as_object() else {
            return err("the schema must be a JSON object");
        };

        // Pass 1: which names exist, for resolving unqualified references.
        let mut decls = Decls::default();
        for (ns, body) in obj {
            for (key, set) in [
                ("commonTypes", &mut decls.common),
                ("entityTypes", &mut decls.entity),
            ] {
                if let Some(m) = body.get(key).and_then(Value::as_object) {
                    set.extend(m.keys().map(|k| names::join(ns, k)));
                }
            }
        }

        let mut schema = Schema::default();
        for (ns, body) in obj {
            let cx = Cx { ns, decls: &decls };
            let mut out = Namespace::default();
            if let Some(m) = body.get("commonTypes").and_then(Value::as_object) {
                for (name, v) in m {
                    out.common_types.insert(
                        name.clone(),
                        CommonType {
                            ty: cx.ty(v)?,
                            doc: doc_of(v),
                        },
                    );
                }
            }
            if let Some(m) = body.get("entityTypes").and_then(Value::as_object) {
                for (name, v) in m {
                    out.entity_types.insert(name.clone(), cx.entity(name, v)?);
                }
            }
            if let Some(m) = body.get("actions").and_then(Value::as_object) {
                for (id, v) in m {
                    out.actions.insert(id.clone(), cx.action(v)?);
                }
            }
            schema.namespaces.insert(ns.clone(), out);
        }

        // Entity shapes given as common type references are inlined (the model stores records).
        let resolved = schema.clone();
        for ns in schema.namespaces.values_mut() {
            for e in ns.entity_types.values_mut() {
                if let EntityKind::Standard { attrs, .. } = &mut e.kind
                    && let Some(Type::Common(name)) = attrs.attrs.get(SHAPE_REF).map(|a| &a.ty)
                {
                    match resolved.resolve(&Type::Common(name.clone())) {
                        Type::Record(r) => *attrs = r,
                        _ => return err(format!("entity shape `{name}` is not a record")),
                    }
                }
            }
        }
        Ok(schema)
    }

    /// Renders the model in Cedar's JSON schema format, with fully qualified names.
    pub fn to_json(&self) -> Value {
        let mut out = Map::new();
        for (ns, n) in &self.namespaces {
            let mut body = Map::new();
            let common: Map<String, Value> = n
                .common_types
                .iter()
                .map(|(k, c)| (k.clone(), with_doc(type_json(&c.ty), &c.doc)))
                .collect();
            let entities: Map<String, Value> = n
                .entity_types
                .iter()
                .map(|(k, e)| (k.clone(), entity_json(e)))
                .collect();
            let actions: Map<String, Value> = n
                .actions
                .iter()
                .map(|(k, a)| (k.clone(), action_json(ns, a)))
                .collect();
            body.insert("commonTypes".into(), Value::Object(common));
            body.insert("entityTypes".into(), Value::Object(entities));
            body.insert("actions".into(), Value::Object(actions));
            out.insert(ns.clone(), Value::Object(body));
        }
        Value::Object(out)
    }
}

/// Marker attribute used while parsing an entity whose shape is a common type reference.
const SHAPE_REF: &str = "\u{0}shape";

#[derive(Default)]
struct Decls {
    common: std::collections::BTreeSet<String>,
    entity: std::collections::BTreeSet<String>,
}

struct Cx<'a> {
    ns: &'a str,
    decls: &'a Decls,
}

impl Cx<'_> {
    /// Resolves a possibly unqualified name against a set of declared names.
    fn qualify(&self, name: &str, set: &std::collections::BTreeSet<String>) -> Option<String> {
        if name.contains("::") {
            return set.contains(name).then(|| name.to_owned());
        }
        let local = names::join(self.ns, name);
        if set.contains(&local) {
            Some(local)
        } else if set.contains(name) {
            Some(name.to_owned())
        } else {
            None
        }
    }

    fn entity_name(&self, name: &str) -> String {
        self.qualify(name, &self.decls.entity).unwrap_or_else(|| {
            // Undeclared (e.g. owned by another fragment): qualify into the current namespace
            // unless it already is qualified.
            if name.contains("::") {
                name.to_owned()
            } else {
                names::join(self.ns, name)
            }
        })
    }

    fn ty(&self, v: &Value) -> Result<Type, JsonError> {
        let Some(t) = v.get("type").and_then(Value::as_str) else {
            return err(format!("a type needs a \"type\" field: {v}"));
        };
        let name_field = || v.get("name").and_then(Value::as_str);
        Ok(match t {
            "Set" => match v.get("element") {
                Some(e) => Type::Set(Box::new(self.ty(e)?)),
                None => return err("a Set type needs an \"element\""),
            },
            "Entity" => match name_field() {
                Some(n) => Type::Entity(self.entity_name(n)),
                None => return err("an Entity type needs a \"name\""),
            },
            "Extension" => match name_field() {
                Some(n) => Type::Extension(n.to_owned()),
                None => return err("an Extension type needs a \"name\""),
            },
            "Record" => Type::Record(self.record(v)?),
            "EntityOrCommon" => match name_field() {
                Some(n) => self.named(n),
                None => return err("an EntityOrCommon type needs a \"name\""),
            },
            other => self.named(other),
        })
    }

    /// A bare type name: a primitive, an extension, a common type or an entity type.
    fn named(&self, name: &str) -> Type {
        let bare = name.strip_prefix("__cedar::");
        if let Some(common) = bare
            .is_none()
            .then(|| self.qualify(name, &self.decls.common))
            .flatten()
        {
            return Type::Common(common);
        }
        let n = bare.unwrap_or(name);
        if let Some((_, t)) = PRIMITIVES.iter().find(|(p, _)| *p == n) {
            return t.clone();
        }
        if crate::EXTENSION_TYPES.contains(&n) {
            return Type::Extension(n.to_owned());
        }
        if let Some(e) = self.qualify(name, &self.decls.entity) {
            return Type::Entity(e);
        }
        Type::Common(if name.contains("::") {
            name.to_owned()
        } else {
            names::join(self.ns, name)
        })
    }

    fn record(&self, v: &Value) -> Result<Record, JsonError> {
        let mut attrs = BTreeMap::new();
        if let Some(m) = v.get("attributes").and_then(Value::as_object) {
            for (k, a) in m {
                let required = a.get("required").and_then(Value::as_bool).unwrap_or(true);
                attrs.insert(
                    k.clone(),
                    Attr {
                        ty: self.ty(a)?,
                        required,
                        doc: doc_of(a),
                    },
                );
            }
        }
        Ok(Record { attrs })
    }

    fn entity(&self, name: &str, v: &Value) -> Result<EntityType, JsonError> {
        let member_of = v
            .get("memberOfTypes")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|n| self.entity_name(n))
                    .collect()
            })
            .unwrap_or_default();
        let doc = doc_of(v);
        if v.get("external").and_then(Value::as_bool) == Some(true) {
            return Ok(EntityType {
                member_of,
                kind: EntityKind::External,
                doc,
            });
        }
        if let Some(ids) = v.get("enum").and_then(Value::as_array) {
            let ids = ids
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            return Ok(EntityType {
                member_of,
                kind: EntityKind::Enum(ids),
                doc,
            });
        }
        let attrs = match v.get("shape") {
            None => Record::default(),
            Some(shape) => match self.ty(shape)? {
                Type::Record(r) => r,
                Type::Common(c) => Record {
                    attrs: [(SHAPE_REF.to_owned(), Attr::required(Type::Common(c)))].into(),
                },
                other => {
                    return err(format!(
                        "the shape of entity `{name}` is `{other}`, not a record"
                    ));
                }
            },
        };
        let tags = v.get("tags").map(|t| self.ty(t)).transpose()?;
        Ok(EntityType {
            member_of,
            kind: EntityKind::Standard { attrs, tags },
            doc,
        })
    }

    fn action(&self, v: &Value) -> Result<Action, JsonError> {
        let member_of = v
            .get("memberOf")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|m| {
                        let id = m.get("id")?.as_str()?.to_owned();
                        let ty = match m.get("type").and_then(Value::as_str) {
                            Some(t) if t.contains("::") || self.ns.is_empty() => t.to_owned(),
                            Some(t) => names::join(self.ns, t),
                            None => names::join(self.ns, "Action"),
                        };
                        Some(ActionRef { ty, id })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let external = v.get("external").and_then(Value::as_bool) == Some(true);
        let applies_to = match v.get("appliesTo") {
            None => None,
            Some(at) => {
                let list = |k: &str| -> Vec<String> {
                    at.get(k)
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(|n| self.entity_name(n))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                let principals = list("principalTypes");
                let resources = list("resourceTypes");
                let context = match at.get("context") {
                    Some(c) => self.ty(c)?,
                    None => Type::Record(Record::default()),
                };
                if principals.is_empty() && resources.is_empty() {
                    None
                } else {
                    Some(AppliesTo {
                        principals,
                        resources,
                        context,
                    })
                }
            }
        };
        Ok(Action {
            member_of,
            applies_to,
            doc: doc_of(v),
            external,
        })
    }
}

fn doc_of(v: &Value) -> Option<String> {
    v.get("annotations")?
        .get("doc")?
        .as_str()
        .map(str::to_owned)
}

fn with_doc(mut v: Value, doc: &Option<String>) -> Value {
    if let (Some(d), Some(obj)) = (doc, v.as_object_mut()) {
        obj.insert("annotations".into(), json!({ "doc": d }));
    }
    v
}

fn type_json(t: &Type) -> Value {
    match t {
        Type::String => json!({ "type": "String" }),
        Type::Long => json!({ "type": "Long" }),
        Type::Bool => json!({ "type": "Boolean" }),
        Type::Set(e) => json!({ "type": "Set", "element": type_json(e) }),
        Type::Entity(n) => json!({ "type": "Entity", "name": n }),
        Type::Extension(n) => json!({ "type": "Extension", "name": n }),
        Type::Record(r) => record_json(r),
        Type::Common(n) => json!({ "type": n }),
    }
}

fn record_json(r: &Record) -> Value {
    let attrs: Map<String, Value> = r
        .attrs
        .iter()
        .map(|(k, a)| {
            let mut v = type_json(&a.ty);
            if !a.required {
                v["required"] = Value::Bool(false);
            }
            (k.clone(), with_doc(v, &a.doc))
        })
        .collect();
    json!({ "type": "Record", "attributes": attrs })
}

fn entity_json(e: &EntityType) -> Value {
    let mut v = Map::new();
    if !e.member_of.is_empty() {
        v.insert("memberOfTypes".into(), json!(e.member_of));
    }
    match &e.kind {
        EntityKind::External => {
            v.insert("external".into(), Value::Bool(true));
        }
        EntityKind::Enum(ids) => {
            v.insert("enum".into(), json!(ids));
        }
        EntityKind::Standard { attrs, tags } => {
            if !attrs.is_empty() {
                v.insert("shape".into(), record_json(attrs));
            }
            if let Some(t) = tags {
                v.insert("tags".into(), type_json(t));
            }
        }
    }
    with_doc(Value::Object(v), &e.doc)
}

fn action_json(ns: &str, a: &Action) -> Value {
    let mut v = Map::new();
    if !a.member_of.is_empty() {
        let parents: Vec<Value> = a
            .member_of
            .iter()
            .map(|r| {
                if r.ty == names::join(ns, "Action") {
                    json!({ "id": r.id })
                } else {
                    json!({ "id": r.id, "type": r.ty })
                }
            })
            .collect();
        v.insert("memberOf".into(), Value::Array(parents));
    }
    if a.external {
        v.insert("external".into(), Value::Bool(true));
    } else if let Some(at) = &a.applies_to {
        let mut applies = Map::new();
        applies.insert("principalTypes".into(), json!(at.principals));
        applies.insert("resourceTypes".into(), json!(at.resources));
        let empty = matches!(&at.context, Type::Record(r) if r.is_empty());
        if !empty {
            applies.insert("context".into(), type_json(&at.context));
        }
        v.insert("appliesTo".into(), Value::Object(applies));
    }
    with_doc(Value::Object(v), &a.doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let src = json!({
            "": { "commonTypes": { "Top": { "type": "Record", "attributes": { "a": { "type": "Long" } } } },
                  "entityTypes": { "Root": {} }, "actions": {} },
            "PhotoApp": {
                "commonTypes": { "RequestInfo": { "type": "Record", "attributes": {
                    "mfa": { "type": "Bool" }, "sourceIp": { "type": "ipaddr" } },
                    "annotations": { "doc": "req" } } },
                "entityTypes": {
                    "User": { "memberOfTypes": ["PhotoApp::UserGroup"], "shape": { "type": "Record", "attributes": {
                        "department": { "type": "__cedar::String" },
                        "info": { "type": "PhotoApp::RequestInfo" },
                        "manager": { "type": "Entity", "name": "PhotoApp::User", "required": false },
                        "top": { "type": "Top" },
                        "s": { "type": "Set", "element": { "type": "Entity", "name": "Root" } } } },
                        "tags": { "type": "__cedar::String" } },
                    "UserGroup": {},
                    "Tenant": { "external": true },
                    "Visibility": { "enum": ["public", "private"] }
                },
                "actions": {
                    "readOnly": { "appliesTo": { "principalTypes": [], "resourceTypes": [] } },
                    "edit": { "memberOf": [{ "id": "readOnly", "type": "PhotoApp::Action" }],
                              "appliesTo": { "principalTypes": ["PhotoApp::User"], "resourceTypes": ["Root"],
                                             "context": { "type": "PhotoApp::RequestInfo" } } }
                }
            }
        });
        let s = Schema::from_json(&src).unwrap();
        let user = s.entity_type("PhotoApp::User").unwrap();
        let attrs = user.attrs().unwrap();
        assert_eq!(attrs.attrs["department"].ty, Type::String);
        assert_eq!(
            attrs.attrs["info"].ty,
            Type::Common("PhotoApp::RequestInfo".into())
        );
        assert_eq!(attrs.attrs["top"].ty, Type::Common("Top".into()));
        assert!(!attrs.attrs["manager"].required);
        assert_eq!(user.tags(), Some(&Type::String));
        assert!(
            s.action(&ActionRef::new("PhotoApp", "readOnly"))
                .unwrap()
                .applies_to
                .is_none()
        );
        assert_eq!(
            s.action(&ActionRef::new("PhotoApp", "edit"))
                .unwrap()
                .member_of,
            [ActionRef::new("PhotoApp", "readOnly")]
        );
        let again = Schema::from_json(&s.to_json()).unwrap();
        assert_eq!(s, again);
    }
}
