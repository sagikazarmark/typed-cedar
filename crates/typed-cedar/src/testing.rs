//! Test helpers: schema snapshots, conformance to a schema you don't own, value validation and
//! policy scenarios. Enabled by the `testing` feature.
//!
//! The `assert_*` functions panic with a readable report; [`conforms`] and
//! [`assert_conforms_to`] return it instead (e.g. for a startup guard).

use std::{fmt, path::Path};

use cedar_policy::{Entities, PolicyId, PolicySet, Schema, SchemaFragment};
use typed_cedar_ir as ir;
pub use typed_cedar_ir::Mode;

use crate::{
    Authorizer, CedarAction, Check, SchemaBuilder, ToUid,
    action::{AcceptsPrincipal, AcceptsResource},
    error::chain,
    request::IntoEntity,
    schema::{Generated, ir_from_cedarschema, ir_from_fragment, ir_from_json},
};

/// The environment variable that makes [`assert_schema_file`] rewrite the file.
pub const UPDATE_ENV: &str = "TYPED_CEDAR_UPDATE";

// --- loading ---------------------------------------------------------------------------------

/// A schema loaded from a file: usable as a [`cedar_policy::Schema`] (it derefs to one) and as a
/// comparison target for [`assert_conforms`].
#[derive(Clone, Debug)]
pub struct LoadedSchema {
    schema: Schema,
    ir: ir::Schema,
}

impl LoadedSchema {
    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    pub fn into_schema(self) -> Schema {
        self.schema
    }
}

impl std::ops::Deref for LoadedSchema {
    type Target = Schema;
    fn deref(&self) -> &Schema {
        &self.schema
    }
}

impl AsRef<Schema> for LoadedSchema {
    fn as_ref(&self) -> &Schema {
        &self.schema
    }
}

impl From<LoadedSchema> for Schema {
    fn from(s: LoadedSchema) -> Self {
        s.schema
    }
}

fn is_json(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "json")
}

/// Parses schema text (Cedar syntax, or JSON if it starts with `{`).
fn parse_schema_text(text: &str, json: bool) -> Result<(Schema, ir::Schema), String> {
    if json {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
        let schema = Schema::from_json_value(value.clone()).map_err(|e| chain(&e))?;
        let ir = ir_from_json(value).map_err(|e| chain(&e))?;
        Ok((schema, ir))
    } else {
        let schema: Schema = text
            .parse()
            .map_err(|e: cedar_policy::CedarSchemaError| chain(&e))?;
        let ir = ir_from_cedarschema(text).map_err(|e| chain(&e))?;
        Ok((schema, ir))
    }
}

/// Loads a schema file (`.cedarschema` or `.json`). Panics with Cedar's diagnostic on errors.
#[track_caller]
pub fn load_schema(path: impl AsRef<Path>) -> LoadedSchema {
    let path = path.as_ref();
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("can't read {}: {e}", path.display()));
    match parse_schema_text(&text, is_json(path)) {
        Ok((schema, ir)) => LoadedSchema { schema, ir },
        Err(e) => panic!("{} is not a valid schema:\n{e}", path.display()),
    }
}

/// Loads policies from a `.cedar` file or every `.cedar` file in a directory (sorted by name).
///
/// Policy ids come from `@id("...")` annotations, or `<file stem>-<index>` without one.
#[track_caller]
pub fn load_policies(path: impl AsRef<Path>) -> PolicySet {
    let path = path.as_ref();
    let mut files = Vec::new();
    if path.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(path)
            .unwrap_or_else(|e| panic!("can't read {}: {e}", path.display()))
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "cedar"))
            .collect();
        entries.sort();
        files.extend(entries);
    } else {
        files.push(path.to_owned());
    }
    let mut out = PolicySet::new();
    for file in files {
        let text = std::fs::read_to_string(&file)
            .unwrap_or_else(|e| panic!("can't read {}: {e}", file.display()));
        let stem = file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("policy")
            .to_owned();
        let set: PolicySet = text.parse().unwrap_or_else(|e: cedar_policy::ParseErrors| {
            panic!("{} doesn't parse:\n{:?}", file.display(), miette_free(&e))
        });
        for (i, policy) in set.policies().enumerate() {
            let id = policy
                .annotation("id")
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{stem}-{i}"));
            out.add(policy.new_id(PolicyId::new(&id)))
                .unwrap_or_else(|e| panic!("{}: policy {id:?}: {e}", file.display()));
        }
        for (i, template) in set.templates().enumerate() {
            let id = template
                .annotation("id")
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{stem}-template-{i}"));
            out.add_template(template.new_id(PolicyId::new(&id)))
                .unwrap_or_else(|e| panic!("{}: template {id:?}: {e}", file.display()));
        }
    }
    out
}

