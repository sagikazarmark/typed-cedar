//! `#[derive(Action)]`, `#[derive(ActionGroup)]` and `#[derive(ActionSet)]`.

use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use syn::{Data, DeriveInput, Fields, spanned::Spanned};

use crate::{
    attrs::{Attrs, Errors, doc},
    common::{self, FieldCtx, Role, krate, private},
    hybrid, metadata,
};

const ACTION_KEYS: &[&str] = &[
    "id",
    "name",
    "namespace",
    "principal",
    "resource",
    "context",
    "member_of",
    "rename_all",
    "schema",
    "__generated",
];

fn uid_fn(ns: &str, id: &str) -> TokenStream {
    let p = private();
    let lazy = common::lazy_static(
        quote!(#p::cedar_policy::EntityUid),
        quote!(#p::__action_uid(#ns, #id)),
    );
    quote! {
        fn uid() -> &'static #p::cedar_policy::EntityUid { #lazy }
    }
}

fn member_of_code(input: &DeriveInput, member_of: &[syn::Path]) -> (TokenStream, TokenStream) {
    let p = private();
    let checks = member_of.iter().map(|m| {
        quote_spanned! {m.span()=> #p::assert_action_parent::<#m>(); }
    });
    let regs = member_of.iter().map(|m| {
        quote_spanned! {m.span()=> <#m as #p::DescribeActionParent>::__register(g) }
    });
    (
        common::type_checks(input, checks.collect()),
        quote!(::std::vec![#(#regs),*]),
    )
}

pub fn action(input: &DeriveInput) -> syn::Result<TokenStream> {
    let meta = metadata::get().map_err(|e| syn::Error::new(input.ident.span(), e))?;
    let k = krate();
    let p = private();
    let ident = &input.ident;
    let mut errors = Errors::new();
    let attrs = Attrs::parse(&input.attrs, ACTION_KEYS)?;
    let rule = errors.check(attrs.rename_all()).flatten();
    let principals = errors.check(attrs.list("principal")).unwrap_or_default();
    let resources = errors.check(attrs.list("resource")).unwrap_or_default();
    let member_of = errors.check(attrs.list("member_of")).unwrap_or_default();
    let context = errors.check(attrs.path("context")).flatten();
    if principals.is_empty() {
        errors.push_spanned(ident, "an action needs `principal = [...]` (who can do it); for a parent-only action use `#[derive(ActionGroup)]`");
    }
    if resources.is_empty() {
        errors.push_spanned(ident, "an action needs `resource = [...]` (what it is done to); for a parent-only action use `#[derive(ActionGroup)]`");
    }
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new(
            ident.span(),
            "actions are structs whose fields are the request context",
        ));
    };
    let name = errors.check(common::action_name(&attrs, ident, &meta));

    // The context: the fields, or a single field holding `context = T`.
    let (describe_context, push_context) = match &context {
        Some(ctx) => {
            let mut it = data.fields.iter();
            match (it.next(), it.next()) {
                (Some(f), None) => {
                    let access = match &f.ident {
                        Some(i) => quote!(self.#i),
                        None => quote!(self.0),
                    };
                    let t = &f.ty;
                    (
                        quote_spanned!(ctx.span()=> g.record::<#ctx>()),
                        quote_spanned!(t.span()=> #k::Record::__fields(&#access, out);),
                    )
                }
                _ => {
                    errors.push_spanned(ctx, "with `context = T`, the action holds the context in one field: `struct EditPhoto(pub RequestInfo);`");
                    return Err(errors.finish().unwrap_err());
                }
            }
        }
        None => {
            let fields = common::fields(&data.fields, rule, FieldCtx::Record, &mut errors);
            for f in &fields {
                if f.ident.is_none()
                    && matches!(f.role, Role::Attr)
                    && f.name.parse::<usize>().is_ok()
                {
                    errors.push_spanned(&f.ty, "context fields need names; for a shared context use `#[cedar(context = T)]` with `struct Action(pub T);`");
                }
            }
            let describe = common::describe_attrs(&fields, &[]);
            let push = common::push_values(&fields, &[]);
            (
                quote!({
                    let mut attrs = #p::ir::Record::default();
                    #describe
                    #p::ir::Type::Record(attrs)
                }),
                push,
            )
        }
    };
    errors.finish()?;
    let (ns, id, _) = name.expect("checked");

    let generics = &input.generics;
    let (impl_generics, _, where_clause) = generics.split_for_impl();
    let self_ty = common::self_ty(ident, generics);
    let uid = uid_fn(&ns, &id);
    let (parent_checks, member_of) = member_of_code(input, &member_of);
    let doc = common::opt_string(&doc(&input.attrs));
    let principal_names = principals
        .iter()
        .map(|t| quote_spanned!(t.span()=> <#t as #k::EntityType>::TYPE_NAME));
    let resource_names = resources
        .iter()
        .map(|t| quote_spanned!(t.span()=> <#t as #k::EntityType>::TYPE_NAME));
    let principal_regs = principals
        .iter()
        .map(|t| quote_spanned!(t.span()=> g.entity::<#t>()));
    let resource_regs = resources
        .iter()
        .map(|t| quote_spanned!(t.span()=> g.entity::<#t>()));
    let role_impls = principals
        .iter()
        .map(|t| quote_spanned!(t.span()=> impl #impl_generics #k::PrincipalOf<#self_ty> for #t #where_clause {}))
        .chain(resources.iter().map(|t| quote_spanned!(t.span()=> impl #impl_generics #k::ResourceOf<#self_ty> for #t #where_clause {})));
    let unit = matches!(data.fields, Fields::Unit) && generics.params.is_empty();
    let unit_fn = unit.then(|| {
        quote! {
            fn __unit() -> ::core::option::Option<Self> { ::core::option::Option::Some(Self) }
        }
    });
    let check = hybrid::maybe_invoke(input, hybrid::Kind::Action, &meta)?;
    let track = meta.track();

    Ok(quote! {
        const _: () = { #track };

        impl #impl_generics #k::Action for #self_ty #where_clause {
            const NAMESPACE: &'static str = #ns;
            const ID: &'static str = #id;
            #unit_fn
        }

        impl #impl_generics #p::ActionParent for #self_ty #where_clause {}
        #parent_checks
        #(#role_impls)*
        #check

        #p::if_engine! {
            impl #impl_generics #k::CedarAction for #self_ty #where_clause {
                #uid
                fn to_context(&self) -> #p::cedar_policy::Context {
                    let mut fields = ::std::vec::Vec::new();
                    {
                        let out = &mut fields;
                        #push_context
                    }
                    #p::__context(fields)
                }
                fn __principal_types() -> &'static [&'static str] { &[#(#principal_names),*] }
                fn __resource_types() -> &'static [&'static str] { &[#(#resource_names),*] }
            }

            impl #impl_generics #k::DescribeAction for #self_ty #where_clause {
                fn __describe(g: &mut #k::SchemaGen) {
                    let principals = ::std::vec![#(#principal_regs),*];
                    let resources = ::std::vec![#(#resource_regs),*];
                    let context = #describe_context;
                    let member_of = #member_of;
                    g.__define_action(::core::any::type_name::<Self>(), #ns, #id, #p::ir::Action {
                        member_of,
                        applies_to: ::core::option::Option::Some(#p::ir::AppliesTo { principals, resources, context }),
                        doc: #doc,
                        external: false,
                    });
                }
            }

            impl #impl_generics #p::DescribeActionParent for #self_ty #where_clause {
                fn __register(g: &mut #k::SchemaGen) -> #p::ir::ActionRef {
                    g.action::<Self>();
                    #p::ir::ActionRef::new(#ns, #id)
                }
            }
        }
    })
}

pub fn action_group(input: &DeriveInput) -> syn::Result<TokenStream> {
    let meta = metadata::get().map_err(|e| syn::Error::new(input.ident.span(), e))?;
    let k = krate();
    let p = private();
    let ident = &input.ident;
    let attrs = Attrs::parse(
        &input.attrs,
        &[
            "id",
            "name",
            "namespace",
            "member_of",
            "schema",
            "__generated",
        ],
    )?;
    common::reject_generics(&input.generics, "an action group")?;
    let (ns, id, _) = common::action_name(&attrs, ident, &meta)?;
    let (parent_checks, member_of) = member_of_code(input, &attrs.list("member_of")?);
    let uid = uid_fn(&ns, &id);
    let doc = common::opt_string(&doc(&input.attrs));
    let track = meta.track();
    Ok(quote! {
        const _: () = { #track };

        impl #k::ActionGroup for #ident {
            const NAMESPACE: &'static str = #ns;
            const ID: &'static str = #id;
        }
        impl #p::ActionParent for #ident {}
        #parent_checks

        #p::if_engine! {
            impl #k::CedarActionGroup for #ident {
                #uid
            }
            impl #k::DescribeActionGroup for #ident {
                fn __describe(g: &mut #k::SchemaGen) {
                    let member_of = #member_of;
                    g.__define_action(::core::any::type_name::<Self>(), #ns, #id, #p::ir::Action {
                        member_of,
                        applies_to: ::core::option::Option::None,
                        doc: #doc,
                        external: false,
                    });
                }
            }

            impl #p::DescribeActionParent for #ident {
                fn __register(g: &mut #k::SchemaGen) -> #p::ir::ActionRef {
                    g.action_group::<Self>();
                    #p::ir::ActionRef::new(#ns, #id)
                }
            }
        }
    })
}

pub fn action_set(input: &DeriveInput) -> syn::Result<TokenStream> {
    let k = krate();
    let p = private();
    let ident = &input.ident;
    Attrs::parse(&input.attrs, &[])?;
    common::reject_generics(&input.generics, "an action set")?;
    let Data::Enum(data) = &input.data else {
        return Err(syn::Error::new(
            ident.span(),
            "`ActionSet` derives on enums whose variants wrap action types: `enum PhotoAction { ViewPhoto(ViewPhoto) }`",
        ));
    };
    let mut errors = Errors::new();
    let mut variants = Vec::new();
    for v in &data.variants {
        match &v.fields {
            Fields::Unnamed(f) if f.unnamed.len() == 1 => {
                variants.push((v.ident.clone(), f.unnamed[0].ty.clone()));
            }
            _ => errors.push_spanned(
                v,
                "each variant wraps one action type: `ViewPhoto(ViewPhoto)`",
            ),
        }
    }
    errors.finish()?;
    let vis: Vec<_> = variants.iter().map(|(i, _)| i).collect();
    let tys: Vec<_> = variants.iter().map(|(_, t)| t).collect();

    let from_impls = variants.iter().map(|(v, t)| {
        quote_spanned! {t.span()=>
            impl ::core::convert::From<#t> for #ident {
                fn from(a: #t) -> Self { Self::#v(a) }
            }
        }
    });
    let deser_bounds = tys
        .iter()
        .map(|t| quote!(for<'__de> #t: #p::serde::Deserialize<'__de>));

    Ok(quote! {
        #p::if_engine! {
            impl #k::ActionSet for #ident {
                fn uid(&self) -> &'static #p::cedar_policy::EntityUid {
                    match self { #(Self::#vis(_) => <#tys as #k::CedarAction>::uid(),)* }
                }
                fn to_context(&self) -> #p::cedar_policy::Context {
                    match self { #(Self::#vis(a) => #k::CedarAction::to_context(a),)* }
                }
                fn __applies_to(&self) -> (&'static [&'static str], &'static [&'static str]) {
                    match self {
                        #(Self::#vis(_) => (<#tys as #k::CedarAction>::__principal_types(), <#tys as #k::CedarAction>::__resource_types()),)*
                    }
                }
            }
            impl #k::DescribeActionSet for #ident {
                fn schema() -> #k::SchemaBuilder {
                    #k::SchemaBuilder::new().action_set::<Self>()
                }
                fn __describe(g: &mut #k::SchemaGen) {
                    #(g.action::<#tys>();)*
                }
            }
        }

        #(#from_impls)*

        impl #ident {
            /// The Cedar ids of every action in the set.
            pub const CEDAR_IDS: &'static [&'static str] = &[#(<#tys as #k::Action>::ID),*];

            /// The Cedar id of the held action.
            pub fn cedar_id(&self) -> &'static str {
                match self { #(Self::#vis(_) => <#tys as #k::Action>::ID,)* }
            }

            /// Parses an action without context (a unit struct) from its Cedar id.
            pub fn from_id(id: &str) -> ::core::result::Result<Self, #k::ActionIdError> {
                #(
                    if id == <#tys as #k::Action>::ID {
                        return match <#tys as #k::Action>::__unit() {
                            ::core::option::Option::Some(a) => ::core::result::Result::Ok(Self::#vis(a)),
                            ::core::option::Option::None => ::core::result::Result::Err(#k::ActionIdError::NeedsContext(::std::string::String::from(id))),
                        };
                    }
                )*
                ::core::result::Result::Err(#k::ActionIdError::Unknown(::std::string::String::from(id)))
            }
        }

        impl ::core::str::FromStr for #ident {
            type Err = #k::ActionIdError;
            fn from_str(id: &str) -> ::core::result::Result<Self, Self::Err> {
                Self::from_id(id)
            }
        }

        #p::if_engine! {
            impl #ident {
                /// A schema builder with every action of the set as a root.
                pub fn schema() -> #k::SchemaBuilder {
                    <Self as #k::DescribeActionSet>::schema()
                }

                /// Parses an action from its Cedar id and a JSON context. Every action type of the set
                /// must implement `serde::Deserialize` (with field names matching the Cedar names).
                pub fn from_id_and_context(
                    id: &str,
                    context: #p::serde_json::Value,
                ) -> ::core::result::Result<Self, #k::ActionIdError>
                where
                    #(#deser_bounds,)*
                {
                    #(
                        if id == <#tys as #k::Action>::ID {
                            return #p::serde_json::from_value::<#tys>(context)
                                .map(Self::#vis)
                                .map_err(|e| #k::ActionIdError::InvalidContext {
                                    id: ::std::string::String::from(id),
                                    reason: ::std::string::ToString::to_string(&e),
                                });
                        }
                    )*
                    ::core::result::Result::Err(#k::ActionIdError::Unknown(::std::string::String::from(id)))
                }
            }

            impl ::core::convert::TryFrom<&#p::cedar_policy::EntityUid> for #ident {
                type Error = #k::ActionIdError;
                /// Parses an action without context from its uid.
                fn try_from(uid: &#p::cedar_policy::EntityUid) -> ::core::result::Result<Self, Self::Error> {
                    #(
                        if uid == <#tys as #k::CedarAction>::uid() {
                            return Self::from_id(<#tys as #k::Action>::ID);
                        }
                    )*
                    ::core::result::Result::Err(#k::ActionIdError::Unknown(::std::string::ToString::to_string(uid)))
                }
            }
        }
    })
}
