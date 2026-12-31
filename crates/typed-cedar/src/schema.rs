//! Code-first schema generation.

use std::{
    any::type_name,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt,
};

use cedar_policy::{Entity, SchemaFragment};
use typed_cedar_ir as ir;

use crate::{
    DescribeAction, DescribeActionGroup, DescribeActionSet, DescribeEntity, DescribeRecord,
    DescribeView, EntityType, kinds::Kind,
};

/// Collects schema declarations by walking from roots. Derives call into it; you normally use
/// [`SchemaBuilder`] instead.
#[derive(Default)]
pub struct SchemaGen {
    ir: ir::Schema,
    visited: HashSet<&'static str>,
    /// Which Rust type declared each Cedar declaration (`"entity PhotoApp::User"` -> type).
    origins: HashMap<String, &'static str>,
    externals: BTreeSet<&'static str>,
    errors: Vec<String>,
    views: Vec<View>,
}

/// The shape a view struct (`#[cedar(entity = X)]`) produces.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct View {
    pub rust: &'static str,
    pub entity: String,
    pub decl: ir::EntityType,
    pub partial: bool,
}

impl SchemaGen {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers entity type `E` (once) and returns its name.
    pub fn entity<E: DescribeEntity>(&mut self) -> String {
        if self.externals.contains(E::TYPE_NAME) {
            self.__declare_external::<E>();
        } else if self.visited.insert(type_name::<E>()) {
            E::__describe(self);
        }
        E::TYPE_NAME.to_owned()
    }

    /// Registers action `A` (once), with its parents and everything it references.
    pub fn action<A: DescribeAction>(&mut self) {
        if self.visited.insert(type_name::<A>()) {
            A::__describe(self);
        }
    }

    /// Registers action group `G` (once).
    pub fn action_group<G: DescribeActionGroup>(&mut self) {
        if self.visited.insert(type_name::<G>()) {
            G::__describe(self);
        }
    }

    /// Registers every action of set `S`.
    pub fn action_set<S: DescribeActionSet>(&mut self) {
        S::__describe(self);
    }

    /// The type of record `R`, registering it if it is a common type.
    pub fn record<R: DescribeRecord + ?Sized>(&mut self) -> ir::Type {
        R::__describe(self)
    }

    /// The Cedar type of kind `K`, registering what it references.
    pub fn kind<K: Kind>(&mut self) -> ir::Type {
        K::__describe(self)
    }

    /// Registers the shape of view `V`, for comparing it against a schema.
    pub fn view<V: DescribeView>(&mut self) {
        if self.visited.insert(type_name::<V>()) {
            let view = V::__view(self);
            self.views.push(view);
        }
    }

    /// The declarations collected so far.
    pub fn ir(&self) -> &ir::Schema {
        &self.ir
    }

    /// The views collected so far.
    #[doc(hidden)]
    pub fn views(&self) -> &[View] {
        &self.views
    }

    /// The Rust type that declared a Cedar declaration (`"entity PhotoApp::User"`).
    #[doc(hidden)]
    pub fn origin(&self, key: &str) -> Option<&'static str> {
        self.origins.get(key).copied()
    }

    /// Marks a Rust type as visited; true the first time.
    #[doc(hidden)]
    pub fn __visit(&mut self, rust: &'static str) -> bool {
        self.visited.insert(rust)
    }

    #[doc(hidden)]
    pub fn __declare_external<E: EntityType>(&mut self) {
        self.externals.insert(E::TYPE_NAME);
        if self.visited.insert(type_name::<E>()) {
            self.__define_entity(
                type_name::<E>(),
                E::TYPE_NAME,
                ir::EntityType {
                    member_of: Vec::new(),
                    kind: ir::EntityKind::External,
                    doc: None,
                },
            );
        }
    }

    fn claim(&mut self, key: String, rust: &'static str) -> bool {
        match self.origins.get(&key) {
            Some(existing) if *existing != rust => {
                self.errors.push(format!(
                    "{key} is defined by both `{existing}` and `{rust}`"
                ));
                false
            }
            Some(_) => false,
            None => {
                self.origins.insert(key, rust);
                true
            }
        }
    }

    #[doc(hidden)]
    pub fn __define_entity(&mut self, rust: &'static str, name: &str, decl: ir::EntityType) {
        if self.claim(format!("entity {name}"), rust) {
            let (ns, base) = ir::names::split(name);
            self.ir
                .namespace_mut(ns)
                .entity_types
                .insert(base.to_owned(), decl);
        }
    }

    #[doc(hidden)]
    pub fn __define_common(
        &mut self,
        rust: &'static str,
        name: &str,
        ty: ir::Type,
        doc: Option<String>,
    ) {
        if self.claim(format!("type {name}"), rust) {
            let (ns, base) = ir::names::split(name);
            self.ir
                .namespace_mut(ns)
                .common_types
                .insert(base.to_owned(), ir::CommonType { ty, doc });
        }
    }

    #[doc(hidden)]
    pub fn __define_action(
        &mut self,
        rust: &'static str,
        namespace: &str,
        id: &str,
        decl: ir::Action,
    ) {
        let r = ir::ActionRef::new(namespace, id);
        if self.claim(format!("action {r}"), rust) {
            self.ir
                .namespace_mut(namespace)
                .actions
                .insert(id.to_owned(), decl);
        }
    }

    #[doc(hidden)]
    pub fn __error(&mut self, msg: String) {
        self.errors.push(msg);
    }

    /// Final checks; the collected declarations, or every problem found.
    fn finish(self) -> Result<Generated, SchemaError> {
        let mut errors = self.errors;
        // Cedar RFC 70: a namespaced declaration may not shadow one in the empty namespace.
        if let Some(root) = self.ir.namespaces.get("") {
            for (ns, n) in self.ir.namespaces.iter().filter(|(ns, _)| !ns.is_empty()) {
                for base in n.entity_types.keys().chain(n.common_types.keys()) {
                    if root.entity_types.contains_key(base) || root.common_types.contains_key(base)
                    {
                        let full = ir::names::join(ns, base);
                        let rust = |k: &str| self.origins.get(k).copied().unwrap_or("?");
                        let theirs = if root.entity_types.contains_key(base) {
                            format!("entity {base}")
                        } else {
                            format!("type {base}")
                        };
                        let ours = if n.entity_types.contains_key(base) {
                            format!("entity {full}")
                        } else {
                            format!("type {full}")
                        };
                        errors.push(format!(
                            "{full} (`{}`) shadows {base} in the empty namespace (`{}`), which Cedar forbids",
                            rust(&ours),
                            rust(&theirs)
                        ));
                    }
                }
            }
        }
        if errors.is_empty() {
            Ok(Generated {
                ir: self.ir,
                views: self.views,
                origins: self.origins,
            })
        } else {
            Err(SchemaError {
                messages: errors,
                source: None,
            })
        }
    }
}

