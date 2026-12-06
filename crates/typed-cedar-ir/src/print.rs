//! Cedar schema syntax: readable output with names relative to their namespace and bare
//! primitive types (Cedar's own printer qualifies everything: `__cedar::String`).

use std::fmt::Write;

use crate::{Action, ActionRef, Attr, EntityKind, Namespace, Record, Schema, Type, names};

impl Schema {
    /// Renders the schema in Cedar syntax. Declarations are sorted; the empty namespace comes
    /// first, without a `namespace` block.
    pub fn to_cedarschema(&self) -> String {
        let mut out = String::new();
        for (ns, n) in &self.namespaces {
            if !out.is_empty() {
                out.push('\n');
            }
            let p = Printer { ns, n };
            if ns.is_empty() {
                p.decls(&mut out, "");
            } else {
                let _ = writeln!(out, "namespace {ns} {{");
                p.decls(&mut out, "  ");
                out.push_str("}\n");
            }
        }
        out
    }
}

struct Printer<'a> {
    ns: &'a str,
    n: &'a Namespace,
}

fn string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn doc(out: &mut String, indent: &str, doc: Option<&String>) {
    if let Some(d) = doc {
        let _ = writeln!(out, "{indent}@doc({})", string(d));
    }
}

impl Printer<'_> {
    fn decls(&self, out: &mut String, indent: &str) {
        let mut first = true;
        let mut gap = |out: &mut String| {
            if !std::mem::take(&mut first) {
                out.push('\n');
            }
        };
        for (name, c) in &self.n.common_types {
            gap(out);
            doc(out, indent, c.doc.as_ref());
            let _ = writeln!(out, "{indent}type {name} = {};", self.ty(&c.ty, indent));
        }
        for (name, e) in &self.n.entity_types {
            gap(out);
            doc(out, indent, e.doc.as_ref());
            let parents = self.entity_list(&e.member_of);
            let parents = if e.member_of.is_empty() {
                String::new()
            } else {
                format!(" in {parents}")
            };
            match &e.kind {
                EntityKind::Standard { attrs, tags } => {
                    let _ = write!(out, "{indent}entity {name}{parents}");
                    if !attrs.attrs.is_empty() {
                        let _ = write!(out, " {}", self.record(attrs, indent));
                    }
                    if let Some(t) = tags {
                        let _ = write!(out, " tags {}", self.ty(t, indent));
                    }
                    out.push_str(";\n");
                }
                EntityKind::Enum(ids) => {
                    let ids: Vec<String> = ids.iter().map(|i| string(i)).collect();
                    let _ = writeln!(out, "{indent}entity {name} enum [{}];", ids.join(", "));
                }
                EntityKind::External => {
                    let _ = writeln!(out, "{indent}external entity {name}{parents};");
                }
            }
        }
        for (id, a) in &self.n.actions {
            gap(out);
            self.action(out, indent, id, a);
        }
    }

    fn action(&self, out: &mut String, indent: &str, id: &str, a: &Action) {
        doc(out, indent, a.doc.as_ref());
        let external = if a.external { "external " } else { "" };
        let _ = write!(out, "{indent}{external}action {}", string(id));
        if !a.member_of.is_empty() {
            let parents: Vec<String> = a.member_of.iter().map(|r| self.action_ref(r)).collect();
            let _ = write!(out, " in [{}]", parents.join(", "));
        }
        if let Some(applies) = &a.applies_to {
            let inner = format!("{indent}  ");
            let mut parts = Vec::new();
            if !applies.principals.is_empty() {
                parts.push(format!(
                    "{inner}principal: {}",
                    self.entity_list(&applies.principals)
                ));
            }
            if !applies.resources.is_empty() {
                parts.push(format!(
                    "{inner}resource: {}",
                    self.entity_list(&applies.resources)
                ));
            }
            let empty_context = matches!(&applies.context, Type::Record(r) if r.attrs.is_empty());
            if !empty_context {
                parts.push(format!(
                    "{inner}context: {}",
                    self.ty(&applies.context, &inner)
                ));
            }
            if !parts.is_empty() {
                let _ = write!(out, " appliesTo {{\n{}\n{indent}}}", parts.join(",\n"));
            }
        }
        out.push_str(";\n");
    }

    fn action_ref(&self, r: &ActionRef) -> String {
        if r.namespace() == self.ns {
            string(&r.id)
        } else {
            format!("{}::{}", r.ty, string(&r.id))
        }
    }

    fn entity_list(&self, names: &[String]) -> String {
        let names: Vec<&str> = names.iter().map(|n| self.name(n)).collect();
        format!("[{}]", names.join(", "))
    }

    /// A type or entity name relative to the current namespace. Names in the current namespace
    /// resolve first, so the basename is unambiguous there.
    fn name<'a>(&self, full: &'a str) -> &'a str {
        names::relative(full, self.ns)
    }

    /// Whether the current namespace declares `base` (shadowing an extension type name).
    fn declares(&self, base: &str) -> bool {
        self.n.entity_types.contains_key(base) || self.n.common_types.contains_key(base)
    }

    fn ty(&self, t: &Type, indent: &str) -> String {
        match t {
            Type::String => "String".into(),
            Type::Long => "Long".into(),
            Type::Bool => "Bool".into(),
            Type::Set(e) => format!("Set<{}>", self.ty(e, indent)),
            Type::Entity(n) | Type::Common(n) => self.name(n).to_owned(),
            Type::Extension(e) if self.declares(e) => format!("__cedar::{e}"),
            Type::Extension(e) => e.clone(),
            Type::Record(r) => self.record(r, indent),
        }
    }

    fn record(&self, r: &Record, indent: &str) -> String {
        if r.attrs.is_empty() {
            return "{}".into();
        }
        let inner = format!("{indent}  ");
        let mut out = String::from("{\n");
        let count = r.attrs.len();
        for (
            i,
            (
                name,
                Attr {
                    ty,
                    required,
                    doc: d,
                },
            ),
        ) in r.attrs.iter().enumerate()
        {
            doc(&mut out, &inner, d.as_ref());
            let opt = if *required { "" } else { "?" };
            let comma = if i + 1 < count { "," } else { "" };
            let _ = writeln!(
                out,
                "{inner}{}{opt}: {}{comma}",
                names::attr_display(name),
                self.ty(ty, &inner)
            );
        }
        out.push_str(indent);
        out.push('}');
        out
    }
}
