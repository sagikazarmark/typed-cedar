//! Rust names for a schema's declarations, shared by code generation and the compile-time checks.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{ActionRef, Schema, names};

/// Rust paths (relative to the generated schema module) of every declaration.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Names {
    /// Namespace -> module path segments.
    pub modules: BTreeMap<String, Vec<String>>,
    /// Entity type full name -> path (`photo_app::User`).
    pub entities: BTreeMap<String, String>,
    /// Common type full name -> path.
    pub commons: BTreeMap<String, String>,
    /// Action (`PhotoApp::Action::"viewPhoto"`) -> path.
    pub actions: BTreeMap<String, String>,
    /// Action group -> path (also in `actions`).
    pub action_sets: BTreeMap<String, String>,
}

impl Names {
    /// Computes names; `module_overrides` maps namespaces to module names (`PhotoApp` -> `photos`).
    pub fn compute(schema: &Schema, module_overrides: &BTreeMap<String, String>) -> Self {
        let mut out = Names::default();
        for (ns, n) in &schema.namespaces {
            let module = match module_overrides.get(ns) {
                Some(m) => m.split("::").map(str::to_owned).collect(),
                None => names::namespace_module(ns),
            };
            let prefix = if module.is_empty() {
                String::new()
            } else {
                format!("{}::", module.join("::"))
            };
            let mut used = std::collections::BTreeSet::new();
            let mut unique = |base: String| -> String {
                let mut candidate = base.clone();
                let mut i = 2;
                while !used.insert(candidate.clone()) {
                    candidate = format!("{base}{i}");
                    i += 1;
                }
                candidate
            };
            for base in n.entity_types.keys() {
                out.entities.insert(
                    names::join(ns, base),
                    format!("{prefix}{}", unique(names::type_ident(base))),
                );
            }
            for base in n.common_types.keys() {
                out.commons.insert(
                    names::join(ns, base),
                    format!("{prefix}{}", unique(names::type_ident(base))),
                );
            }
            for id in n.actions.keys() {
                let r = ActionRef::new(ns, id);
                out.actions.insert(
                    r.to_string(),
                    format!("{prefix}{}", unique(names::action_ident(id))),
                );
            }
            out.action_sets.insert(
                ns.clone(),
                format!("{prefix}{}", unique("Actions".to_owned())),
            );
            out.modules.insert(ns.clone(), module);
        }
        out
    }

    /// The identifier part of a path.
    pub fn ident(path: &str) -> &str {
        path.rsplit("::").next().unwrap_or(path)
    }
}

/// What the compile-time checks receive: the schema and the Rust names.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hybrid {
    pub schema: Schema,
    pub names: Names,
}

impl Hybrid {
    /// Finds the entity types whose Rust path ends with `segments` (`["User"]`,
    /// `["photo_app", "User"]`).
    pub fn find_entities(&self, segments: &[String]) -> Vec<(&str, &str)> {
        find(&self.names.entities, segments)
    }

    pub fn find_commons(&self, segments: &[String]) -> Vec<(&str, &str)> {
        find(&self.names.commons, segments)
    }
}

fn find<'a>(map: &'a BTreeMap<String, String>, segments: &[String]) -> Vec<(&'a str, &'a str)> {
    map.iter()
        .filter(|(_, path)| {
            // Aligned at the end: `User`, `photo_app::User` and `schema::photo_app::User` all
            // name `photo_app::User` (prefixes outside the schema module are the caller's).
            path.split("::")
                .collect::<Vec<_>>()
                .iter()
                .rev()
                .zip(segments.iter().rev())
                .all(|(a, b)| *a == b)
        })
        .map(|(n, p)| (n.as_str(), p.as_str()))
        .collect()
}