/// Builds a schema fragment from roots: actions, action sets and entity types.
///
/// Roots pull in everything they reference: principals, resources, contexts, attribute types,
/// parents, common types and action groups.
///
/// ```ignore
/// let fragment = SchemaBuilder::new()
///     .action_set::<PhotoAction>()
///     .entity::<AuditLog>()
///     .build()?;
/// println!("{}", fragment.to_cedarschema()?);
/// ```
#[derive(Clone, Default)]
pub struct SchemaBuilder {
    roots: Vec<Root>,
}

#[derive(Clone)]
enum Root {
    Visit(fn(&mut SchemaGen)),
    External(fn(&mut SchemaGen)),
    Merge(SchemaBuilder),
}

impl fmt::Debug for SchemaBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SchemaBuilder")
            .field("roots", &self.roots.len())
            .finish()
    }
}

impl SchemaBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an action as a root.
    pub fn action<A: DescribeAction>(mut self) -> Self {
        self.roots.push(Root::Visit(|g| g.action::<A>()));
        self
    }

    /// Adds every action of a set as a root.
    pub fn action_set<S: DescribeActionSet>(mut self) -> Self {
        self.roots.push(Root::Visit(|g| g.action_set::<S>()));
        self
    }

    /// Adds an action group as a root (groups are otherwise reached through their members).
    pub fn action_group<G: DescribeActionGroup>(mut self) -> Self {
        self.roots.push(Root::Visit(|g| g.action_group::<G>()));
        self
    }

    /// Adds an entity type that no action reaches.
    pub fn entity<E: DescribeEntity>(mut self) -> Self {
        self.roots.push(Root::Visit(|g| {
            g.entity::<E>();
        }));
        self
    }

    /// Adds a common type that nothing references.
    pub fn common_type<R: DescribeRecord>(mut self) -> Self {
        self.roots.push(Root::Visit(|g| {
            g.record::<R>();
        }));
        self
    }

    /// Declares an entity type `external` (Cedar RFC 116): another fragment owns its definition.
    /// It is emitted as `external entity Name;` and its attributes aren't followed.
    pub fn external<E: EntityType>(mut self) -> Self {
        self.roots
            .push(Root::External(|g| g.__declare_external::<E>()));
        self
    }

    /// Adds a view struct (`#[cedar(entity = X)]`), so conformance tests compare it too. Views
    /// don't change the generated schema.
    pub fn view<V: DescribeView>(mut self) -> Self {
        self.roots.push(Root::Visit(|g| g.view::<V>()));
        self
    }

    /// Adds another builder's roots.
    pub fn merge(mut self, other: SchemaBuilder) -> Self {
        self.roots.push(Root::Merge(other));
        self
    }

    fn run(&self, g: &mut SchemaGen, externals: bool) {
        for root in &self.roots {
            match (root, externals) {
                (Root::External(f), true) | (Root::Visit(f), false) => f(g),
                (Root::Merge(b), _) => b.run(g, externals),
                _ => {}
            }
        }
    }

    /// Runs the roots.
    #[doc(hidden)]
    pub fn generate(&self) -> SchemaGen {
        let mut g = SchemaGen::new();
        self.run(&mut g, true);
        self.run(&mut g, false);
        g
    }

    /// The collected declarations, views and declaration origins.
    #[doc(hidden)]
    pub fn to_ir(&self) -> Result<Generated, SchemaError> {
        self.generate().finish()
    }

    /// Builds the schema fragment.
    pub fn build(&self) -> Result<SchemaFragment, SchemaError> {
        fragment_from_ir(&self.to_ir()?.ir)
    }

    /// Builds a complete schema (ready for [`Authorizer::new`](crate::Authorizer::new)).
    pub fn build_schema(&self) -> Result<cedar_policy::Schema, SchemaError> {
        cedar_policy::Schema::from_schema_fragments([self.build()?]).map_err(|e| SchemaError {
            messages: vec![format!("the generated schema is not valid: {e}")],
            source: Some(Box::new(e)),
        })
    }

    /// The schema in Cedar's schema syntax (names relative to their namespace, sorted
    /// declarations).
    pub fn to_cedarschema(&self) -> Result<String, SchemaError> {
        let ir = self.to_ir()?.ir;
        // Cedar validates what's rendered.
        fragment_from_ir(&ir)?;
        Ok(ir.to_cedarschema())
    }

    /// The schema in Cedar's JSON schema format.
    pub fn to_json_value(&self) -> Result<serde_json::Value, SchemaError> {
        Ok(self.to_ir()?.ir.to_json())
    }
}

