//! `#[derive(EntityId)]`, `#[derive(Record)]` and `#[derive(CedarValue)]`.

use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use syn::{Data, DeriveInput, Fields, spanned::Spanned};

use crate::{
    attrs::{Attrs, Errors, doc},
    common::{self, FieldCtx, Role, krate, private},
    hybrid, metadata,
};

pub fn entity_id(input: &DeriveInput) -> syn::Result<TokenStream> {
    let k = krate();
    let p = private();
    let ident = &input.ident;
    let attrs = Attrs::parse(&input.attrs, &["entity"])?;
    let Some(entity) = attrs.path("entity")? else {
        return Err(syn::Error::new(
            ident.span(),
            "missing `#[cedar(entity = SomeEntityType)]`: which entity type does this id name?",
        ));
    };
    common::reject_generics(&input.generics, "an entity id type")?;
    let inner = match &input.data {
        Data::Struct(s) if s.fields.len() == 1 => {
            let f = s.fields.iter().next().expect("one field");
            match &f.ident {
                Some(id) => (quote!(#id), f.ty.clone()),
                None => (quote!(0), f.ty.clone()),
            }
        }
        _ => {
            return Err(syn::Error::new(
                ident.span(),
                "`EntityId` derives on a newtype with one field: `struct UserId(Uuid)`",
            ));
        }
    };
    let (field, inner_ty) = inner;
    let construct = match &input.data {
        Data::Struct(s) if matches!(s.fields, Fields::Named(_)) => quote!(Self { #field: v }),
        _ => quote!(Self(v)),
    };

    Ok(quote_spanned! {ident.span()=>
        impl #k::EntityRef for #ident {
            type Entity = #entity;
        }
        impl #k::ValueType for #ident {
            type Kind = #k::kinds::Entity<#entity>;
        }

        impl ::core::convert::From<#ident> for #k::Uid<#entity> {
            fn from(id: #ident) -> Self {
                #k::Uid::new(::std::string::ToString::to_string(&id.#field))
            }
        }

        #p::if_engine! {
            impl #k::ToUid for #ident {
                fn entity_id(&self) -> #p::cedar_policy::EntityId {
                    #p::cedar_policy::EntityId::new(::std::string::ToString::to_string(&self.#field))
                }
            }

            impl #k::CedarValue for #ident {
                fn to_expr(&self) -> #p::cedar_policy::RestrictedExpression {
                    #p::cedar_policy::RestrictedExpression::new_entity_uid(#k::ToUid::uid(self))
                }
            }

            impl ::core::convert::From<#ident> for #p::cedar_policy::EntityUid {
                fn from(id: #ident) -> Self { #k::ToUid::uid(&id) }
            }

            impl ::core::convert::From<&#ident> for #p::cedar_policy::EntityUid {
                fn from(id: &#ident) -> Self { #k::ToUid::uid(id) }
            }

            impl ::core::convert::TryFrom<&#p::cedar_policy::EntityUid> for #ident
            where
                for<'__a> #inner_ty: ::core::str::FromStr,
                for<'__a> <#inner_ty as ::core::str::FromStr>::Err: ::core::fmt::Display,
            {
                type Error = #k::UidError;
                /// Checks the entity type, then parses the id with the inner type's `FromStr`.
                fn try_from(euid: &#p::cedar_policy::EntityUid) -> ::core::result::Result<Self, Self::Error> {
                    #p::check_type::<#entity>(euid)?;
                    let id = euid.id().unescaped();
                    match <#inner_ty as ::core::str::FromStr>::from_str(id) {
                        ::core::result::Result::Ok(v) => ::core::result::Result::Ok(#construct),
                        ::core::result::Result::Err(e) => ::core::result::Result::Err(#k::UidError::InvalidId {
                            type_name: <#entity as #k::EntityType>::TYPE_NAME,
                            id: ::std::string::String::from(id),
                            reason: ::std::string::ToString::to_string(&e),
                        }),
                    }
                }
            }

            impl ::core::convert::TryFrom<#p::cedar_policy::EntityUid> for #ident
            where
                for<'__a> #inner_ty: ::core::str::FromStr,
                for<'__a> <#inner_ty as ::core::str::FromStr>::Err: ::core::fmt::Display,
            {
                type Error = #k::UidError;
                fn try_from(euid: #p::cedar_policy::EntityUid) -> ::core::result::Result<Self, Self::Error> {
                    <Self as ::core::convert::TryFrom<&#p::cedar_policy::EntityUid>>::try_from(&euid)
                }
            }
        }
    })
}

