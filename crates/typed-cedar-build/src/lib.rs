//! Generate [`typed-cedar`](https://docs.rs/typed-cedar) Rust code from a Cedar schema.
//!
//! In `build.rs`, with the code included by `#[typed_cedar::schema("name")]`:
//!
//! ```no_run
//! typed_cedar_build::Config::new()
//!     .schema("photoapp", "schema/photoapp.cedarschema")
//!     .compile()
//!     .unwrap();
//! ```
//!
//! Or as a checked-in file (from an xtask or a test), kept current with
//! [`OutFile::check`]:
//!
//! ```no_run
//! typed_cedar_build::Config::new()
//!     .schema("photoapp", "schema/photoapp.cedarschema")
//!     .out_file("src/authz/generated.rs")
//!     .generate()
//!     .unwrap();
//! ```
//!
//! ```ignore
//! // src/authz.rs
//! pub mod generated;                 // formatted with rustfmt, so `cargo fmt --check` accepts it
//! ```
//!
//! The output is derive-annotated Rust: entity type markers (or structs with
//! [`Config::entity_structs`]), enums for enumerated entity types, records for common types,
//! action structs and an `Actions` set per namespace, and `schema()`, the parsed schema.

#![warn(missing_docs)]

use std::{
    fmt,
    path::{Path, PathBuf},
};

use quote::ToTokens;
use typed_cedar_ir::{self as ir, codegen::Hybrid};

mod codegen;

/// The environment variable that makes [`OutFile::check`] rewrite a stale file.
pub const UPDATE_ENV: &str = "TYPED_CEDAR_UPDATE";

/// A code generation failure: an unreadable or invalid schema, or an invalid option.
pub struct Error {
    message: String,
}

impl Error {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Prints the message as is, so `build.rs` panics (`.unwrap()`) stay readable.
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

fn chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut source = e.source();
    while let Some(s) = source {
        let msg = s.to_string();
        if !out.contains(&msg) {
            out.push_str("\n  caused by: ");
            out.push_str(&msg);
        }
        source = s.source();
    }
    out
}

/// Code generation settings.
#[derive(Clone, Debug, Default)]
pub struct Config {
    schemas: Vec<(String, PathBuf)>,
    opts: codegen::Options,
}

impl Config {
    /// Starts with no schemas and the default code generation settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a schema file (`.cedarschema`, or `.json` for Cedar's JSON format) under `name`, the
    /// name `#[typed_cedar::schema("name")]` includes.
    pub fn schema(mut self, name: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        self.schemas.push((name.into(), path.into()));
        self
    }

    /// Generates structs for entity types with attributes or tags, instead of markers (the
    /// default: your own structs map onto markers, checked at compile time).
    pub fn entity_structs(mut self, yes: bool) -> Self {
        self.opts.entity_structs = yes;
        self
    }

    /// Uses a Rust id type (an `#[derive(EntityId)]` newtype) wherever the entity type is
    /// referenced: `.id_type("PhotoApp::User", "crate::ids::UserId")`.
    pub fn id_type(mut self, entity_type: impl Into<String>, rust_path: impl Into<String>) -> Self {
        self.opts
            .id_types
            .insert(entity_type.into(), rust_path.into());
        self
    }

    /// Extra derives on every generated struct and enum.
    pub fn derive<I, S>(mut self, derives: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.opts
            .derives
            .extend(derives.into_iter().map(Into::into));
        self
    }

    /// Extra derives on one declaration: an entity or common type (`"PhotoApp::RequestInfo"`) or
    /// an action (`r#"PhotoApp::Action::"viewPhoto""#`). With a serde derive, fields renamed
    /// for Rust also get `#[serde(rename)]`.
    pub fn derive_for<I, S>(mut self, name: impl Into<String>, derives: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.opts
            .derive_for
            .entry(name.into())
            .or_default()
            .extend(derives.into_iter().map(Into::into));
        self
    }

