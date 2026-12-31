//! Schema model -> derive-annotated Rust.

use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::{Ident, Span, TokenStream};
use quote::{format_ident, quote};
use typed_cedar_ir::{self as ir, codegen::Names, names};

use crate::Error;

#[derive(Clone, Debug, Default)]
pub(crate) struct Options {
    pub entity_structs: bool,
    pub id_types: BTreeMap<String, String>,
    pub derives: Vec<String>,
    pub derive_for: BTreeMap<String, Vec<String>>,
    pub modules: BTreeMap<String, String>,
}

/// Generated items, grouped by module path.
#[derive(Default)]
struct Tree {
    items: TokenStream,
    children: BTreeMap<String, Tree>,
}

impl Tree {
    fn at(&mut self, path: &[String]) -> &mut Tree {
        match path.split_first() {
            None => self,
            Some((first, rest)) => self.children.entry(first.clone()).or_default().at(rest),
        }
    }

    fn render(self) -> TokenStream {
        let mut out = self.items;
        for (name, child) in self.children {
            let ident = ident(&name);
            let inner = child.render();
            out.extend(quote! {
                pub mod #ident {
                    #![allow(clippy::all, unused_imports)]
                    #inner
                }
            });
        }
        out
    }
}

fn ident(s: &str) -> Ident {
    match s.strip_prefix("r#") {
        Some(raw) => Ident::new_raw(raw, Span::call_site()),
        None => Ident::new(s, Span::call_site()),
    }
}

fn parse_path(s: &str) -> Result<syn::Path, Error> {
    syn::parse_str(s).map_err(|_| Error::new(format!("`{s}` is not a Rust path")))
}

fn doc_attrs(doc: Option<&String>) -> TokenStream {
    let Some(doc) = doc else {
        return TokenStream::new();
    };
    let lines = doc.lines().map(|l| format!(" {l}"));
    quote!(#(#[doc = #lines])*)
}

pub(crate) struct Output {
    pub code: TokenStream,
    pub names: Names,
}

pub(crate) fn generate(schema: &ir::Schema, opts: &Options) -> Result<Output, Error> {
    let names = Names::compute(schema, &opts.modules);
    let source = schema.to_cedarschema();
    let mut g = Gen {
        opts,
        names: &names,
        tree: Tree::default(),
    };
    for (ns, n) in &schema.namespaces {
        g.namespace(ns, n)?;
    }
    let mut tree = g.tree;
    let body = std::mem::take(&mut tree.items);
    let modules = tree.render();
    let p = quote!(::typed_cedar::__private);
    let src = &source;
    let code = quote! {
        /// The Cedar schema this module was generated from.
        pub const SCHEMA_SOURCE: &str = #src;

        #p::if_engine! {
            /// The schema, parsed once.
            pub fn schema() -> &'static #p::cedar_policy::Schema {
                static SCHEMA: #p::LazyLock<#p::cedar_policy::Schema> =
                    #p::LazyLock::new(|| #p::parse_schema(SCHEMA_SOURCE));
                &SCHEMA
            }
        }

        #body
        #modules
    };
    Ok(Output { code, names })
}

struct Gen<'a> {
    opts: &'a Options,
    names: &'a Names,
    tree: Tree,
}

/// Where code is being generated: the module and the identifiers taken in it.
struct Scope {
    module: Vec<String>,
    used: BTreeSet<String>,
    extra: TokenStream,
}

impl Scope {
    fn unique(&mut self, base: &str) -> String {
        let mut candidate = base.to_owned();
        let mut i = 2;
        while !self.used.insert(candidate.clone()) {
            candidate = format!("{base}{i}");
            i += 1;
        }
        candidate
    }

