//! `#[derive(Entity)]`.

use std::collections::BTreeSet;

use proc_macro2::TokenStream;
use quote::{ToTokens, quote, quote_spanned};
use syn::{Data, DataEnum, DataStruct, DeriveInput, Path, spanned::Spanned};

use crate::{
    attrs::{Attrs, Errors, doc},
    common::{self, Field, FieldCtx, Role, krate, private},
    hybrid, metadata,
};

const STRUCT_KEYS: &[&str] = &[
    "name",
    "namespace",
    "entity",
    "rename_all",
    "member_of",
    "parents",
    "attr",
    "schema",
    "partial",
    "__generated",
];
const ENUM_KEYS: &[&str] = &["name", "namespace", "rename_all", "schema", "__generated"];

pub fn derive(input: &DeriveInput) -> syn::Result<TokenStream> {
    let meta = metadata::get().map_err(|e| syn::Error::new(input.ident.span(), e))?;
    let body = match &input.data {
        Data::Struct(s) => derive_struct(input, s, &meta)?,
        Data::Enum(e) => derive_enum(input, e, &meta)?,
        Data::Union(_) => {
            return Err(syn::Error::new(
                input.ident.span(),
                "entities can't be unions",
            ));
        }
    };
    let check = hybrid::maybe_invoke(input, hybrid::Kind::Entity, &meta)?;
    let track = meta.track();
    Ok(quote! {
        const _: () = { #track };
        #body
        #check
    })
}

/// Parent field types whose parent entity type can be named without a projection.
/// The parent entity type when visible in the tokens: `Uid<X>`, possibly inside `Option`, `Vec`,
/// sets, `Box<[_]>` or arrays.
fn simple_parent(ty: &syn::Type) -> Option<syn::Type> {
    let t = crate::ty::peel(ty);
    match t {
        syn::Type::Array(a) => return simple_parent(&a.elem),
        syn::Type::Slice(s) => return simple_parent(&s.elem),
        _ => {}
    }
    let syn::Type::Path(p) = t else { return None };
    let seg = p.path.segments.last()?;
    let args: Vec<&syn::Type> = match &seg.arguments {
        syn::PathArguments::AngleBracketed(a) => a
            .args
            .iter()
            .filter_map(|a| {
                if let syn::GenericArgument::Type(t) = a {
                    Some(t)
                } else {
                    None
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    match (seg.ident.to_string().as_str(), args.as_slice()) {
        ("Uid", [inner]) => Some((*inner).clone()),
        ("Option" | "Vec" | "HashSet" | "BTreeSet" | "Box", [inner, ..]) => simple_parent(inner),
        _ => None,
    }
}

fn derive_struct(
    input: &DeriveInput,
    data: &DataStruct,
    meta: &metadata::Metadata,
) -> syn::Result<TokenStream> {
    let k = krate();
    let p = private();
    let ident = &input.ident;
    let mut errors = Errors::new();
    let attrs = Attrs::parse(&input.attrs, STRUCT_KEYS)?;
    let rule = errors.check(attrs.rename_all()).flatten();
    let view_of: Option<Path> = errors.check(attrs.path("entity")).flatten();
    let member_of = errors.check(attrs.list("member_of")).unwrap_or_default();
    let parents_fn: Option<Path> = errors.check(attrs.path("parents")).flatten();
    let partial = errors.check(attrs.flag("partial")).unwrap_or(false);
    let computed = attrs.computed();
    let fields = common::fields(&data.fields, rule, FieldCtx::Entity, &mut errors);

    // Exactly one id field.
    let ids: Vec<&Field> = fields
        .iter()
        .filter(|f| matches!(f.role, Role::Id))
        .collect();
    let id = match ids.as_slice() {
        [one] => Some(*one),
        [] => {
            errors.push_spanned(
                ident,
                "`#[cedar(id)]` is missing: an entity needs exactly one id field",
            );
            None
        }
        [_, second, ..] => {
            errors.push_spanned(&second.ty, "an entity has exactly one `#[cedar(id)]` field");
            None
        }
    };
    let tags: Vec<&Field> = fields
        .iter()
        .filter(|f| matches!(f.role, Role::Tags))
        .collect();
    if let [_, second, ..] = tags.as_slice() {
        errors.push_spanned(
            &second.ty,
            "an entity can have at most one `#[cedar(tags)]` field",
        );
    }

    let generics = &input.generics;
    let (impl_generics, _, where_clause) = generics.split_for_impl();
    let self_ty = common::self_ty(ident, generics);

    // Definition or view.
    let (entity_ty, definition) = match &view_of {
        Some(path) => {
            for key in ["name", "namespace", "member_of"] {
                if let Some(span) = attrs.span(key) {
                    errors.push(syn::Error::new(span, format!("`{key}` belongs on the definition of the entity type, not on a view (`entity = ...`)")));
                }
            }
            (path.to_token_stream(), None)
        }
        None => {
            if !generics.params.is_empty() {
                errors.push_spanned(
                    &input.generics,
                    "an entity definition can't be generic or borrow; define the entity type once and add views with `#[cedar(entity = ...)]`",
                );
            }
            if let Some(span) = attrs.span("partial") {
                errors.push(syn::Error::new(
                    span,
                    "`partial` applies to views (`entity = ...`); a definition owns the shape",
                ));
            }
            let name = errors.check(common::type_name(
                &attrs,
                "name",
                &ident.to_string(),
                ident.span(),
                meta,
            ));
            (quote!(#ident), name)
        }
    };
    errors.finish()?;
    let id = id.expect("checked");

    // --- the shape (shared by definitions and views) ---
    let describe_attrs = common::describe_attrs(&fields, &computed);
    let mut member_of_code = TokenStream::new();
    for f in fields
        .iter()
        .filter(|f| matches!(f.role, Role::Parent { .. }))
    {
        if crate::ty::mentions(&f.ty, "ParentUid") {
            continue;
        }
        let t = &f.ty;
        member_of_code.extend(quote_spanned! {t.span()=>
            let n = g.entity::<<#t as #p::ParentFieldType>::Parent>();
            if !member_of.contains(&n) { member_of.push(n); }
        });
    }
    for m in &member_of {
        member_of_code.extend(quote_spanned! {m.span()=>
            let n = g.entity::<#m>();
            if !member_of.contains(&n) { member_of.push(n); }
        });
    }
    let tags_code = match tags.first() {
        Some(f) => {
            let t = &f.ty;
            quote_spanned!(t.span()=> ::core::option::Option::Some(g.kind::<<#t as #p::TagsType>::Kind>()))
        }
        None => quote!(::core::option::Option::None),
    };
    let doc = common::opt_string(&doc(&input.attrs));
    let shape = quote! {{
        let mut attrs = #p::ir::Record::default();
        #describe_attrs
        let mut member_of: ::std::vec::Vec<::std::string::String> = ::std::vec::Vec::new();
        #member_of_code
        #p::ir::EntityType {
            member_of,
            kind: #p::ir::EntityKind::Standard { attrs, tags: #tags_code },
            doc: #doc,
        }
    }};

    // --- values ---
    let push_values = common::push_values(&fields, &computed);
    let mut parents_code = TokenStream::new();
    let mut checks = TokenStream::new();
    for f in fields
        .iter()
        .filter(|f| matches!(f.role, Role::Parent { .. }))
    {
        let access = &f.access;
        let t = &f.ty;
        parents_code.extend(quote_spanned! {t.span()=>
            #p::ParentValues::__push_parents(&#access, &mut parents);
        });
        // Views always check; definitions check the fields that don't name their parent type
        // (`Uid<X>`), so a missing `member_of = [X]` is reported at the field.
        let needs_check = view_of.is_some() || simple_parent(t).is_none();
        if needs_check && !crate::ty::mentions(&f.ty, "ParentUid") {
            checks.extend(quote_spanned! {t.span()=>
                #p::assert_parent::<#entity_ty, <#t as #p::ParentFieldType>::Parent>();
            });
        }
    }
    if let Some(func) = &parents_fn {
        if view_of.is_none() && member_of.is_empty() {
            return Err(syn::Error::new(
                func.span(),
                "computed parents need their types: add `member_of = [...]`",
            ));
        }
        parents_code.extend(quote_spanned! {func.span()=>
            #p::__collect_parents::<#entity_ty, _>(#func(self), &mut parents);
        });
    }
    let tags_values = match tags.first() {
        Some(f) => {
            let access = &f.access;
            quote!(#p::TagsField::__tags(&#access, &mut tags);)
        }
        None => TokenStream::new(),
    };
    let id_access = &id.access;
    let id_span = id.ty.span();
    let entity_id = quote_spanned! {id_span=> {
        #[allow(unused_imports)]
        use #p::id_value::{ViaDisplay as _, ViaToUid as _};
        (&&#p::id_value::IdWrap(&#id_access)).__entity_id()
    }};

    let view_tokens = quote! {
        fn __view(g: &mut #k::SchemaGen) -> #p::View {
            #p::View {
                rust: ::core::any::type_name::<Self>(),
                entity: ::std::string::String::from(<#entity_ty as #k::EntityType>::TYPE_NAME),
                decl: #shape,
                partial: #partial,
            }
        }
    };

    let parent_check = (!checks.is_empty()).then(|| {
        quote! {
            const _: () = {
                fn check_parents #impl_generics () #where_clause { #checks }
            };
        }
    });
    let common_impls = quote! {
        impl #impl_generics #k::EntityRef for #self_ty #where_clause {
            type Entity = #entity_ty;
        }

        #parent_check

        #p::if_engine! {
            impl #impl_generics #k::ToUid for #self_ty #where_clause {
                fn entity_id(&self) -> #p::cedar_policy::EntityId { #entity_id }
                fn __entity(&self) -> ::core::option::Option<#p::cedar_policy::Entity> {
                    ::core::option::Option::Some(#k::ToEntity::to_entity(self))
                }
            }

            impl #impl_generics #k::ToEntity for #self_ty #where_clause {
                fn to_entity(&self) -> #p::cedar_policy::Entity {
                    let mut attrs = ::std::vec::Vec::new();
                    {
                        let out = &mut attrs;
                        #push_values
                    }
                    let mut parents: ::std::vec::Vec<#p::cedar_policy::EntityUid> = ::std::vec::Vec::new();
                    #parents_code
                    let mut tags = ::std::vec::Vec::new();
                    #tags_values
                    #p::__new_entity(#k::ToUid::uid(self), attrs, parents, tags)
                }
            }
            impl #impl_generics #k::DescribeView for #self_ty #where_clause {
                #view_tokens
            }
        }
    };

    let Some(name) = definition else {
        return Ok(common_impls);
    };

    // --- definition-only impls ---
    let full = &name.full;
    let lazy = common::lazy_static(
        quote!(#p::cedar_policy::EntityTypeName),
        quote!(#p::type_name(#full)),
    );
    // One rule: a parent field typed `Uid<X>` (possibly in a collection or `Option`) declares `X`;
    // any other parent type is listed in `member_of = [X]`. (`impl ParentOf<Me> for <T as
    // ParentFieldType>::Parent` doesn't reliably normalize during coherence.)
    let mut targets: Vec<(String, TokenStream)> = Vec::new();
    for f in fields
        .iter()
        .filter(|f| matches!(f.role, Role::Parent { .. }))
    {
        if crate::ty::mentions(&f.ty, "ParentUid") {
            continue;
        }
        let t = &f.ty;
        if let Some(x) = simple_parent(t) {
            targets.push((
                x.to_token_stream().to_string(),
                quote_spanned!(t.span()=> #x),
            ));
        }
    }
    for m in &member_of {
        targets.push((
            m.to_token_stream().to_string(),
            quote_spanned!(m.span()=> #m),
        ));
    }
    let mut seen = BTreeSet::new();
    targets.retain(|(key, _)| seen.insert(key.clone()));
    let mut parent_impls = TokenStream::new();
    for (_, t) in &targets {
        parent_impls.extend(quote_spanned! {t.span()=> impl #k::ParentOf<#ident> for #t {} });
    }

    Ok(quote! {
        impl #k::EntityType for #ident {
            const TYPE_NAME: &'static str = #full;
        }
        #p::if_engine! {
            impl #k::CedarEntityType for #ident {
                fn type_name() -> &'static #p::cedar_policy::EntityTypeName { #lazy }
            }
            impl #k::DescribeEntity for #ident {
                fn __describe(g: &mut #k::SchemaGen) {
                    let decl = #shape;
                    g.__define_entity(::core::any::type_name::<Self>(), #full, decl);
                }
            }
        }
        impl #p::StandardEntity for #ident {}
        #parent_impls
        #common_impls
    })
}

fn derive_enum(
    input: &DeriveInput,
    data: &DataEnum,
    meta: &metadata::Metadata,
) -> syn::Result<TokenStream> {
    let k = krate();
    let p = private();
    let ident = &input.ident;
    let mut errors = Errors::new();
    let attrs = Attrs::parse(&input.attrs, ENUM_KEYS)?;
    let rule = errors.check(attrs.rename_all()).flatten();
    if !input.generics.params.is_empty() {
        errors.push_spanned(&input.generics, "an enum entity type can't be generic");
    }
    if data.variants.is_empty() {
        errors.push_spanned(ident, "an enum entity type needs at least one variant");
    }
    let mut variants = Vec::new();
    let mut seen = BTreeSet::new();
    for v in &data.variants {
        if !matches!(v.fields, syn::Fields::Unit) {
            errors.push(syn::Error::new(
                v.span(),
                "enum entity types cannot carry data\n\
                 note: Cedar enumerated entity types are a fixed list of ids\n\
                 help: use `#[derive(CedarValue)] #[cedar(as_string)]` for a String attribute instead",
            ));
            continue;
        }
        let Some(vattrs) = errors.check(Attrs::parse(&v.attrs, &["rename"])) else {
            continue;
        };
        let rename = errors.check(vattrs.str("rename")).flatten();
        let id = common::cedar_name(&v.ident.to_string(), rename.as_ref(), rule);
        if !seen.insert(id.clone()) {
            errors.push_spanned(&v.ident, format!("duplicate enum id {id:?}"));
        }
        variants.push((v.ident.clone(), id));
    }
    let name = errors.check(common::type_name(
        &attrs,
        "name",
        &ident.to_string(),
        ident.span(),
        meta,
    ));
    errors.finish()?;
    let name = name.expect("checked");
    let full = &name.full;
    let lazy = common::lazy_static(
        quote!(#p::cedar_policy::EntityTypeName),
        quote!(#p::type_name(#full)),
    );
    let idents: Vec<_> = variants.iter().map(|(i, _)| i).collect();
    let ids: Vec<_> = variants.iter().map(|(_, id)| id).collect();
    let doc = common::opt_string(&doc(&input.attrs));

    Ok(quote! {
        impl #k::EntityType for #ident {
            const TYPE_NAME: &'static str = #full;
        }
        impl #k::EntityRef for #ident {
            type Entity = Self;
        }
        impl #k::ValueType for #ident {
            type Kind = #k::kinds::Entity<Self>;
        }
        #p::if_engine! {
            impl #k::CedarEntityType for #ident {
                fn type_name() -> &'static #p::cedar_policy::EntityTypeName { #lazy }
            }
            impl #k::DescribeEntity for #ident {
                fn __describe(g: &mut #k::SchemaGen) {
                    g.__define_entity(::core::any::type_name::<Self>(), #full, #p::ir::EntityType {
                        member_of: ::std::vec::Vec::new(),
                        kind: #p::ir::EntityKind::Enum(::std::vec![#(::std::string::String::from(#ids)),*]),
                        doc: #doc,
                    });
                }
            }
        }

        impl #ident {
            /// The Cedar ids of every value.
            pub const CEDAR_IDS: &'static [&'static str] = &[#(#ids),*];

            /// The Cedar id of this value.
            pub fn cedar_id(&self) -> &'static str {
                match self { #(Self::#idents => #ids,)* }
            }
        }

        #p::if_engine! {
            impl #k::ToUid for #ident {
                fn entity_id(&self) -> #p::cedar_policy::EntityId {
                    #p::cedar_policy::EntityId::new(self.cedar_id())
                }
                fn __entity(&self) -> ::core::option::Option<#p::cedar_policy::Entity> {
                    ::core::option::Option::Some(#k::ToEntity::to_entity(self))
                }
            }

            impl #k::ToEntity for #ident {
                fn to_entity(&self) -> #p::cedar_policy::Entity {
                    #p::cedar_policy::Entity::new_no_attrs(#k::ToUid::uid(self), ::std::collections::HashSet::new())
                }
            }

            impl #k::CedarValue for #ident {
                fn to_expr(&self) -> #p::cedar_policy::RestrictedExpression {
                    #p::cedar_policy::RestrictedExpression::new_entity_uid(#k::ToUid::uid(self))
                }
            }

            impl ::core::convert::From<#ident> for #p::cedar_policy::EntityUid {
                fn from(v: #ident) -> Self { #k::ToUid::uid(&v) }
            }

            impl ::core::convert::TryFrom<&#p::cedar_policy::EntityUid> for #ident {
                type Error = #k::UidError;
                fn try_from(euid: &#p::cedar_policy::EntityUid) -> ::core::result::Result<Self, Self::Error> {
                    #p::check_type::<Self>(euid)?;
                    ::core::str::FromStr::from_str(euid.id().unescaped())
                }
            }
        }

        impl ::core::str::FromStr for #ident {
            type Err = #k::UidError;
            /// Parses a Cedar id (`"public"`).
            fn from_str(id: &str) -> ::core::result::Result<Self, Self::Err> {
                match id {
                    #(#ids => ::core::result::Result::Ok(Self::#idents),)*
                    other => ::core::result::Result::Err(#k::UidError::InvalidId {
                        type_name: #full,
                        id: ::std::string::String::from(other),
                        reason: ::std::format!("expected one of {:?}", Self::CEDAR_IDS),
                    }),
                }
            }
        }
    })
}