    /// The Rust module for a namespace (default: its segments in snake_case).
    pub fn module_name(mut self, namespace: impl Into<String>, module: impl Into<String>) -> Self {
        self.opts.modules.insert(namespace.into(), module.into());
        self
    }

    /// Writes `$OUT_DIR/typed-cedar/<name>.rs` (and the data for compile-time checks) for each
    /// schema, and tells Cargo to rerun when a schema file changes. Call it from `build.rs`.
    pub fn compile(self) -> Result<(), Error> {
        let out_dir = std::env::var_os("OUT_DIR").ok_or_else(|| {
            Error::new("OUT_DIR is not set: call `compile()` from build.rs, or use `out_file`")
        })?;
        let dir = PathBuf::from(out_dir).join("typed-cedar");
        std::fs::create_dir_all(&dir)
            .map_err(|e| Error::new(format!("can't create {}: {e}", dir.display())))?;
        if self.schemas.is_empty() {
            return Err(Error::new(
                "no schemas: add one with `.schema(\"name\", \"path/to/schema.cedarschema\")`",
            ));
        }
        for (name, path) in &self.schemas {
            println!("cargo:rerun-if-changed={}", path.display());
            let generated = self.generate_one(path)?;
            write(
                &dir.join(format!("{name}.rs")),
                &generated.render(None, path),
            )?;
            write(
                &dir.join(format!("{name}.hybrid.json")),
                &generated.hybrid_json,
            )?;
        }
        println!("cargo:rerun-if-env-changed={UPDATE_ENV}");
        Ok(())
    }

    /// Generates into a checked-in file instead of `OUT_DIR`. The file is a module of its own:
    /// include it with `mod <file stem>;` and point `schema = ...` at that module. It's formatted
    /// with `rustfmt` (`$RUSTFMT`), using the crate's edition and `rustfmt.toml`, so
    /// `cargo fmt --check` accepts it; without rustfmt it falls back to `prettyplease`, and the
    /// module then needs `#[rustfmt::skip]`.
    pub fn out_file(self, path: impl Into<PathBuf>) -> OutFile {
        OutFile {
            config: self,
            path: path.into(),
        }
    }

    fn generate_one(&self, path: &Path) -> Result<Generated, Error> {
        let schema = load(path)?;
        let out = codegen::generate(&schema, &self.opts)?;
        let hybrid = Hybrid {
            schema,
            names: out.names,
        };
        let hybrid_json = serde_json::to_string(&hybrid).expect("serializable");
        Ok(Generated {
            code: out.code,
            hybrid_json,
        })
    }
}

struct Generated {
    code: proc_macro2::TokenStream,
    hybrid_json: String,
}

impl Generated {
    /// The file contents; with `module`, the compile-time check callbacks are included (the
    /// `OUT_DIR` variant gets them from `#[typed_cedar::schema]`).
    fn render(&self, module: Option<&str>, source: &Path) -> String {
        let mut code = self.code.clone();
        if let Some(m) = module {
            code.extend(typed_cedar_ir::tokens::ir_macros(m, &self.hybrid_json));
        }
        let file: syn::File = syn::parse2(code).expect("generated code parses");
        let source = source.to_string_lossy().replace('\\', "/");
        format!(
            "// @generated by typed-cedar-build from {source}. Do not edit by hand.\n\n{}",
            prettyplease::unparse(&file)
        )
    }
}

/// A checked-in output file: see [`Config::out_file`].
pub struct OutFile {
    config: Config,
    path: PathBuf,
}

impl OutFile {
    fn render(&self) -> Result<String, Error> {
        let [(_, schema_path)] = self.config.schemas.as_slice() else {
            return Err(Error::new("`out_file` takes exactly one schema"));
        };
        let module = module_ident(&self.path)?;
        let text = self
            .config
            .generate_one(schema_path)?
            .render(Some(&module), schema_path);
        Ok(rustfmt(&self.path, &text).unwrap_or(text))
    }