fn miette_free(e: &cedar_policy::ParseErrors) -> String {
    e.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

// --- schema comparison -----------------------------------------------------------------------

/// Anything [`assert_conforms`] can compare against: loaded schemas, fragments, schema text
/// (Cedar syntax or JSON), JSON values.
pub trait SchemaSource {
    #[doc(hidden)]
    fn __schema_ir(self) -> Result<ir::Schema, String>;
}

impl SchemaSource for &LoadedSchema {
    fn __schema_ir(self) -> Result<ir::Schema, String> {
        Ok(self.ir.clone())
    }
}

impl SchemaSource for &SchemaFragment {
    fn __schema_ir(self) -> Result<ir::Schema, String> {
        ir_from_fragment(self).map_err(|e| chain(&e))
    }
}

impl SchemaSource for SchemaFragment {
    fn __schema_ir(self) -> Result<ir::Schema, String> {
        (&self).__schema_ir()
    }
}

impl SchemaSource for &str {
    fn __schema_ir(self) -> Result<ir::Schema, String> {
        parse_schema_text(self, self.trim_start().starts_with('{')).map(|(_, ir)| ir)
    }
}

impl SchemaSource for &serde_json::Value {
    fn __schema_ir(self) -> Result<ir::Schema, String> {
        ir_from_json(self.clone()).map_err(|e| chain(&e))
    }
}

impl SchemaSource for &SchemaBuilder {
    fn __schema_ir(self) -> Result<ir::Schema, String> {
        self.to_ir().map(|g| g.ir).map_err(|e| e.to_string())
    }
}

/// The code doesn't match a schema.
#[derive(Clone, Debug)]
pub struct ConformanceError {
    report: String,
}

impl ConformanceError {
    pub fn report(&self) -> &str {
        &self.report
    }
}

impl fmt::Display for ConformanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.report)
    }
}

impl std::error::Error for ConformanceError {}

fn generated(code: &SchemaBuilder) -> Generated {
    code.to_ir()
        .unwrap_or_else(|e| panic!("the Rust types don't form a valid schema:\n{e}"))
}

fn rust_of(g: &Generated, subject: &ir::Subject) -> Option<&'static str> {
    let key = match subject {
        ir::Subject::Entity(n) => format!("entity {n}"),
        ir::Subject::Action(r) => format!("action {r}"),
        ir::Subject::Common(n) => format!("type {n}"),
    };
    g.origins.get(&key).copied()
}

/// Compares what the Rust types declare against `schema`; the report on mismatch.
pub fn conforms(
    code: &SchemaBuilder,
    schema: impl SchemaSource,
    mode: Mode,
) -> Result<(), ConformanceError> {
    let g = code.to_ir().map_err(|e| ConformanceError {
        report: format!("the Rust types don't form a valid schema:\n{e}"),
    })?;
    let target = schema.__schema_ir().map_err(|e| ConformanceError {
        report: format!("invalid schema: {e}"),
    })?;
    let mut lines = Vec::new();
    let mut last_subject = None;
    for d in ir::diff(&g.ir, &target, mode) {
        if last_subject.as_ref() != Some(&d.subject) {
            match rust_of(&g, &d.subject) {
                Some(rust) => lines.push(format!("  {} ({rust})", d.subject)),
                None => lines.push(format!("  {}", d.subject)),
            }
            last_subject = Some(d.subject.clone());
        }
        lines.push(format!("    {}", d.detail));
    }
    for view in &g.views {
        let Some(theirs) = target.entity_type(&view.entity) else {
            lines.push(format!(
                "  entity {} ({}, a view): not in the schema",
                view.entity, view.rust
            ));
            continue;
        };
        let details = ir::entity_shape(
            &view.decl,
            &g.ir,
            theirs,
            &target,
            Mode::Subset,
            view.partial,
        );
        // Parents of computed-parent views are unknown to the shape; only report real mismatches.
        let details: Vec<String> = details
            .into_iter()
            .filter(|d| !d.starts_with("parent type"))
            .collect();
        if !details.is_empty() {
            lines.push(format!("  entity {} ({}, a view)", view.entity, view.rust));
            lines.extend(details.into_iter().map(|d| format!("    {d}")));
        }
    }
    if lines.is_empty() {
        return Ok(());
    }
    let fragment = SchemaFragment::from_json_value(g.ir.to_json())
        .ok()
        .and_then(|f| f.to_cedarschema().ok());
    let mut report = format!(
        "Rust types do not conform to the schema:\n{}",
        lines.join("\n")
    );
    if let Some(text) = fragment {
        report.push_str("\nwhat the code declares:\n");
        for l in text.lines() {
            report.push_str("  ");
            report.push_str(l);
            report.push('\n');
        }
    }
    Err(ConformanceError { report })
}