pub fn record(input: &DeriveInput) -> syn::Result<TokenStream> {
    let meta = metadata::get().map_err(|e| syn::Error::new(input.ident.span(), e))?;
    let k = krate();
    let p = private();
    let ident = &input.ident;
    let mut errors = Errors::new();
    let attrs = Attrs::parse(
        &input.attrs,
        &[
            "common_type",
            "namespace",
            "rename_all",
            "schema",
            "__generated",
        ],
    )?;
    let rule = errors.check(attrs.rename_all()).flatten();
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new(
            ident.span(),
            "`Record` derives on structs (Cedar has no sum types)",
        ));
    };
    let fields = common::fields(&data.fields, rule, FieldCtx::Record, &mut errors);
    if fields.iter().any(|f| {
        f.ident.is_none() && matches!(f.role, Role::Attr) && f.name.parse::<usize>().is_ok()
    }) {
        errors.push_spanned(ident, "record fields need names (use a named struct, or `#[cedar(rename = \"...\")]` on each field)");
    }
    let common_type = errors.check(attrs.flag_or_str("common_type")).flatten();
    let name = match &common_type {
        None => {
            if let Some(span) = attrs.span("namespace") {
                errors.push(syn::Error::new(
                    span,
                    "`namespace` applies to common types: add `common_type`",
                ));
            }
            None
        }
        Some(explicit) => {
            let (given, span) = explicit.as_ref().map_or_else(
                || (ident.to_string(), ident.span()),
                |n| (n.value(), n.span()),
            );
            let full = if given.contains("::") {
                given
            } else {
                let (ns, _) = common::namespace(&attrs, &meta)?;
                typed_cedar_ir::names::join(&ns, &given)
            };
            errors
                .check(common::validate_type_name(&full, span))
                .map(|()| full)
        }
    };
    errors.finish()?;

    let generics = &input.generics;
    let (impl_generics, _, where_clause) = generics.split_for_impl();
    let self_ty = common::self_ty(ident, generics);
    let describe_attrs = common::describe_attrs(&fields, &[]);
    let push_values = common::push_values(&fields, &[]);
    let doc = common::opt_string(&doc(&input.attrs));
    let describe = match &name {
        Some(full) => quote! {
            if g.__visit(::core::any::type_name::<Self>()) {
                let fields = <Self as #k::DescribeRecord>::__describe_fields(g);
                g.__define_common(::core::any::type_name::<Self>(), #full, #p::ir::Type::Record(fields), #doc);
            }
            #p::ir::Type::Common(::std::string::String::from(#full))
        },
        None => quote! {
            #p::ir::Type::Record(<Self as #k::DescribeRecord>::__describe_fields(g))
        },
    };
    let check = hybrid::maybe_invoke(input, hybrid::Kind::Record, &meta)?;
    let track = meta.track();

    Ok(quote! {
        const _: () = { #track };

        impl #impl_generics #k::ValueType for #self_ty #where_clause {
            type Kind = #k::kinds::Record<Self>;
        }

        #p::if_engine! {
            impl #impl_generics #k::DescribeRecord for #self_ty #where_clause {
                fn __describe(g: &mut #k::SchemaGen) -> #p::ir::Type { #describe }
                fn __describe_fields(g: &mut #k::SchemaGen) -> #p::ir::Record {
                    let mut attrs = #p::ir::Record::default();
                    #describe_attrs
                    attrs
                }
            }
            impl #impl_generics #k::Record for #self_ty #where_clause {
                fn __fields(&self, out: &mut ::std::vec::Vec<(::std::string::String, #p::cedar_policy::RestrictedExpression)>) {
                    #push_values
                }
            }

            impl #impl_generics #k::CedarValue for #self_ty #where_clause {
                fn to_expr(&self) -> #p::cedar_policy::RestrictedExpression {
                    let mut out = ::std::vec::Vec::new();
                    #k::Record::__fields(self, &mut out);
                    #p::__record_expr(out)
                }
            }
        }

        #check
    })
}