    /// Writes the file.
    pub fn generate(self) -> Result<(), Error> {
        let text = self.render()?;
        if let Some(dir) = self.path.parent()
            && !dir.as_os_str().is_empty()
        {
            std::fs::create_dir_all(dir)
                .map_err(|e| Error::new(format!("can't create {}: {e}", dir.display())))?;
        }
        write(&self.path, &text)
    }

    /// Fails if the file is missing or stale (a CI guard). With `TYPED_CEDAR_UPDATE=1` the file
    /// is rewritten instead.
    ///
    /// The comparison ignores formatting and comments: a file formatted by another rustfmt
    /// version or config, or by `prettyplease` where rustfmt isn't installed, is up to date.
    pub fn check(self) -> Result<(), Error> {
        let text = self.render()?;
        let existing = std::fs::read_to_string(&self.path).ok();
        if existing
            .as_deref()
            .is_some_and(|old| old == text || same_code(old, &text))
        {
            return Ok(());
        }
        if std::env::var(UPDATE_ENV).is_ok_and(|v| !v.is_empty() && v != "0") {
            return self.generate();
        }
        let detail = match existing {
            None => "it doesn't exist".to_owned(),
            Some(old) => first_difference(&normalize(&old), &normalize(&text)),
        };
        Err(Error::new(format!(
            "{} is out of date with its schema ({detail}); run with {UPDATE_ENV}=1 to regenerate it",
            self.path.display()
        )))
    }
}

/// Whether two Rust files have the same tokens (formatting and comments aside).
fn same_code(a: &str, b: &str) -> bool {
    match (syn::parse_file(a), syn::parse_file(b)) {
        (Ok(a), Ok(b)) => a.to_token_stream().to_string() == b.to_token_stream().to_string(),
        _ => false,
    }
}

/// A Rust file in one formatting (`prettyplease`), so a diff shows changed code, not layout.
/// Unparseable text is returned as is.
fn normalize(text: &str) -> String {
    syn::parse_file(text).map_or_else(|_| text.to_owned(), |f| prettyplease::unparse(&f))
}

fn first_difference(old: &str, new: &str) -> String {
    let (old_lines, new_lines): (Vec<&str>, Vec<&str>) =
        (old.lines().collect(), new.lines().collect());
    let i = old_lines
        .iter()
        .zip(&new_lines)
        .take_while(|(a, b)| a == b)
        .count();
    let show = |lines: &[&str]| {
        lines
            .iter()
            .skip(i)
            .take(3)
            .map(|l| format!("\n    {l}"))
            .collect::<String>()
    };
    format!(
        "first difference at line {}:\n  file:{}\n  generated:{}",
        i + 1,
        show(&old_lines),
        show(&new_lines)
    )
}

/// The module identifier for a checked-in file: its stem (`mod.rs`: the directory name).
fn module_ident(path: &Path) -> Result<String, Error> {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let stem = if stem == "mod" {
        path.parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or_default()
    } else {
        stem
    };
    if !ir::names::is_ident(stem) {
        return Err(Error::new(format!(
            "{} must be named like a Rust module (it becomes `mod {stem}`)",
            path.display()
        )));
    }
    Ok(stem.to_owned())
}

fn write(path: &Path, text: &str) -> Result<(), Error> {
    // Don't touch an unchanged file (keeps mtimes, and rebuilds, quiet).
    if std::fs::read_to_string(path).ok().as_deref() == Some(text) {
        return Ok(());
    }
    std::fs::write(path, text)
        .map_err(|e| Error::new(format!("can't write {}: {e}", path.display())))
}