    /// A Rust path (relative to the schema root) as seen from this module.
    fn path(&self, rel: &str) -> TokenStream {
        let segs: Vec<&str> = rel.split("::").collect();
        let (module, item) = segs.split_at(segs.len() - 1);
        if module
            .iter()
            .copied()
            .eq(self.module.iter().map(String::as_str))
        {
            let i = ident(item[0]);
            return quote!(#i);
        }
        let supers = self.module.iter().map(|_| quote!(super::));
        let segs = segs.iter().map(|s| ident(s));
        quote!(#(#supers)* #(#segs)::*)
    }
}

impl Gen<'_> {
    fn derives(&self, cedar_name: &str, base: &[&str]) -> Result<TokenStream, Error> {
        let mut all: Vec<String> = base.iter().map(|s| (*s).to_owned()).collect();
        for d in self
            .opts
            .derives
            .iter()
            .chain(self.opts.derive_for.get(cedar_name).into_iter().flatten())
        {
            if !all.contains(d) {
                all.push(d.clone());
            }
        }
        let paths = all
            .iter()
            .map(|d| parse_path(d))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(quote!(#[derive(#(#paths),*)]))
    }

    /// Whether the derives of a declaration include serde (field renames are then mirrored).
    fn has_serde(&self, cedar_name: &str) -> bool {
        self.opts
            .derives
            .iter()
            .chain(self.opts.derive_for.get(cedar_name).into_iter().flatten())
            .any(|d| d.ends_with("Serialize") || d.ends_with("Deserialize"))
    }

    fn namespace(&mut self, ns: &str, n: &ir::Namespace) -> Result<(), Error> {
        let module = self.names.modules.get(ns).cloned().unwrap_or_default();
        let mut used = BTreeSet::new();
        let ns_paths = self
            .names
            .entities
            .iter()
            .chain(&self.names.commons)
            .chain(&self.names.actions);
        for (_, rel) in ns_paths {
            let segs: Vec<&str> = rel.split("::").collect();
            if segs[..segs.len() - 1]
                .iter()
                .copied()
                .eq(module.iter().map(String::as_str))
            {
                used.insert(segs[segs.len() - 1].to_owned());
            }
        }
        used.insert("Actions".to_owned());
        let mut scope = Scope {
            module: module.clone(),
            used,
            extra: TokenStream::new(),
        };
        let mut items = TokenStream::new();
        let ns_lit = ns;

        for (base, c) in &n.common_types {
            let full = names::join(ns, base);
            let rust = ident(Names::ident(&self.names.commons[&full]));
            let doc = doc_attrs(c.doc.as_ref());
            match &c.ty {
                ir::Type::Record(r) => {
                    let fields = self.fields(r, &full, &rust.to_string(), &mut scope)?;
                    let derives =
                        self.derives(&full, &["::typed_cedar::Record", "Clone", "Debug"])?;
                    items.extend(quote! {
                        #doc
                        #derives
                        #[cedar(common_type = #base, namespace = #ns_lit, __generated)]
                        pub struct #rust { #fields }
                    });
                }
                other => {
                    let ty = self.ty(other, &rust.to_string(), &mut scope)?;
                    items.extend(quote! { #doc pub type #rust = #ty; });
                }
            }
        }

        for (base, e) in &n.entity_types {
            let full = names::join(ns, base);
            let rust = ident(Names::ident(&self.names.entities[&full]));
            let doc = doc_attrs(e.doc.as_ref());
            let parents: Vec<TokenStream> = e
                .member_of
                .iter()
                .map(|p| self.names.entities.get(p).map(|rel| scope.path(rel)))
                .collect::<Option<_>>()
                .ok_or_else(|| {
                    Error::new(format!(
                        "entity type `{full}` has a parent type that isn't declared"
                    ))
                })?;
            match &e.kind {
                ir::EntityKind::External => {
                    let parents = (!parents.is_empty()).then(|| quote!(in [#(#parents),*]));
                    items.extend(quote! { ::typed_cedar::entity_type!(#doc pub external #rust = #full #parents); });
                }
                ir::EntityKind::Enum(ids) => {
                    let derives = self.derives(
                        &full,
                        &[
                            "::typed_cedar::Entity",
                            "Clone",
                            "Copy",
                            "Debug",
                            "PartialEq",
                            "Eq",
                            "Hash",
                        ],
                    )?;
                    let mut used = BTreeSet::new();
                    let variants = ids.iter().map(|id| {
                        let mut v = names::variant_ident(id);
                        while !used.insert(v.clone()) {
                            v.push('_');
                        }
                        let v = ident(&v);
                        quote!(#[cedar(rename = #id)] #v)
                    });
                    items.extend(quote! {
                        #doc
                        #derives
                        #[cedar(name = #full, __generated)]
                        pub enum #rust { #(#variants),* }
                    });
                }
                ir::EntityKind::Standard { attrs, tags } => {
                    if !self.opts.entity_structs || (attrs.attrs.is_empty() && tags.is_none()) {
                        let parents = (!parents.is_empty()).then(|| quote!(in [#(#parents),*]));
                        items.extend(quote! { ::typed_cedar::entity_type!(#doc pub #rust = #full #parents); });
                        continue;
                    }
                    items.extend(self.entity_struct(
                        &full,
                        &rust,
                        doc,
                        e,
                        attrs,
                        tags.as_ref(),
                        &mut scope,
                    )?);
                }
            }
        }

        let mut set_variants = Vec::new();
        for (id, a) in &n.actions {
            let r = ir::ActionRef::new(ns, id);
            let rust = ident(Names::ident(&self.names.actions[&r.to_string()]));
            let doc = doc_attrs(a.doc.as_ref());
            let member_of = a
                .member_of
                .iter()
                .map(|m| {
                    self.names
                        .actions
                        .get(&m.to_string())
                        .map(|rel| scope.path(rel))
                        .ok_or_else(|| {
                            Error::new(format!(
                                "action `{r}` is a member of `{m}`, which isn't declared"
                            ))
                        })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let member_of = (!member_of.is_empty()).then(|| quote!(member_of = [#(#member_of),*],));
            let applies = a
                .applies_to
                .as_ref()
                .filter(|ap| !a.external && !ap.principals.is_empty() && !ap.resources.is_empty());
            let Some(applies) = applies else {
                items.extend(quote! {
                    #doc
                    #[derive(::typed_cedar::ActionGroup, Clone, Copy, Debug, Default)]
                    #[cedar(id = #id, namespace = #ns_lit, #member_of __generated)]
                    pub struct #rust;
                });
                continue;
            };
            let roles = |list: &[String]| -> Result<Vec<TokenStream>, Error> {
                list.iter()
                    .map(|p| {
                        self.names
                            .entities
                            .get(p)
                            .map(|rel| scope.path(rel))
                            .ok_or_else(|| {
                                Error::new(format!(
                                    "action `{r}` applies to `{p}`, which isn't declared"
                                ))
                            })
                    })
                    .collect()
            };
            let principals = roles(&applies.principals)?;
            let resources = roles(&applies.resources)?;
            let key = r.to_string();
            let (body, context, base_derives): (TokenStream, TokenStream, &[&str]) =
                match &applies.context {
                    ir::Type::Common(name) => {
                        let rel = &self.names.commons[name];
                        let path = scope.path(rel);
                        (
                            quote!((pub #path);),
                            quote!(context = #path,),
                            &["::typed_cedar::Action", "Clone", "Debug"],
                        )
                    }
                    ir::Type::Record(rec) if rec.attrs.is_empty() => (
                        quote!(;),
                        TokenStream::new(),
                        &["::typed_cedar::Action", "Clone", "Copy", "Debug", "Default"],
                    ),
                    ir::Type::Record(rec) => {
                        let fields = self.fields(rec, &key, &rust.to_string(), &mut scope)?;
                        (
                            quote!({ #fields }),
                            TokenStream::new(),
                            &["::typed_cedar::Action", "Clone", "Debug"],
                        )
                    }
                    other => {
                        return Err(Error::new(format!(
                            "action `{r}` has a context of type `{other}`; contexts are records"
                        )));
                    }
                };
            let derives = self.derives(&key, base_derives)?;
            items.extend(quote! {
                #doc
                #derives
                #[cedar(id = #id, namespace = #ns_lit, principal = [#(#principals),*], resource = [#(#resources),*], #context #member_of __generated)]
                pub struct #rust #body
            });
            set_variants.push(rust);
        }
        if !set_variants.is_empty() {
            let doc = format!(
                " Every action of namespace `{}` with an `appliesTo`.",
                if ns.is_empty() { "<empty>" } else { ns }
            );
            items.extend(quote! {
                #[doc = #doc]
                #[derive(::typed_cedar::ActionSet, Clone, Debug)]
                pub enum Actions { #(#set_variants(#set_variants)),* }
            });
        }

        items.extend(std::mem::take(&mut scope.extra));
        self.tree.at(&module).items.extend(items);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn entity_struct(
        &self,
        full: &str,
        rust: &Ident,
        doc: TokenStream,
        e: &ir::EntityType,
        attrs: &ir::Record,
        tags: Option<&ir::Type>,
        scope: &mut Scope,
    ) -> Result<TokenStream, Error> {
        let mut used: BTreeSet<String> =
            attrs.attrs.keys().map(|a| names::field_ident(a)).collect();
        let mut take = |base: &str| {
            let mut s = base.to_owned();
            while !used.insert(s.clone()) {
                s.push('_');
            }
            s
        };
        let id_name = ident(&take("id"));
        let id_ty = match self.opts.id_types.get(full) {
            Some(p) => {
                let p = parse_path(p)?;
                quote!(#p)
            }
            None => quote!(::std::string::String),
        };
        let mut fields = quote! { #[cedar(id)] pub #id_name: #id_ty, };
        let mut parent_paths = Vec::new();
        for p in &e.member_of {
            let path = scope.path(&self.names.entities[p]);
            let base = if e.member_of.len() == 1 {
                "parents".to_owned()
            } else {
                format!(
                    "parents_{}",
                    names::field_ident(names::split(p).1).trim_end_matches('_')
                )
            };
            let name = ident(&take(&base));
            let elem = self.entity_ref(p, scope)?;
            fields.extend(quote! { #[cedar(parent)] pub #name: ::std::vec::Vec<#elem>, });
            parent_paths.push(path);
        }
        fields.extend(self.fields(attrs, full, &rust.to_string(), scope)?);
        if let Some(t) = tags {
            let name = ident(&take("tags"));
            let t = self.ty(t, &format!("{rust}Tag"), scope)?;
            fields.extend(quote! {
                #[cedar(tags)] pub #name: ::std::collections::BTreeMap<::std::string::String, #t>,
            });
        }
        let derives = self.derives(full, &["::typed_cedar::Entity", "Clone", "Debug"])?;
        let member_of =
            (!parent_paths.is_empty()).then(|| quote!(member_of = [#(#parent_paths),*],));
        Ok(quote! {
            #doc
            #derives
            #[cedar(name = #full, #member_of __generated)]
            pub struct #rust { #fields }
        })
    }

    fn fields(
        &self,
        r: &ir::Record,
        cedar_owner: &str,
        rust_owner: &str,
        scope: &mut Scope,
    ) -> Result<TokenStream, Error> {
        let serde = self.has_serde(cedar_owner);
        let mut used = BTreeSet::new();
        let mut out = TokenStream::new();
        for (name, a) in &r.attrs {
            let mut f = names::field_ident(name);
            while !used.insert(f.clone()) {
                f.push('_');
            }
            let hint = format!("{rust_owner}{}", names::action_ident(name));
            let ty = self.ty(&a.ty, &hint, scope)?;
            let ty = if a.required {
                ty
            } else {
                quote!(::core::option::Option<#ty>)
            };
            let doc = doc_attrs(a.doc.as_ref());
            let bare = f.strip_prefix("r#").unwrap_or(&f);
            let rename = (bare != name).then(|| quote!(#[cedar(rename = #name)]));
            let serde_rename = (serde && bare != name).then(|| quote!(#[serde(rename = #name)]));
            let fi = ident(&f);
            out.extend(quote! { #doc #rename #serde_rename pub #fi: #ty, });
        }
        Ok(out)
    }

    fn entity_ref(&self, name: &str, scope: &Scope) -> Result<TokenStream, Error> {
        if let Some(p) = self.opts.id_types.get(name) {
            let p = parse_path(p)?;
            return Ok(quote!(#p));
        }
        let rel = self
            .names
            .entities
            .get(name)
            .ok_or_else(|| Error::new(format!("entity type `{name}` isn't declared")))?;
        let path = scope.path(rel);
        Ok(quote!(::typed_cedar::Uid<#path>))
    }

    fn ty(&self, t: &ir::Type, hint: &str, scope: &mut Scope) -> Result<TokenStream, Error> {
        Ok(match t {
            ir::Type::String => quote!(::std::string::String),
            ir::Type::Long => quote!(i64),
            ir::Type::Bool => quote!(bool),
            ir::Type::Set(e) => {
                let e = self.ty(e, hint, scope)?;
                quote!(::std::vec::Vec<#e>)
            }
            ir::Type::Entity(n) => self.entity_ref(n, scope)?,
            ir::Type::Common(n) => {
                let rel = self
                    .names
                    .commons
                    .get(n)
                    .ok_or_else(|| Error::new(format!("type `{n}` isn't declared")))?;
                scope.path(rel)
            }
            ir::Type::Extension(e) => match e.as_str() {
                "ipaddr" => quote!(::std::net::IpAddr),
                "decimal" => quote!(::typed_cedar::types::Decimal),
                "datetime" => quote!(::typed_cedar::types::Datetime),
                "duration" => quote!(::typed_cedar::types::Duration),
                other => return Err(Error::new(format!("unknown extension type `{other}`"))),
            },
            ir::Type::Record(r) => {
                let name = scope.unique(hint);
                let rust = format_ident!("{}", name);
                let fields = self.fields(r, "", &name, scope)?;
                let derives = self.derives("", &["::typed_cedar::Record", "Clone", "Debug"])?;
                scope.extra.extend(quote! {
                    #derives
                    #[cedar(__generated)]
                    pub struct #rust { #fields }
                });
                quote!(#rust)
            }
        })
    }
}
