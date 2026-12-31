//! Records: inline record types and common types.

use cedar_policy::RestrictedExpression;
use typed_cedar_ir as ir;

use crate::SchemaGen;

/// A struct that is a Cedar record: an attribute value, an action context, or fields flattened
/// into another record. Implemented by `#[derive(Record)]`.
pub trait Record {
    /// The record's attribute values; absent optional attributes are skipped.
    #[doc(hidden)]
    fn __fields(&self, out: &mut Vec<(String, RestrictedExpression)>);
}

/// A record whose fields can be registered in a schema.
pub trait DescribeRecord {
    /// The record type: inline, or a reference to the common type it declares.
    #[doc(hidden)]
    fn __describe(generator: &mut SchemaGen) -> ir::Type;

    /// The record's attributes (for flattening).
    #[doc(hidden)]
    fn __describe_fields(generator: &mut SchemaGen) -> ir::Record;
}

/// Builds a record value. Duplicate keys (from flattening) are a bug in the type definitions.
#[doc(hidden)]
pub fn __record_expr(fields: Vec<(String, RestrictedExpression)>) -> RestrictedExpression {
    RestrictedExpression::new_record(fields)
        .unwrap_or_else(|e| panic!("typed-cedar: invalid record ({e}); check `#[cedar(flatten)]` fields for duplicate attribute names"))
}

/// Builds a context. Duplicate keys (from flattening) are a bug in the type definitions.
#[doc(hidden)]
pub fn __context(fields: Vec<(String, RestrictedExpression)>) -> cedar_policy::Context {
    cedar_policy::Context::from_pairs(fields)
        .unwrap_or_else(|e| panic!("typed-cedar: invalid context ({e}); check `#[cedar(flatten)]` fields for duplicate attribute names"))
}
