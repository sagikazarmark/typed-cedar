//! Derives checked against a schema (`schema = path`).
//!
//! The generated schema module exports a `macro_rules!` callback carrying the schema (as JSON).
//! A derive with `schema = path` expands to a call of that macro, which calls [`check`] with the
//! schema prepended. `check` reports what it can see in Cedar syntax (layer 2) and emits
//! assertions rustc proves for the rest (layer 3).

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote, quote_spanned};
use syn::{
    DeriveInput, Ident, LitStr, Path, Token,
    parse::{Parse, ParseStream},
    spanned::Spanned,
};
use typed_cedar_ir::{self as ir, codegen::Hybrid, names};

use crate::{
    attrs::{Attrs, Errors},
    common::{self, Field, FieldCtx, Role, private},
    metadata::Metadata,
    suggest, ty,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Entity,
    Record,
    Action,
}

impl Kind {
    fn ident(self) -> &'static str {
        match self {
            Kind::Entity => "entity",
            Kind::Record => "record",
            Kind::Action => "action",
        }
    }
}

const ALL_KEYS: &[&str] = &[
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
    "id",
    "principal",
    "resource",
    "context",
    "metadata_only",
    "common_type",
];

/// The schema path for a derive: `schema = path`, or the crate default.
fn schema_path(input: &DeriveInput, meta: &Metadata) -> syn::Result<Option<Path>> {
    let attrs = Attrs::parse(&input.attrs, ALL_KEYS)?;
    if attrs.flag("__generated").unwrap_or(false) {
        return Ok(None);
    }
    if let Some(p) = attrs.path("schema")? {
        return Ok(Some(p));
    }
    match &meta.schema_path() {
        Some(s) => syn::parse_str::<Path>(s).map(Some).map_err(|_| {
            syn::Error::new(
                input.ident.span(),
                format!("[package.metadata.typed-cedar] schema = {s:?} is not a Rust path"),
            )
        }),
        None => Ok(None),
    }
}

/// The macro to call for a schema module path: same-crate paths use the module's local macro;
/// other crates use the exported one (`::dep::__typed_cedar_ir_<module>`).
pub fn ir_macro(schema: &Path) -> TokenStream {
    let first = schema
        .segments
        .first()
        .map(|s| s.ident.to_string())
        .unwrap_or_default();
    let local =
        schema.leading_colon.is_none() && matches!(first.as_str(), "crate" | "self" | "super");
    if local || schema.segments.len() == 1 {
        quote!(#schema::__typed_cedar_ir)
    } else {
        let krate = &schema.segments[0].ident;
        let module = &schema.segments.last().expect("non-empty").ident;
        let name = typed_cedar_ir::tokens::exported_name(&module.to_string());
        quote!(::#krate::#name)
    }
}

/// Emits the call to the schema's callback macro, if the derive points at a schema.
pub fn maybe_invoke(input: &DeriveInput, kind: Kind, meta: &Metadata) -> syn::Result<TokenStream> {
    let Some(schema) = schema_path(input, meta)? else {
        return Ok(TokenStream::new());
    };
    let mac = ir_macro(&schema);
    let p = private();
    let kind = Ident::new(kind.ident(), Span::call_site());
    Ok(quote_spanned! {schema.span()=>
        #mac! { #p::__check { kind = #kind; schema = #schema; #input } }
    })
}

/// The input of the check macro: `ir = "<json>"; kind = entity; schema = path; <derive input>`.
struct CheckInput {
    ir: LitStr,
    kind: Kind,
    schema: Path,
    input: DeriveInput,
}

impl Parse for CheckInput {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let key = |input: ParseStream, name: &str| -> syn::Result<()> {
            let id: Ident = input.parse()?;
            if id != name {
                return Err(syn::Error::new(id.span(), format!("expected `{name}`")));
            }
            input.parse::<Token![=]>()?;
            Ok(())
        };
        key(input, "ir")?;
        let ir: LitStr = input.parse()?;
        input.parse::<Token![;]>()?;
        key(input, "kind")?;
        let kind: Ident = input.parse()?;
        let kind = match kind.to_string().as_str() {
            "entity" => Kind::Entity,
            "record" => Kind::Record,
            "action" => Kind::Action,
            _ => return Err(syn::Error::new(kind.span(), "unknown kind")),
        };
        input.parse::<Token![;]>()?;
        key(input, "schema")?;
        let schema: Path = input.parse()?;
        input.parse::<Token![;]>()?;
        Ok(Self {
            ir,
            kind,
            schema,
            input: input.parse()?,
        })
    }
}

pub fn check(tokens: TokenStream) -> syn::Result<TokenStream> {
    let CheckInput {
        ir,
        kind,
        schema,
        input,
    } = syn::parse2(tokens)?;
    let hybrid: Hybrid = serde_json::from_str(&ir.value()).map_err(|e| {
        syn::Error::new(
            ir.span(),
            format!("typed-cedar: corrupt schema data ({e}); rebuild the schema module"),
        )
    })?;
    let meta = crate::metadata::get().map_err(|e| syn::Error::new(input.ident.span(), e))?;
    let cx = Cx {
        hybrid: &hybrid,
        schema: &schema,
        errors: Errors::new(),
        asserts: TokenStream::new(),
    };
    cx.run(kind, &input, &meta)
}

struct Cx<'a> {
    hybrid: &'a Hybrid,
    schema: &'a Path,
    errors: Errors,
    asserts: TokenStream,
}

