//! `entity_type!`: attribute-less entity types without a struct.

use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use syn::{
    Attribute, Ident, LitStr, Path, Token, Visibility, bracketed,
    parse::{Parse, ParseStream},
    punctuated::Punctuated,
    spanned::Spanned,
};

use crate::{
    attrs::doc,
    common::{self, krate, private},
    metadata,
};

struct Decl {
    attrs: Vec<Attribute>,
    vis: Visibility,
    external: bool,
    ident: Ident,
    name: Option<LitStr>,
    parents: Vec<Path>,
}

struct Decls(Vec<Decl>);

impl Parse for Decls {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut out = Vec::new();
        while !input.is_empty() {
            let attrs = input.call(Attribute::parse_outer)?;
            let vis: Visibility = input.parse()?;
            let external = if input.peek(Ident)
                && input.fork().parse::<Ident>()? == "external"
                && input.peek2(Ident)
            {
                input.parse::<Ident>()?;
                true
            } else {
                false
            };
            let ident: Ident = input.parse()?;
            let name = if input.peek(Token![=]) {
                input.parse::<Token![=]>()?;
                Some(input.parse::<LitStr>()?)
            } else {
                None
            };
            let parents = if input.peek(Token![in]) {
                input.parse::<Token![in]>()?;
                let content;
                bracketed!(content in input);
                let list: Punctuated<Path, Token![,]> =
                    content.parse_terminated(Path::parse, Token![,])?;
                list.into_iter().collect()
            } else {
                Vec::new()
            };
            out.push(Decl {
                attrs,
                vis,
                external,
                ident,
                name,
                parents,
            });
            if input.is_empty() {
                break;
            }
            input.parse::<Token![;]>()?;
        }
        Ok(Self(out))
    }
}

pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
    let decls: Decls = syn::parse2(input)?;
    let meta = metadata::get().map_err(|e| syn::Error::new(proc_macro2::Span::call_site(), e))?;
    let k = krate();
    let p = private();
    let mut out = meta.track();
    out = quote!(const _: () = { #out };);
    for d in decls.0 {
        let Decl {
            attrs,
            vis,
            external,
            ident,
            name,
            parents,
        } = d;
        let full = match &name {
            Some(n) => {
                common::validate_type_name(&n.value(), n.span())?;
                n.value()
            }
            None => {
                let full = typed_cedar_ir::names::join(
                    meta.namespace.as_deref().unwrap_or(""),
                    &ident.to_string(),
                );
                common::validate_type_name(&full, ident.span())?;
                full
            }
        };
        if external && !parents.is_empty() {
            // Allowed by Cedar (`external entity A in [B]`), kept for completeness.
        }
        let doc = common::opt_string(&doc(&attrs));
        let lazy = common::lazy_static(
            quote!(#p::cedar_policy::EntityTypeName),
            quote!(#p::type_name(#full)),
        );
        let regs = parents
            .iter()
            .map(|m| quote_spanned!(m.span()=> g.entity::<#m>()));
        let kind = if external {
            quote!(#p::ir::EntityKind::External)
        } else {
            quote!(#p::ir::EntityKind::Standard { attrs: #p::ir::Record::default(), tags: ::core::option::Option::None })
        };
        let parent_impls = parents
            .iter()
            .map(|m| quote_spanned!(m.span()=> impl #k::ParentOf<#ident> for #m {}));
        let doc_line = format!(" The Cedar entity type `{full}`.");
        out.extend(quote! {
            #(#attrs)*
            #[doc = ""]
            #[doc = #doc_line]
            #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
            #vis struct #ident;

            impl #k::EntityType for #ident {
                const TYPE_NAME: &'static str = #full;
            }
            #p::if_engine! {
                impl #k::CedarEntityType for #ident {
                    fn type_name() -> &'static #p::cedar_policy::EntityTypeName { #lazy }
                }
                impl #k::DescribeEntity for #ident {
                    fn __describe(g: &mut #k::SchemaGen) {
                        let member_of = ::std::vec![#(#regs),*];
                        g.__define_entity(::core::any::type_name::<Self>(), #full, #p::ir::EntityType {
                            member_of,
                            kind: #kind,
                            doc: #doc,
                        });
                    }
                }
            }
            impl #p::StandardEntity for #ident {}
            #(#parent_impls)*
        });
    }
    Ok(out)
}
