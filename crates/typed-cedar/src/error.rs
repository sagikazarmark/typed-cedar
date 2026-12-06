//! The crate's error type.

use std::fmt;

use crate::SchemaError;

/// Boxed error from user code (entity loaders).
pub type BoxError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// Everything that can go wrong at runtime: building authorizers, entity stores and requests,
/// and loading entities.
///
/// The `Display` output is a single line; [`std::error::Error::source`] carries Cedar's own
/// error, whose source chain often holds the detail (e.g. which attribute is wrong).
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// A schema couldn't be built.
    Schema(SchemaError),
    /// Policies don't validate against the schema.
    Policies(PolicyErrors),
    /// Entities don't form a valid store (or don't conform to the schema).
    Entities(Box<cedar_policy::entities_errors::EntitiesError>),
    /// A request doesn't conform to the schema.
    Request(Box<cedar_policy::RequestValidationError>),
    /// A context couldn't be built from JSON.
    Context(Box<cedar_policy::ContextJsonError>),
    /// A dynamic request names a principal or resource the action doesn't apply to.
    NotApplicable(NotApplicable),
    /// The principal or resource type has no loader.
    MissingLoader { type_name: String },
    /// A loader failed.
    Load { type_name: String, source: BoxError },
    /// A loader returned an entity id that isn't valid for its type.
    InvalidUid(crate::UidError),
    /// A context value couldn't be serialized.
    Serialize(serde_json::Error),
}

/// A dynamic request names a principal or resource the action doesn't apply to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotApplicable {
    pub action: String,
    /// `"principal"` or `"resource"`.
    pub role: &'static str,
    pub found: String,
    pub allowed: Vec<&'static str>,
}

/// Policy validation errors, rendered one per line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyErrors {
    pub errors: Vec<String>,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Schema(e) => write!(f, "{e}"),
            Error::Policies(p) => {
                write!(
                    f,
                    "{} policy validation error(s): {}",
                    p.errors.len(),
                    p.errors.join("; ")
                )
            }
            Error::Entities(e) => write!(f, "invalid entities: {e}"),
            Error::Request(e) => write!(f, "invalid request: {e}"),
            Error::Context(e) => write!(f, "invalid context: {e}"),
            Error::NotApplicable(n) => write!(
                f,
                "action {} does not apply to {} type {} (allowed: [{}])",
                n.action,
                n.role,
                n.found,
                n.allowed.join(", ")
            ),
            Error::MissingLoader { type_name } => {
                write!(
                    f,
                    "no entity loader for type {type_name}; register one with `.entity::<T, _, _>(...)` for its Rust type"
                )
            }
            Error::Load { type_name, .. } => {
                write!(f, "loading entities of type {type_name} failed")
            }
            Error::InvalidUid(e) => write!(f, "{e}"),
            Error::Serialize(e) => write!(f, "the context can't be serialized: {e}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Schema(e) => Some(e),
            Error::Entities(e) => Some(e.as_ref()),
            Error::Request(e) => Some(e.as_ref()),
            Error::Context(e) => Some(e.as_ref()),
            Error::Load { source, .. } => Some(source.as_ref()),
            Error::InvalidUid(e) => Some(e),
            Error::Serialize(e) => Some(e),
            _ => None,
        }
    }
}

impl From<SchemaError> for Error {
    fn from(e: SchemaError) -> Self {
        Error::Schema(e)
    }
}

impl From<cedar_policy::entities_errors::EntitiesError> for Error {
    fn from(e: cedar_policy::entities_errors::EntitiesError) -> Self {
        Error::Entities(Box::new(e))
    }
}

impl From<cedar_policy::RequestValidationError> for Error {
    fn from(e: cedar_policy::RequestValidationError) -> Self {
        Error::Request(Box::new(e))
    }
}

/// Renders an error with its whole source chain, one cause per line.
#[cfg(feature = "testing")]
pub(crate) fn chain(e: &(dyn std::error::Error + 'static)) -> String {
    let mut out = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        let s = c.to_string();
        if !out.contains(&s) {
            out.push_str("\n  caused by: ");
            out.push_str(&s);
        }
        cur = c.source();
    }
    out
}