fn segments(path: &Path) -> Vec<String> {
    path.segments.iter().map(|s| s.ident.to_string()).collect()
}

/// A Rust path inside the schema module, as tokens.
fn rust_path(schema: &Path, rel: &str) -> TokenStream {
    let segs = rel.split("::").map(|s| Ident::new(s, Span::call_site()));
    quote!(#schema #(:: #segs)*)
}

impl Cx<'_> {
    fn run(mut self, kind: Kind, input: &DeriveInput, meta: &Metadata) -> syn::Result<TokenStream> {
        let attrs = Attrs::parse(&input.attrs, ALL_KEYS)?;
        match (kind, &input.data) {
            (Kind::Entity, syn::Data::Struct(s)) => self.entity_struct(input, &attrs, s, meta)?,
            (Kind::Entity, syn::Data::Enum(e)) => self.entity_enum(input, &attrs, e, meta)?,
            (Kind::Record, syn::Data::Struct(s)) => self.record(input, &attrs, s, meta)?,
            (Kind::Action, syn::Data::Struct(s)) => self.action(input, &attrs, s, meta)?,
            _ => {}
        }
        let errors = self.errors.finish().err().map(|e| e.to_compile_error());
        let asserts = self.asserts;
        let generics = &input.generics;
        let (impl_generics, _, where_clause) = generics.split_for_impl();
        Ok(quote! {
            #errors
            const _: () = {
                #[allow(dead_code, clippy::all)]
                fn __typed_cedar_schema_checks #impl_generics () #where_clause { #asserts }
            };
        })
    }

    /// Resolves a user path (`User`, `photo_app::User`) to a schema entity type.
    fn resolve_entity(&mut self, path: &Path) -> Option<(String, String)> {
        let segs = segments(path);
        let found = self.hybrid.find_entities(&segs);
        match found.as_slice() {
            [(name, rel)] => Some(((*name).to_owned(), (*rel).to_owned())),
            [] => {
                let last = segs.last().cloned().unwrap_or_default();
                let idents: Vec<&str> = self
                    .hybrid
                    .names
                    .entities
                    .values()
                    .map(|p| ir::codegen::Names::ident(p))
                    .collect();
                let mut msg = format!(
                    "`{}` is not an entity type of the schema",
                    path.to_token_stream().to_string().replace(' ', "")
                );
                if let Some(s) = suggest::closest(&last, idents.iter().copied()) {
                    msg.push_str(&format!("; did you mean `{s}`?"));
                }
                self.errors.push_spanned(path, msg);
                None
            }
            many => {
                let opts: Vec<String> = many.iter().map(|(n, p)| format!("`{p}` ({n})")).collect();
                self.errors.push_spanned(
                    path,
                    format!(
                        "`{}` is ambiguous in the schema: {}; qualify it with its module",
                        segs.join("::"),
                        opts.join(", ")
                    ),
                );
                None
            }
        }
    }

    fn entity_struct(
        &mut self,
        input: &DeriveInput,
        attrs: &Attrs,
        data: &syn::DataStruct,
        meta: &Metadata,
    ) -> syn::Result<()> {
        let rule = attrs.rename_all()?;
        let mut scratch = Errors::new();
        let fields = common::fields(&data.fields, rule, FieldCtx::Entity, &mut scratch);
        let partial = attrs.flag("partial")?;
        let computed = attrs.computed();

        let (name, rel) = match attrs.path("entity")? {
            Some(path) => {
                let Some((name, rel)) = self.resolve_entity(&path) else {
                    return Ok(());
                };
                let marker = rust_path(self.schema, &rel);
                self.asserts.extend(quote_spanned! {path.span()=>
                    ::typed_cedar::__private::hybrid::assert_same_entity::<#path, #marker>();
                });
                (name, rel)
            }
            None => {
                let n = common::type_name(
                    attrs,
                    "name",
                    &input.ident.to_string(),
                    input.ident.span(),
                    meta,
                )?;
                match self.hybrid.names.entities.get(&n.full) {
                    Some(rel) => (n.full, rel.clone()),
                    None => {
                        self.errors.push_spanned(
                            &input.ident,
                            format!("entity type `{}` is not declared in the schema", n.full),
                        );
                        return Ok(());
                    }
                }
            }
        };
        let _ = rel;
        let Some(decl) = self.hybrid.schema.entity_type(&name).cloned() else {
            return Ok(());
        };
        let subject = format!("entity `{name}`");
        let (schema_attrs, schema_tags) = match &decl.kind {
            ir::EntityKind::Standard { attrs, tags } => (attrs.clone(), tags.clone()),
            ir::EntityKind::Enum(_) => {
                self.errors.push_spanned(&input.ident, format!("`{name}` is an enumerated entity type in the schema; use the generated enum"));
                return Ok(());
            }
            ir::EntityKind::External => (ir::Record::default(), None),
        };
        let (ns, _) = names::split(&name);
        let flatten = fields.iter().any(|f| matches!(f.role, Role::Flatten));
        self.compare_record(
            &subject,
            ns,
            &schema_attrs,
            &fields,
            &computed,
            &input.ident,
            partial || flatten,
            &input.ident,
            &input.generics,
        );

        // Tags.
        if let Some(f) = fields.iter().find(|f| matches!(f.role, Role::Tags)) {
            match &schema_tags {
                None => self
                    .errors
                    .push_spanned(&f.ty, format!("`{name}` declares no tags in the schema")),
                Some(t) => {
                    if let Some(k) = self.kind_tokens(&self.hybrid.schema.resolve(t)) {
                        let fty = &f.ty;
                        self.asserts.extend(quote_spanned! {fty.span()=>
                            ::typed_cedar::__private::hybrid::assert_tags::<#k, #fty>();
                        });
                    }
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn compare_record(
        &mut self,
        subject: &str,
        ns: &str,
        schema: &ir::Record,
        fields: &[Field],
        computed: &[crate::attrs::Computed],
        anchor: &Ident,
        skip_missing: bool,
        self_ident: &Ident,
        generics: &syn::Generics,
    ) {
        let schema_resolved = match self
            .hybrid
            .schema
            .resolve(&ir::Type::Record(schema.clone()))
        {
            ir::Type::Record(r) => r,
            _ => schema.clone(),
        };
        let mut declared = std::collections::BTreeSet::new();
        for f in fields
            .iter()
            .filter(|f| matches!(f.role, Role::Attr | Role::Parent { also_attr: true }))
        {
            declared.insert(f.name.clone());
            let Some(attr) = schema_resolved.attrs.get(&f.name) else {
                let mut msg = format!("attribute `{}` is not declared for {subject}", f.name);
                if let Some(s) =
                    suggest::closest(&f.name, schema_resolved.attrs.keys().map(String::as_str))
                {
                    msg.push_str(&format!("; did you mean `{s}`?"));
                }
                self.errors.push(syn::Error::new(f.name_span, msg));
                continue;
            };
            let decl = format!(
                "{}{}: {}",
                names::attr_display(&f.name),
                if attr.required { "" } else { "?" },
                attr.ty.display_in(ns)
            );
            match (attr.required, f.is_option()) {
                (false, false) => self.errors.push_spanned(
                    &f.ty,
                    format!("attribute `{}` is optional in the schema (`{decl}`)\nhelp: use `Option<{}>`", f.name, f.ty.to_token_stream().to_string().replace(' ', "")),
                ),
                (true, true) => self.errors.push_spanned(
                    &f.ty,
                    format!("attribute `{}` is required in the schema (`{decl}`); remove the `Option`", f.name),
                ),
                _ => {}
            }
            let value_ty = f.value_type().clone();
            if f.with.is_none()
                && let Some(obvious) = ty::obvious(&value_ty)
            {
                if !obvious.matches(&attr.ty) {
                    self.errors.push_spanned(
                        &value_ty,
                        format!(
                            "attribute `{}` is declared as `{}`, but this field is a `{}`\nnote: in the schema: `{decl}`",
                            f.name,
                            attr.ty.display_in(ns),
                            obvious.describe()
                        ),
                    );
                    continue;
                }
                if obvious.is_complete() {
                    continue;
                }
            }
            self.assert_type(&attr.ty, f);
        }
        for c in computed {
            let n = c.name.value();
            declared.insert(n.clone());
            match schema_resolved.attrs.get(&n) {
                None => {
                    let mut msg = format!("attribute `{n}` is not declared for {subject}");
                    if let Some(s) =
                        suggest::closest(&n, schema_resolved.attrs.keys().map(String::as_str))
                    {
                        msg.push_str(&format!("; did you mean `{s}`?"));
                    }
                    self.errors.push_spanned(&c.name, msg);
                }
                Some(attr) => {
                    if let Some(k) = self.kind_tokens(&attr.ty) {
                        let with = &c.with;
                        let (_, ty_generics, _) = generics.split_for_impl();
                        let self_ty = quote!(#self_ident #ty_generics);
                        let with = rewrite_self(with, &self_ty);
                        self.asserts.extend(quote_spanned! {c.with.span()=>
                            ::typed_cedar::__private::hybrid::assert_fn_represents::<#k, #self_ty, _, _>(#with);
                        });
                    }
                }
            }
        }
        if !skip_missing {
            let missing: Vec<String> = schema_resolved
                .attrs
                .iter()
                .filter(|(k, a)| a.required && !declared.contains(*k))
                .map(|(k, a)| format!("`{}: {}`", names::attr_display(k), a.ty.display_in(ns)))
                .collect();
            if !missing.is_empty() {
                let first = schema_resolved
                    .attrs
                    .iter()
                    .find(|(k, a)| a.required && !declared.contains(*k))
                    .map(|(k, _)| k.clone())
                    .unwrap_or_default();
                let field = names::field_ident(&first);
                let what = if missing.len() == 1 {
                    "attribute"
                } else {
                    "attributes"
                };
                self.errors.push_spanned(
                    anchor,
                    format!(
                        "{subject} is missing required {what} {}\nhelp: add a field (e.g. `pub {field}: ...`), compute it with `#[cedar(attr(name = \"{first}\", with = ...))]`, or mark the struct `#[cedar(partial)]`",
                        missing.join(", ")
                    ),
                );
            }
        }
    }

    /// Layer 3: an assertion rustc proves, spanned on the field type.
    fn assert_type(&mut self, t: &ir::Type, f: &Field) {
        let fty = &f.ty;
        let resolved = self.hybrid.schema.resolve(t);
        let tokens = if let Some(with) = &f.with {
            let Some(k) = self.kind_tokens(&resolved) else {
                return;
            };
            quote_spanned! {fty.span()=> ::typed_cedar::__private::hybrid::assert_kind::<#k, #with::Kind>(); }
        } else {
            match &resolved {
                ir::Type::Entity(name) => {
                    let Some(rel) = self.hybrid.names.entities.get(name) else {
                        return;
                    };
                    let marker = rust_path(self.schema, rel);
                    quote_spanned! {fty.span()=> ::typed_cedar::__private::hybrid::assert_entity_ref::<#marker, #fty>(); }
                }
                ir::Type::Record(_) => {
                    quote_spanned! {fty.span()=> ::typed_cedar::__private::hybrid::assert_record::<#fty>(); }
                }
                other => {
                    let Some(k) = self.kind_tokens(other) else {
                        return;
                    };
                    quote_spanned! {fty.span()=> ::typed_cedar::__private::hybrid::assert_represents::<#k, #fty>(); }
                }
            }
        };
        self.asserts.extend(tokens);
    }

    /// The kind marker for a schema type; `None` for records (checked where they're defined).
    fn kind_tokens(&self, t: &ir::Type) -> Option<TokenStream> {
        let k = quote!(::typed_cedar::kinds);
        Some(match t {
            ir::Type::String => quote!(#k::Str),
            ir::Type::Long => quote!(#k::Long),
            ir::Type::Bool => quote!(#k::Bool),
            ir::Type::Set(e) => {
                let e = self.kind_tokens(e)?;
                quote!(#k::Set<#e>)
            }
            ir::Type::Entity(n) => {
                let marker = rust_path(self.schema, self.hybrid.names.entities.get(n)?);
                quote!(#k::Entity<#marker>)
            }
            ir::Type::Extension(e) => match e.as_str() {
                "ipaddr" => quote!(#k::IpAddr),
                "decimal" => quote!(#k::Decimal),
                "datetime" => quote!(#k::Datetime),
                "duration" => quote!(#k::Duration),
                _ => return None,
            },
            ir::Type::Common(_) => {
                return self
                    .kind_tokens(&self.hybrid.schema.resolve(t))
                    .filter(|_| !matches!(self.hybrid.schema.resolve(t), ir::Type::Common(_)));
            }
            ir::Type::Record(_) => return None,
        })
    }

    fn entity_enum(
        &mut self,
        input: &DeriveInput,
        attrs: &Attrs,
        data: &syn::DataEnum,
        meta: &Metadata,
    ) -> syn::Result<()> {
        let n = common::type_name(
            attrs,
            "name",
            &input.ident.to_string(),
            input.ident.span(),
            meta,
        )?;
        let Some(decl) = self.hybrid.schema.entity_type(&n.full) else {
            self.errors.push_spanned(
                &input.ident,
                format!("entity type `{}` is not declared in the schema", n.full),
            );
            return Ok(());
        };
        let ir::EntityKind::Enum(ids) = &decl.kind else {
            self.errors.push_spanned(
                &input.ident,
                format!(
                    "`{}` is not an enumerated entity type in the schema",
                    n.full
                ),
            );
            return Ok(());
        };
        let rule = attrs.rename_all()?;
        let mut seen = Vec::new();
        for v in &data.variants {
            let vattrs = Attrs::parse(&v.attrs, &["rename"])?;
            let id = common::cedar_name(&v.ident.to_string(), vattrs.str("rename")?.as_ref(), rule);
            if !ids.contains(&id) {
                let mut msg = format!(
                    "enum id {id:?} is not declared for `{}` (schema: {:?})",
                    n.full, ids
                );
                if let Some(s) = suggest::closest(&id, ids.iter().map(String::as_str)) {
                    msg.push_str(&format!("; did you mean {s:?}?"));
                }
                self.errors.push_spanned(&v.ident, msg);
            }
            seen.push(id);
        }
        let missing: Vec<&String> = ids.iter().filter(|i| !seen.contains(i)).collect();
        if !missing.is_empty() {
            self.errors.push_spanned(
                &input.ident,
                format!(
                    "`{}` is missing enum ids {:?} declared in the schema",
                    n.full, missing
                ),
            );
        }
        Ok(())
    }

    fn record(
        &mut self,
        input: &DeriveInput,
        attrs: &Attrs,
        data: &syn::DataStruct,
        meta: &Metadata,
    ) -> syn::Result<()> {
        let Some(given) = attrs.flag_or_str("common_type")? else {
            // Inline records are checked where they are used.
            return Ok(());
        };
        let base = given
            .as_ref()
            .map_or_else(|| input.ident.to_string(), LitStr::value);
        let full = if base.contains("::") {
            base
        } else {
            let (ns, _) = common::namespace(attrs, meta)?;
            names::join(&ns, &base)
        };
        let Some(decl) = self.hybrid.schema.common_type(&full).cloned() else {
            let mut msg = format!("common type `{full}` is not declared in the schema");
            let known: Vec<&str> = self
                .hybrid
                .names
                .commons
                .keys()
                .map(String::as_str)
                .collect();
            if let Some(s) = suggest::closest(&full, known.iter().copied()) {
                msg.push_str(&format!("; did you mean `{s}`?"));
            }
            self.errors.push_spanned(&input.ident, msg);
            return Ok(());
        };
        let ir::Type::Record(schema_record) = self.hybrid.schema.resolve(&decl.ty) else {
            self.errors.push_spanned(
                &input.ident,
                format!("common type `{full}` is not a record in the schema"),
            );
            return Ok(());
        };
        let rule = attrs.rename_all()?;
        let mut scratch = Errors::new();
        let fields = common::fields(&data.fields, rule, FieldCtx::Record, &mut scratch);
        let (ns, _) = names::split(&full);
        let flatten = fields.iter().any(|f| matches!(f.role, Role::Flatten));
        self.compare_record(
            &format!("type `{full}`"),
            ns,
            &schema_record,
            &fields,
            &[],
            &input.ident,
            flatten,
            &input.ident,
            &input.generics,
        );
        Ok(())
    }

    fn action(
        &mut self,
        input: &DeriveInput,
        attrs: &Attrs,
        data: &syn::DataStruct,
        meta: &Metadata,
    ) -> syn::Result<()> {
        let (ns, id, _) = common::action_name(attrs, &input.ident, meta)?;
        let r = ir::ActionRef::new(&ns, &id);
        let Some(decl) = self.hybrid.schema.action(&r).cloned() else {
            let mut msg = format!("action `{id}` is not declared in the schema (namespace `{ns}`)");
            let ids: Vec<&str> = self
                .hybrid
                .schema
                .namespaces
                .get(&ns)
                .map(|n| n.actions.keys().map(String::as_str).collect())
                .unwrap_or_default();
            if let Some(s) = suggest::closest(&id, ids.iter().copied()) {
                msg.push_str(&format!("; did you mean `{s}`?"));
            }
            self.errors.push_spanned(&input.ident, msg);
            return Ok(());
        };
        let Some(applies) = &decl.applies_to else {
            self.errors.push_spanned(&input.ident, format!("`{r}` is an action group in the schema (no appliesTo); use `#[derive(ActionGroup)]`"));
            return Ok(());
        };
        for (role, key, allowed) in [
            ("principal", "principal", &applies.principals),
            ("resource", "resource", &applies.resources),
        ] {
            for path in attrs.list(key)? {
                let Some((name, rel)) = self.resolve_entity(&path) else {
                    continue;
                };
                if !allowed.contains(&name) {
                    let list: Vec<&str> = allowed.iter().map(|a| names::relative(a, &ns)).collect();
                    self.errors.push_spanned(
                        &path,
                        format!("action `{id}` does not apply to {role} type `{name}`\nnote: schema: `action {id} appliesTo {{ {role}: [{}], ... }}`", list.join(", ")),
                    );
                }
                let marker = rust_path(self.schema, &rel);
                self.asserts.extend(quote_spanned! {path.span()=>
                    ::typed_cedar::__private::hybrid::assert_same_entity::<#path, #marker>();
                });
            }
        }
        let subject = format!("the context of action `{id}`");
        match (attrs.path("context")?, &applies.context) {
            (Some(ctx), ir::Type::Common(name)) => {
                let segs = segments(&ctx);
                let found = self.hybrid.find_commons(&segs);
                if !found.iter().any(|(n, _)| n == name) {
                    self.errors.push_spanned(
                        &ctx,
                        format!(
                            "the schema declares the context of `{id}` as `{}`",
                            names::relative(name, &ns)
                        ),
                    );
                }
            }
            (Some(ctx), t) => {
                self.errors.push_spanned(&ctx, format!("the schema declares the context of `{id}` inline (`{}`); use fields instead of `context = ...`", t.display_in(&ns)));
            }
            (None, t) => {
                let ir::Type::Record(record) = self.hybrid.schema.resolve(t) else {
                    return Ok(());
                };
                let rule = attrs.rename_all()?;
                let mut scratch = Errors::new();
                let fields = common::fields(&data.fields, rule, FieldCtx::Record, &mut scratch);
                let flatten = fields.iter().any(|f| matches!(f.role, Role::Flatten));
                self.compare_record(
                    &subject,
                    &ns,
                    &record,
                    &fields,
                    &[],
                    &input.ident,
                    flatten,
                    &input.ident,
                    &input.generics,
                );
            }
        }
        Ok(())
    }
}

/// `Self::level` -> `UserRow<'a>::level` (the checks live in a free function).
fn rewrite_self(path: &Path, self_ty: &TokenStream) -> TokenStream {
    let first = path.segments.first().map(|s| s.ident.to_string());
    if first.as_deref() == Some("Self") {
        let rest = path.segments.iter().skip(1).map(|s| &s.ident);
        quote!(<#self_ty> #(:: #rest)*)
    } else {
        path.to_token_stream()
    }
}