/// Reads and validates a schema file.
fn load(path: &Path) -> Result<ir::Schema, Error> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| Error::new(format!("can't read {}: {e}", path.display())))?;
    let invalid = |e: String| {
        Error::new(format!(
            "{} is not a valid Cedar schema:\n  {e}",
            path.display()
        ))
    };
    let json = if path.extension().is_some_and(|e| e == "json") {
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| invalid(e.to_string()))?;
        cedar_policy::Schema::from_json_value(value.clone()).map_err(|e| invalid(chain(&e)))?;
        value
    } else {
        let (_schema, _warnings) =
            cedar_policy::Schema::from_cedarschema_str(&text).map_err(|e| invalid(chain(&e)))?;
        let (json, _) = cedar_policy::schema_str_to_json_with_resolved_types(&text)
            .map_err(|e| invalid(chain(&e)))?;
        json
    };
    ir::Schema::from_json(&json).map_err(|e| invalid(e.to_string()))
}

/// Formats a checked-in file the way `cargo fmt` would: with the crate's edition and its
/// `rustfmt.toml`. `None` (keep the `prettyplease` output) if rustfmt isn't available.
fn rustfmt(path: &Path, text: &str) -> Option<String> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let dir = std::path::absolute(path).ok()?.parent()?.to_path_buf();
    let rustfmt = std::env::var_os("RUSTFMT").unwrap_or_else(|| "rustfmt".into());
    let mut cmd = Command::new(rustfmt);
    cmd.current_dir(&dir)
        .args(["--emit", "stdout", "--quiet"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(edition) = edition(&dir) {
        cmd.args(["--edition", &edition]);
    }
    let mut child = cmd.spawn().ok()?;
    child.stdin.take()?.write_all(text.as_bytes()).ok()?;
    let out = child.wait_with_output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

/// The edition of the package containing `dir`, from its manifest (following
/// `edition.workspace = true` to the workspace root).
fn edition(dir: &Path) -> Option<String> {
    let mut inherit = false;
    for d in dir.ancestors() {
        let Ok(manifest) = std::fs::read_to_string(d.join("Cargo.toml")) else {
            continue;
        };
        let section = if inherit {
            "workspace.package"
        } else {
            "package"
        };
        match manifest_edition(&manifest, section) {
            Some(Edition::Value(e)) => return Some(e),
            Some(Edition::Workspace) => inherit = true,
            None if !inherit && manifest.lines().any(|l| l.trim() == "[package]") => {
                return None; // the package doesn't set one: Cargo's default
            }
            None => {}
        }
    }
    None
}

enum Edition {
    Value(String),
    Workspace,
}

/// `edition` in `[section]` of a manifest (a line scan: enough for `edition = "2024"`,
/// `edition.workspace = true` and `edition = { workspace = true }`).
fn manifest_edition(manifest: &str, section: &str) -> Option<Edition> {
    let mut current = String::new();
    for line in manifest.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = name.trim().to_owned();
            continue;
        }
        if current != section {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if key == "edition.workspace" || (key == "edition" && value.contains("workspace")) {
            return Some(Edition::Workspace);
        }
        if key == "edition" {
            return Some(Edition::Value(value.trim_matches('"').to_owned()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{Edition, manifest_edition};

    fn get(manifest: &str, section: &str) -> Option<String> {
        match manifest_edition(manifest, section)? {
            Edition::Value(e) => Some(e),
            Edition::Workspace => Some("workspace".into()),
        }
    }

    #[test]
    fn editions() {
        let package =
            "[package]\nname = \"a\"\nedition = \"2021\"\n\n[dependencies]\nedition = \"x\"\n";
        assert_eq!(get(package, "package").as_deref(), Some("2021"));
        let inherited = "[package]\nedition.workspace = true\n";
        assert_eq!(get(inherited, "package").as_deref(), Some("workspace"));
        let inline = "[package]\nedition = { workspace = true }\n";
        assert_eq!(get(inline, "package").as_deref(), Some("workspace"));
        let root = "[workspace]\nmembers = []\n\n[workspace.package]\nedition = \"2024\"\n";
        assert_eq!(get(root, "workspace.package").as_deref(), Some("2024"));
        assert_eq!(get(root, "package"), None);
    }
}