pub fn cedar_value(input: &DeriveInput) -> syn::Result<TokenStream> {
    let k = krate();
    let p = private();
    let ident = &input.ident;
    let attrs = Attrs::parse(&input.attrs, &["as_string", "rename_all"])?;
    let generics = &input.generics;
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();
    match &input.data {
        Data::Struct(s) => {
            if attrs.has("as_string") || attrs.has("rename_all") {
                return Err(syn::Error::new(
                    ident.span(),
                    "`as_string` and `rename_all` apply to unit enums",
                ));
            }
            let mut fields = s.fields.iter();
            let (Some(f), None) = (fields.next(), fields.next()) else {
                return Err(syn::Error::new(
                    ident.span(),
                    "`CedarValue` derives on newtypes (`struct Cents(i64)`) and unit enums with `#[cedar(as_string)]`; implement the trait by hand for other types",
                ));
            };
            let access = match &f.ident {
                Some(id) => quote!(self.#id),
                None => quote!(self.0),
            };
            let t = &f.ty;
            if let Some(msg) = crate::ty::check_value_type(t, false) {
                return Err(syn::Error::new(t.span(), msg));
            }
            Ok(quote_spanned! {t.span()=>
                impl #impl_generics #k::ValueType for #ident #ty_generics #where_clause {
                    type Kind = <#t as #k::ValueType>::Kind;
                }
                #p::if_engine! {
                    impl #impl_generics #k::CedarValue for #ident #ty_generics #where_clause {
                        fn to_expr(&self) -> #p::cedar_policy::RestrictedExpression {
                            #k::CedarValue::to_expr(&#access)
                        }
                    }
                }
            })
        }
        Data::Enum(e) => {
            if !attrs.flag("as_string")? {
                return Err(syn::Error::new(
                    ident.span(),
                    "a unit enum must say what it is in Cedar:\n\
                     - `#[derive(CedarValue)] #[cedar(as_string)]` for a String attribute\n\
                     - `#[derive(Entity)]` for an enumerated entity type",
                ));
            }
            let rule = attrs.rename_all()?;
            let mut errors = Errors::new();
            let mut arms = Vec::new();
            for v in &e.variants {
                if !matches!(v.fields, Fields::Unit) {
                    errors.push_spanned(v, "`as_string` enums have unit variants only");
                    continue;
                }
                let Some(vattrs) = errors.check(Attrs::parse(&v.attrs, &["rename"])) else {
                    continue;
                };
                let rename = errors.check(vattrs.str("rename")).flatten();
                let s = common::cedar_name(&v.ident.to_string(), rename.as_ref(), rule);
                let vi = &v.ident;
                arms.push(quote!(Self::#vi => #s));
            }
            errors.finish()?;
            Ok(quote! {
                impl #impl_generics #k::ValueType for #ident #ty_generics #where_clause {
                    type Kind = #k::kinds::Str;
                }
                #p::if_engine! {
                    impl #impl_generics #k::CedarValue for #ident #ty_generics #where_clause {
                        fn to_expr(&self) -> #p::cedar_policy::RestrictedExpression {
                            let s: &str = match self { #(#arms,)* };
                            #p::cedar_policy::RestrictedExpression::new_string(::std::string::String::from(s))
                        }
                    }
                }
            })
        }
        Data::Union(_) => Err(syn::Error::new(
            ident.span(),
            "unions can't be Cedar values",
        )),
    }
}
