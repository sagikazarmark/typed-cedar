//! Contexts from any `Serialize` value.

use cedar_policy::{Context, EntityUid, Schema};

use crate::Error;

/// Any `Serialize` value as a request context.
///
/// With a schema, Cedar parses JSON contexts using the declared types: plain strings for
/// `ipaddr`, `{type, id}` objects for entities. So any serde type works as a context, without
/// a derive. It is validated against the schema at runtime instead of compile time.
#[derive(Clone, Copy, Debug)]
pub struct SerdeContext<T>(pub T);

impl<T: serde::Serialize> SerdeContext<T> {
    /// Parses the value as the context of `action`, using the schema's types.
    pub fn to_context(&self, schema: &Schema, action: &EntityUid) -> Result<Context, Error> {
        let json = serde_json::to_value(&self.0).map_err(Error::Serialize)?;
        Context::from_json_value(json, Some((schema, action)))
            .map_err(|e| Error::Context(Box::new(e)))
    }
}