/// Asserts that the Rust types conform to `schema` (see [`Mode`]).
#[track_caller]
pub fn assert_conforms(code: impl AsRef<SchemaBuilder>, schema: impl SchemaSource, mode: Mode) {
    if let Err(e) = conforms(code.as_ref(), schema, mode) {
        panic!("{e}");
    }
}

/// Non-panicking [`Mode::Subset`] check, e.g. at startup against a schema fetched at runtime.
pub fn assert_conforms_to(
    code: impl AsRef<SchemaBuilder>,
    schema: impl SchemaSource,
) -> Result<(), ConformanceError> {
    conforms(code.as_ref(), schema, Mode::Subset)
}

impl AsRef<SchemaBuilder> for SchemaBuilder {
    fn as_ref(&self) -> &SchemaBuilder {
        self
    }
}

/// Asserts that a committed schema file matches the Rust types.
///
/// The comparison is semantic: formatting, ordering and comments don't matter. With
/// `TYPED_CEDAR_UPDATE=1` the file is (re)written instead. `.json` files are compared and
/// written as JSON schemas.
#[track_caller]
pub fn assert_schema_file(code: impl AsRef<SchemaBuilder>, path: impl AsRef<Path>) {
    let code = code.as_ref();
    let path = path.as_ref();
    let g = generated(code);
    let render = || -> String {
        if is_json(path) {
            serde_json::to_string_pretty(&g.ir.to_json()).expect("JSON") + "\n"
        } else {
            code.to_cedarschema().unwrap_or_else(|e| panic!("{e}"))
        }
    };
    let update = std::env::var(UPDATE_ENV).is_ok_and(|v| !v.is_empty() && v != "0");
    let existing = std::fs::read_to_string(path).ok();
    let Some(text) = existing else {
        if update {
            write(path, &render());
            return;
        }
        panic!(
            "{} doesn't exist; run `{UPDATE_ENV}=1 cargo test` to create it. It would contain:\n{}",
            path.display(),
            render()
        );
    };
    let target = match parse_schema_text(&text, is_json(path)) {
        Ok((_, ir)) => ir,
        Err(e) if update => {
            let _ = e;
            write(path, &render());
            return;
        }
        Err(e) => panic!(
            "{} is not a valid schema:\n{e}\nrun `{UPDATE_ENV}=1 cargo test` to rewrite it",
            path.display()
        ),
    };
    let diffs = ir::diff(&g.ir, &target, Mode::Exact);
    if diffs.is_empty() {
        return;
    }
    if update {
        write(path, &render());
        return;
    }
    let mut lines = Vec::new();
    for d in &diffs {
        let rust = rust_of(&g, &d.subject)
            .map(|r| format!(" ({r})"))
            .unwrap_or_default();
        lines.push(format!("  {}{rust}: {}", d.subject, d.detail));
    }
    panic!(
        "{} is out of date with the Rust types:\n{}\nrun `{UPDATE_ENV}=1 cargo test` to rewrite the file. The Rust types declare:\n{}",
        path.display(),
        lines.join("\n"),
        render()
    );
}

fn write(path: &Path, text: &str) {
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir)
            .unwrap_or_else(|e| panic!("can't create {}: {e}", dir.display()));
    }
    std::fs::write(path, text).unwrap_or_else(|e| panic!("can't write {}: {e}", path.display()));
}

// --- values ----------------------------------------------------------------------------------

/// Asserts that entities conform to the schema, printing Cedar's whole error chain.
#[track_caller]
pub fn assert_valid<I>(schema: &Schema, entities: I)
where
    I: IntoIterator,
    I::Item: IntoEntity,
{
    let entities: Vec<_> = entities.into_iter().map(IntoEntity::into_entity).collect();
    if let Err(e) = Entities::from_entities(entities, Some(schema)) {
        panic!("entities do not conform to the schema:\n{}", chain(&e));
    }
}

// --- policy scenarios ------------------------------------------------------------------------

