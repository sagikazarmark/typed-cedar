//! The `macro_rules!` callbacks a schema module carries for the compile-time checks.
//!
//! A derive pointed at a schema module calls the module's callback, which passes the schema (as
//! JSON) to `typed_cedar::__private::__check`. Two copies exist because the module may be
//! macro-expanded (`#[typed_cedar::schema]`): such a `#[macro_export]` macro can't be named by a
//! path inside its own crate, and a non-exported one can't be re-exported to other crates.
//! - `<module>::__typed_cedar_ir`: crate-local, reached by path (`crate::authz::schema`);
//! - `::<crate>::__typed_cedar_ir_<module>`: exported at the crate root, for other crates
//!   (workspace members, integration tests, binaries). Schema modules of one crate therefore
//!   need distinct names.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};

/// The name of the exported callback of schema module `module`.
pub fn exported_name(module: &str) -> proc_macro2::Ident {
    format_ident!("__typed_cedar_ir_{}", module)
}

/// The callbacks for schema module `module`, carrying `hybrid_json` (a serialized
/// [`Hybrid`](crate::codegen::Hybrid)).
pub fn ir_macros(module: &str, hybrid_json: &str) -> TokenStream {
    let exported = exported_name(module);
    quote! {
        #[doc(hidden)]
        #[macro_export]
        macro_rules! #exported {
            ($cb:path { $($t:tt)* }) => { $cb! { ir = #hybrid_json; $($t)* } };
        }
        #[doc(hidden)]
        macro_rules! __typed_cedar_ir_local {
            ($cb:path { $($t:tt)* }) => { $cb! { ir = #hybrid_json; $($t)* } };
        }
        #[doc(hidden)]
        #[allow(unused_imports)]
        pub(crate) use __typed_cedar_ir_local as __typed_cedar_ir;
    }
}