/// What a [`SchemaBuilder`] collected.
#[doc(hidden)]
pub struct Generated {
    pub ir: ir::Schema,
    pub views: Vec<View>,
    pub origins: HashMap<String, &'static str>,
}

/// The schema couldn't be built.
#[derive(Debug)]
pub struct SchemaError {
    messages: Vec<String>,
    source: Option<Box<dyn std::error::Error + Send + Sync>>,
}

impl SchemaError {
    /// Every problem found.
    pub fn messages(&self) -> &[String] {
        &self.messages
    }

    pub(crate) fn new(
        message: String,
        source: Option<Box<dyn std::error::Error + Send + Sync>>,
    ) -> Self {
        Self {
            messages: vec![message],
            source,
        }
    }
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.messages.as_slice() {
            [one] => f.write_str(one),
            many => {
                writeln!(f, "the schema has {} problems:", many.len())?;
                for m in many {
                    writeln!(f, "  - {m}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for SchemaError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source.as_deref().map(|e| e as _)
    }
}

/// Converts the model into a Cedar schema fragment.
#[doc(hidden)]
pub fn fragment_from_ir(ir: &ir::Schema) -> Result<SchemaFragment, SchemaError> {
    SchemaFragment::from_json_value(ir.to_json()).map_err(|e| SchemaError {
        messages: vec![format!("Cedar rejected the generated schema: {e}")],
        source: Some(Box::new(e)),
    })
}

/// Parses a schema in Cedar syntax into the model (types resolved).
#[doc(hidden)]
#[cfg(feature = "testing")]
pub fn ir_from_cedarschema(src: &str) -> Result<ir::Schema, SchemaError> {
    let (json, _) = cedar_policy::schema_str_to_json_with_resolved_types(src)
        .map_err(|e| SchemaError::new(format!("invalid schema: {e}"), Some(Box::new(e))))?;
    ir::Schema::from_json(&json).map_err(|e| SchemaError::new(e.to_string(), Some(Box::new(e))))
}

/// Parses a schema fragment into the model (types resolved).
#[doc(hidden)]
#[cfg(feature = "testing")]
pub fn ir_from_fragment(fragment: &SchemaFragment) -> Result<ir::Schema, SchemaError> {
    let src = fragment.to_cedarschema().map_err(|e| {
        SchemaError::new(
            format!("the schema can't be rendered: {e}"),
            Some(Box::new(e)),
        )
    })?;
    ir_from_cedarschema(&src)
}

/// Parses a JSON schema into the model (types resolved).
#[doc(hidden)]
#[cfg(feature = "testing")]
pub fn ir_from_json(json: serde_json::Value) -> Result<ir::Schema, SchemaError> {
    let fragment = SchemaFragment::from_json_value(json)
        .map_err(|e| SchemaError::new(format!("invalid JSON schema: {e}"), Some(Box::new(e))))?;
    ir_from_fragment(&fragment)
}

/// Action entities for every declared action, with their parents.
pub(crate) fn action_entities(ir: &ir::Schema) -> Vec<Entity> {
    let mut parents: BTreeMap<ir::ActionRef, Vec<ir::ActionRef>> = BTreeMap::new();
    for (r, a) in ir.actions() {
        parents
            .entry(r)
            .or_default()
            .extend(a.member_of.iter().cloned());
    }
    parents
        .into_iter()
        .map(|(r, ps)| {
            let uid = crate::action::__action_uid(r.namespace(), &r.id);
            let ps = ps
                .iter()
                .map(|p| crate::action::__action_uid(p.namespace(), &p.id))
                .collect();
            Entity::new_no_attrs(uid, ps)
        })
        .collect()
}
