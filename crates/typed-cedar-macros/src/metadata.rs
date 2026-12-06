//! The crate-wide defaults in `[package.metadata.typed-cedar]`.

use std::{collections::HashMap, path::PathBuf, sync::Mutex};

use proc_macro2::TokenStream;
use quote::quote;

#[derive(Clone, Default)]
pub struct Metadata {
    pub namespace: Option<String>,
    pub schema: Option<String>,
    /// The library target's crate name (`[lib] name`, or the package name).
    pub lib_name: Option<String>,
    /// Whether a Cargo.toml was read (and should be tracked for rebuilds).
    found: bool,
}

static CACHE: Mutex<Option<HashMap<PathBuf, Result<Metadata, String>>>> = Mutex::new(None);

/// Reads the metadata of the crate being compiled (cached per manifest directory).
pub fn get() -> Result<Metadata, String> {
    let Ok(dir) = std::env::var("CARGO_MANIFEST_DIR") else {
        return Ok(Metadata::default());
    };
    let dir = PathBuf::from(dir);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache
        .get_or_insert_with(HashMap::new)
        .entry(dir.clone())
        .or_insert_with(|| read(&dir))
        .clone()
}

fn read(dir: &std::path::Path) -> Result<Metadata, String> {
    let path = dir.join("Cargo.toml");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(Metadata::default());
    };
    let value: toml::Table = text
        .parse()
        .map_err(|e| format!("can't parse {}: {e}", path.display()))?;
    let lib_name = value
        .get("lib")
        .and_then(|l| l.get("name"))
        .or_else(|| value.get("package").and_then(|p| p.get("name")))
        .and_then(|n| n.as_str())
        .map(|n| n.replace('-', "_"));
    let Some(meta) = value
        .get("package")
        .and_then(|p| p.get("metadata"))
        .and_then(|m| m.get("typed-cedar"))
    else {
        return Ok(Metadata {
            found: true,
            lib_name,
            ..Metadata::default()
        });
    };
    let get = |key: &str| -> Result<Option<String>, String> {
        match meta.get(key) {
            None => Ok(None),
            Some(toml::Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(format!(
                "[package.metadata.typed-cedar] {key} must be a string"
            )),
        }
    };
    let namespace = get("namespace")?;
    if let Some(ns) = &namespace
        && !ns.is_empty()
        && !typed_cedar_ir::names::is_name(ns)
    {
        return Err(format!(
            "[package.metadata.typed-cedar] namespace {ns:?} is not a valid Cedar namespace"
        ));
    }
    for key in meta
        .as_table()
        .map(|t| t.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default()
    {
        if key != "namespace" && key != "schema" {
            return Err(format!(
                "unknown key `{key}` in [package.metadata.typed-cedar]; expected `namespace` or `schema`"
            ));
        }
    }
    Ok(Metadata {
        namespace,
        schema: get("schema")?,
        lib_name,
        found: true,
    })
}

impl Metadata {
    /// Tokens that make rustc rebuild when Cargo.toml changes.
    pub fn track(&self) -> TokenStream {
        if self.found {
            quote! {
                const _: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"));
            }
        } else {
            TokenStream::new()
        }
    }
}

impl Metadata {
    /// The crate default schema path, as seen from the crate being compiled: `crate::...`
    /// means the library, so other targets (tests, binaries, examples) get `::<lib>::...`.
    pub fn schema_path(&self) -> Option<String> {
        let schema = self.schema.as_ref()?;
        let Some(rest) = schema.strip_prefix("crate::") else {
            return Some(schema.clone());
        };
        let Some(lib) = &self.lib_name else {
            return Some(schema.clone());
        };
        let crate_name = std::env::var("CARGO_CRATE_NAME").ok();
        let is_lib = std::env::var_os("CARGO_BIN_NAME").is_none()
            && crate_name.as_deref().is_none_or(|c| c == lib);
        Some(if is_lib {
            schema.clone()
        } else {
            format!("::{lib}::{rest}")
        })
    }
}
