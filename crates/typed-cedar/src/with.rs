//! Modules for `#[cedar(with = ...)]`, for foreign types that can't implement
//! `CedarValue` (the orphan rule).
//!
//! A `with` module provides a `Kind` type and a `to_expr` function:
//!
//! ```ignore
//! mod cedar_money {
//!     pub type Kind = typed_cedar::kinds::Long;
//!     pub fn to_expr(m: &money::Money) -> cedar_policy::RestrictedExpression {
//!         cedar_policy::RestrictedExpression::new_long(m.minor_units())
//!     }
//! }
//! ```

/// Any `Display` type as a `String`.
pub mod display {
    /// `String`.
    pub type Kind = crate::kinds::Str;

    #[cfg(feature = "engine")]
    pub fn to_expr<T: std::fmt::Display + ?Sized>(value: &T) -> cedar_policy::RestrictedExpression {
        cedar_policy::RestrictedExpression::new_string(value.to_string())
    }
}
