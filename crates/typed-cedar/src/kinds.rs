//! Cedar types at the type level.
//!
//! Every [`ValueType`](crate::ValueType) names its Cedar type with one of these markers. They
//! drive schema generation, and compile-time schema checks compare them: a field whose kind is
//! [`Str`] where the schema says `Long` is a type error naming both.

use std::marker::PhantomData;

/// `String`.
pub struct Str;
/// `Long`.
pub struct Long;
/// `Bool`.
pub struct Bool;
/// `Set<K>`.
pub struct Set<K>(PhantomData<fn() -> K>);
/// An entity reference to `E`.
pub struct Entity<E>(PhantomData<fn() -> E>);
/// A record (inline or a common type), defined by a `#[derive(Record)]` type.
pub struct Record<R: ?Sized>(PhantomData<fn() -> Box<R>>);
/// `ipaddr`.
pub struct IpAddr;
/// `decimal`.
pub struct Decimal;
/// `datetime`.
pub struct Datetime;
/// `duration`.
pub struct Duration;

#[cfg(feature = "engine")]
pub use description::Kind;

#[cfg(feature = "engine")]
mod description {
    use super::*;
    use typed_cedar_ir as ir;

    use crate::{DescribeEntity, SchemaGen};

    /// A Cedar type, at the type level.
    pub trait Kind: 'static {
        /// The Cedar type, registering whatever it references.
        #[doc(hidden)]
        fn __describe(generator: &mut SchemaGen) -> ir::Type;
    }

    impl Kind for Str {
        fn __describe(_: &mut SchemaGen) -> ir::Type {
            ir::Type::String
        }
    }

    impl Kind for Long {
        fn __describe(_: &mut SchemaGen) -> ir::Type {
            ir::Type::Long
        }
    }

    impl Kind for Bool {
        fn __describe(_: &mut SchemaGen) -> ir::Type {
            ir::Type::Bool
        }
    }

    impl<K: Kind> Kind for Set<K> {
        fn __describe(g: &mut SchemaGen) -> ir::Type {
            ir::Type::Set(Box::new(K::__describe(g)))
        }
    }

    impl<E: DescribeEntity> Kind for Entity<E> {
        fn __describe(g: &mut SchemaGen) -> ir::Type {
            ir::Type::Entity(g.entity::<E>())
        }
    }

    impl<R: crate::DescribeRecord + ?Sized + 'static> Kind for Record<R> {
        fn __describe(g: &mut SchemaGen) -> ir::Type {
            R::__describe(g)
        }
    }

    macro_rules! extension {
        ($($ty:ident = $name:literal),*) => {$(
            impl Kind for $ty {
                fn __describe(_: &mut SchemaGen) -> ir::Type { ir::Type::Extension($name.into()) }
            }
        )*};
    }
    extension!(
        IpAddr = "ipaddr",
        Decimal = "decimal",
        Datetime = "datetime",
        Duration = "duration"
    );
}