/// Assertions on checks.
pub trait CheckExt {
    /// Panics unless the check is allowed, with the decision, reasons and errors.
    fn assert_allowed(self);
    /// Panics unless the check is denied.
    fn assert_denied(self);
    /// Panics unless the check is denied by `policy_id` without evaluation errors.
    fn assert_denied_by(self, policy_id: &str);
}

fn describe(check: Check<'_>) -> (bool, Vec<String>, Vec<String>, String) {
    let request = check
        .request()
        .map(|r| format!("{} -> {} -> {}", r.principal(), r.action(), r.resource()))
        .unwrap_or_default();
    match check.decide() {
        Ok(d) => {
            let mut errors: Vec<String> = d.errors().map(ToString::to_string).collect();
            errors.extend(
                d.missing_entities()
                    .iter()
                    .map(|m| format!("not in the entity store: {m}")),
            );
            (
                d.is_allowed(),
                d.reasons().map(ToString::to_string).collect(),
                errors,
                request,
            )
        }
        Err(e) => panic!("the check {request} failed: {}", chain(&e)),
    }
}

impl CheckExt for Check<'_> {
    #[track_caller]
    fn assert_allowed(self) {
        let (allowed, reasons, errors, request) = describe(self);
        if !allowed {
            panic!(
                "expected {request} to be allowed, but it was denied\n  forbids: {reasons:?}\n  errors: {errors:#?}"
            );
        }
    }

    #[track_caller]
    fn assert_denied(self) {
        let (allowed, reasons, _, request) = describe(self);
        if allowed {
            panic!("expected {request} to be denied, but it was allowed by {reasons:?}");
        }
    }

    #[track_caller]
    fn assert_denied_by(self, policy_id: &str) {
        let (allowed, reasons, errors, request) = describe(self);
        if allowed {
            panic!(
                "expected {request} to be denied by {policy_id:?}, but it was allowed by {reasons:?}"
            );
        }
        if !reasons.iter().any(|r| r == policy_id) {
            panic!(
                "expected {request} to be denied by {policy_id:?}, but the determining policies were {reasons:?}"
            );
        }
        if !errors.is_empty() {
            panic!("{request} was denied by {policy_id:?}, but evaluation had errors: {errors:#?}");
        }
    }
}

/// A table of expected outcomes, reported all at once.
pub fn scenarios(authz: &Authorizer) -> Scenarios<'_> {
    Scenarios {
        authz,
        failures: Vec::new(),
        count: 0,
    }
}

#[must_use = "call `.run()` to report the results"]
pub struct Scenarios<'a> {
    authz: &'a Authorizer,
    failures: Vec<String>,
    count: usize,
}

impl Scenarios<'_> {
    fn record<P, A, R>(mut self, expect_allow: bool, principal: &P, action: A, resource: &R) -> Self
    where
        P: ToUid + ?Sized,
        A: AcceptsPrincipal<P::Entity>,
        A: CedarAction,
        R: ToUid + ?Sized,
        A: AcceptsResource<R::Entity>,
    {
        self.count += 1;
        let (allowed, reasons, errors, request) =
            describe(self.authz.check(principal, action, resource));
        if allowed != expect_allow {
            let want = if expect_allow { "allow" } else { "deny" };
            let got = if allowed { "allowed" } else { "denied" };
            let mut line = format!("#{}: expected {want}, {got}: {request}", self.count);
            if !reasons.is_empty() {
                line.push_str(&format!(" (determining: {reasons:?})"));
            }
            if !errors.is_empty() {
                line.push_str(&format!(" (errors: {errors:?})"));
            }
            self.failures.push(line);
        }
        self
    }

    pub fn allow<P, A, R>(self, principal: &P, action: A, resource: &R) -> Self
    where
        P: ToUid + ?Sized,
        A: AcceptsPrincipal<P::Entity>,
        A: CedarAction,
        R: ToUid + ?Sized,
        A: AcceptsResource<R::Entity>,
    {
        self.record(true, principal, action, resource)
    }

    pub fn deny<P, A, R>(self, principal: &P, action: A, resource: &R) -> Self
    where
        P: ToUid + ?Sized,
        A: AcceptsPrincipal<P::Entity>,
        A: CedarAction,
        R: ToUid + ?Sized,
        A: AcceptsResource<R::Entity>,
    {
        self.record(false, principal, action, resource)
    }

    /// Panics with every failed scenario.
    #[track_caller]
    pub fn run(self) {
        if !self.failures.is_empty() {
            panic!(
                "{} of {} scenarios failed:\n  {}",
                self.failures.len(),
                self.count,
                self.failures.join("\n  ")
            );
        }
    }
}
