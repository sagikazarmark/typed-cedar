//! Naming and field handling shared by the derives.

use proc_macro2::{Span, TokenStream};
use quote::{quote, quote_spanned};
use syn::{Fields, Ident, LitStr, Path, Type, spanned::Spanned};
use typed_cedar_ir::{case::RenameRule, names};

use crate::{
    attrs::{Attrs, Computed, Errors, doc},
    metadata::Metadata,
    ty,
};

pub fn krate() -> TokenStream {
    quote!(::typed_cedar)
}

pub fn private() -> TokenStream {
    quote!(::typed_cedar::__private)
}

/// A resolved Cedar type name.
pub struct Name {
    pub full: String,
}

/// Validates a full Cedar type name.
pub fn validate_type_name(full: &str, span: Span) -> syn::Result<()> {
    if full.is_empty() || !names::is_name(full) {
        return Err(syn::Error::new(
            span,
            format!(
                "{full:?} is not a valid Cedar type name (expected `Namespace::Name` of identifiers)"
            ),
        ));
    }
    let (_, base) = names::split(full);
    if names::RESERVED.contains(&base) {
        return Err(syn::Error::new(
            span,
            format!("`{base}` is reserved in Cedar and can't name a type"),
        ));
    }
    if full.split("::").any(|s| s == "__cedar") {
        return Err(syn::Error::new(span, "`__cedar` is reserved in Cedar"));
    }
    Ok(())
}

pub fn validate_namespace(ns: &str, span: Span) -> syn::Result<()> {
    if !ns.is_empty() && !names::is_name(ns) {
        return Err(syn::Error::new(
            span,
            format!("{ns:?} is not a valid Cedar namespace"),
        ));
    }
    Ok(())
}

/// The namespace from `namespace = "..."` or the crate default.
pub fn namespace(attrs: &Attrs, meta: &Metadata) -> syn::Result<(String, bool)> {
    match attrs.str("namespace")? {
        Some(ns) => {
            validate_namespace(&ns.value(), ns.span())?;
            Ok((ns.value(), false))
        }
        None => Ok((meta.namespace.clone().unwrap_or_default(), true)),
    }
}

/// An entity or common type name: `name = "..."`, or the crate default namespace plus `base`.
pub fn type_name(
    attrs: &Attrs,
    key: &str,
    base: &str,
    base_span: Span,
    meta: &Metadata,
) -> syn::Result<Name> {
    attrs.exclusive(key, "namespace")?;
    if let Some(n) = attrs.str(key)? {
        validate_type_name(&n.value(), n.span())?;
        return Ok(Name { full: n.value() });
    }
    let (namespace, _) = namespace(attrs, meta)?;
    let full = names::join(&namespace, base);
    validate_type_name(&full, base_span)?;
    Ok(Name { full })
}

/// An action name: `name = r#"NS::Action::"id""#`, or `id = "..."` (default: the struct name)
/// in `namespace` or the crate default.
pub fn action_name(
    attrs: &Attrs,
    ident: &Ident,
    meta: &Metadata,
) -> syn::Result<(String, String, bool)> {
    attrs.exclusive("name", "id")?;
    attrs.exclusive("name", "namespace")?;
    if let Some(n) = attrs.str("name")? {
        let v = n.value();
        let parsed = v.rsplit_once("Action::\"").and_then(|(ns, rest)| {
            let id = rest.strip_suffix('"')?;
            let ns = if ns.is_empty() {
                ""
            } else {
                ns.strip_suffix("::")?
            };
            Some((ns.to_owned(), id.to_owned()))
        });
        return match parsed {
            Some((ns, id)) => {
                validate_namespace(&ns, n.span())?;
                Ok((ns, id, false))
            }
            None => Err(syn::Error::new(
                n.span(),
                format!("expected `Namespace::Action::\"id\"`, found {v:?}"),
            )),
        };
    }
    let id = match attrs.str("id")? {
        Some(id) if id.value().is_empty() => {
            return Err(syn::Error::new(id.span(), "an action id can't be empty"));
        }
        Some(id) => id.value(),
        None => ident.to_string(),
    };
    let (ns, used_default) = namespace(attrs, meta)?;
    Ok((ns, id, used_default))
}

/// The resolved Cedar name of a field or variant.
pub fn cedar_name(ident: &str, rename: Option<&LitStr>, rule: Option<RenameRule>) -> String {
    match (rename, rule) {
        (Some(r), _) => r.value(),
        (None, Some(rule)) => rule.apply(ident),
        (None, None) => ident.strip_prefix("r#").unwrap_or(ident).to_owned(),
    }
}

/// What a struct field is.
#[derive(Clone)]
pub enum Role {
    Attr,
    Id,
    Parent { also_attr: bool },
    Tags,
    Flatten,
}

#[derive(Clone)]
pub struct Field {
    /// `self.name` / `self.0`.
    pub access: TokenStream,
    pub ident: Option<Ident>,
    pub ty: Type,
    pub name: String,
    pub name_span: Span,
    pub role: Role,
    pub with: Option<Path>,
    pub doc: Option<String>,
}

impl Field {
    pub fn span(&self) -> Span {
        self.ty.span()
    }

    pub fn is_option(&self) -> bool {
        ty::strip_option(ty::peel(&self.ty)).is_some()
    }

    /// The field type without a top-level `Option`.
    pub fn value_type(&self) -> &Type {
        ty::strip_option(ty::peel(&self.ty)).unwrap_or(&self.ty)
    }
}

/// Where fields appear, which decides which options they accept.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FieldCtx {
    Entity,
    Record,
}

/// Parses the fields of a struct. Skipped fields are dropped.
pub fn fields(
    fields: &Fields,
    rule: Option<RenameRule>,
    ctx: FieldCtx,
    errors: &mut Errors,
) -> Vec<Field> {
    let allowed: &[&str] = match ctx {
        FieldCtx::Entity => &[
            "id", "rename", "skip", "parent", "attr", "tags", "with", "flatten",
        ],
        FieldCtx::Record => &["rename", "skip", "with", "flatten"],
    };
    let mut out = Vec::new();
    for (i, f) in fields.iter().enumerate() {
        let Some(attrs) = errors.check(Attrs::parse(&f.attrs, allowed)) else {
            continue;
        };
        let skip = errors.check(attrs.flag("skip")).unwrap_or(false);
        if skip {
            if attrs.items.len() > 1 {
                errors.push_spanned(&f.ty, "a skipped field takes no other options");
            }
            continue;
        }
        let access = match &f.ident {
            Some(id) => quote!(self.#id),
            None => {
                let idx = syn::Index::from(i);
                quote!(self.#idx)
            }
        };
        let ident_str = f
            .ident
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_else(|| i.to_string());
        let rename = errors.check(attrs.str("rename")).flatten();
        let name = cedar_name(&ident_str, rename.as_ref(), rule);
        let name_span = rename.as_ref().map_or_else(
            || f.ident.as_ref().map_or(f.ty.span(), Ident::span),
            LitStr::span,
        );
        let flag = |k: &str, errors: &mut Errors| errors.check(attrs.flag(k)).unwrap_or(false);
        let (id, parent, attr, tags, flatten) = (
            flag("id", errors),
            flag("parent", errors),
            flag("attr", errors),
            flag("tags", errors),
            flag("flatten", errors),
        );
        let with = errors.check(attrs.path("with")).flatten();
        let role = match (id, parent, attr, tags, flatten) {
            (true, false, false, false, false) => Role::Id,
            (false, true, also_attr, false, false) => Role::Parent { also_attr },
            (false, false, true, false, false) => {
                errors.push_spanned(
                    &f.ty,
                    "`attr` only makes sense with `parent` (fields are attributes by default)",
                );
                Role::Attr
            }
            (false, false, false, true, false) => Role::Tags,
            (false, false, false, false, true) => Role::Flatten,
            (false, false, false, false, false) => Role::Attr,
            _ => {
                errors.push_spanned(
                    &f.ty,
                    "conflicting field options: use one of `id`, `parent`, `tags`, `flatten`",
                );
                Role::Attr
            }
        };
        if with.is_some() && !matches!(role, Role::Attr) {
            errors.push_spanned(&f.ty, "`with` applies to attribute fields only");
        }
        if f.ident.is_none()
            && matches!(role, Role::Attr)
            && ctx == FieldCtx::Entity
            && rename.is_none()
        {
            errors.push_spanned(
                &f.ty,
                "tuple struct fields need `#[cedar(rename = \"...\")]` to be attributes",
            );
        }
        if matches!(role, Role::Attr | Role::Parent { also_attr: true })
            && with.is_none()
            && let Some(msg) = ty::check_value_type(&f.ty, false)
        {
            errors.push_spanned(&f.ty, msg);
        }
        if matches!(role, Role::Attr) && !typed_cedar_ir::names::is_ident(&name) && name.is_empty()
        {
            errors.push_spanned(&f.ty, "attribute names can't be empty");
        }
        out.push(Field {
            access,
            ident: f.ident.clone(),
            ty: f.ty.clone(),
            name,
            name_span,
            role,
            with,
            doc: doc(&f.attrs),
        });
    }
    // Duplicate attribute names.
    let mut seen = std::collections::HashSet::new();
    for f in &out {
        if matches!(f.role, Role::Attr | Role::Parent { also_attr: true })
            && !seen.insert(f.name.clone())
        {
            errors.push(syn::Error::new(
                f.name_span,
                format!("duplicate attribute name `{}`", f.name),
            ));
        }
    }
    out
}

fn opt_str(s: &Option<String>) -> TokenStream {
    match s {
        Some(s) => quote!(::core::option::Option::Some(#s)),
        None => quote!(::core::option::Option::None),
    }
}

pub fn opt_string(s: &Option<String>) -> TokenStream {
    match s {
        Some(s) => quote!(::core::option::Option::Some(::std::string::String::from(#s))),
        None => quote!(::core::option::Option::None),
    }
}

/// Code inserting attribute declarations into `attrs` (an `ir::Record`), with `g` the generator.
pub fn describe_attrs(fields: &[Field], computed: &[Computed]) -> TokenStream {
    let p = private();
    let mut out = TokenStream::new();
    for f in fields {
        let name = &f.name;
        let doc = opt_str(&f.doc);
        let span = f.span();
        match (&f.role, &f.with) {
            (Role::Attr | Role::Parent { also_attr: true }, None) => {
                let t = &f.ty;
                out.extend(quote_spanned! {span=>
                    attrs.attrs.insert(::std::string::String::from(#name), #p::attr::<#t>(g, #doc));
                });
            }
            (Role::Attr, Some(with)) => {
                let required = !f.is_option();
                out.extend(quote_spanned! {span=>
                    attrs.attrs.insert(::std::string::String::from(#name), #p::attr_kind::<#with::Kind>(g, #required, #doc));
                });
            }
            (Role::Flatten, _) => {
                let t = &f.ty;
                let k = krate();
                out.extend(quote_spanned! {span=>
                    attrs.attrs.extend(<#t as #k::DescribeRecord>::__describe_fields(g).attrs);
                });
            }
            _ => {}
        }
    }
    for c in computed {
        let name = &c.name;
        let with = &c.with;
        out.extend(quote_spanned! {with.span()=>
            attrs.attrs.insert(::std::string::String::from(#name), #p::attr_fn::<Self, _, _>(g, #with, ::core::option::Option::None));
        });
    }
    out
}

/// Code pushing attribute values into `out` (a `Vec<(String, RestrictedExpression)>`).
pub fn push_values(fields: &[Field], computed: &[Computed]) -> TokenStream {
    let p = private();
    let k = krate();
    let mut out = TokenStream::new();
    for f in fields {
        let name = &f.name;
        let access = &f.access;
        let span = f.span();
        match (&f.role, &f.with) {
            (Role::Attr | Role::Parent { also_attr: true }, None) => {
                out.extend(quote_spanned! {span=>
                    #p::push_attr(out, #name, &#access);
                })
            }
            (Role::Attr, Some(with)) if f.is_option() => out.extend(quote_spanned! {span=>
                if let ::core::option::Option::Some(v) = &#access {
                    out.push((::std::string::String::from(#name), #with::to_expr(v)));
                }
            }),
            (Role::Attr, Some(with)) => out.extend(quote_spanned! {span=>
                out.push((::std::string::String::from(#name), #with::to_expr(&#access)));
            }),
            (Role::Flatten, _) => out.extend(quote_spanned! {span=>
                #k::Record::__fields(&#access, out);
            }),
            _ => {}
        }
    }
    for c in computed {
        let name = &c.name;
        let with = &c.with;
        out.extend(quote_spanned! {with.span()=>
            #p::push_attr(out, #name, &#with(self));
        });
    }
    out
}

/// `Self::type_name()`-style static: the expression of a lazily parsed value.
pub fn lazy_static(ty: TokenStream, init: TokenStream) -> TokenStream {
    let p = private();
    quote! {
        static VALUE: #p::LazyLock<#ty> = #p::LazyLock::new(|| #init);
        &VALUE
    }
}

/// The identifier of the struct being derived, as a type with generics.
pub fn self_ty(ident: &Ident, generics: &syn::Generics) -> TokenStream {
    let (_, ty_generics, _) = generics.split_for_impl();
    quote!(#ident #ty_generics)
}

/// Type-check assertions in the derived type's scope, so `Self` in field types
/// and where clauses still refers to that type. The local trait adds no API.
pub fn type_checks(input: &syn::DeriveInput, checks: TokenStream) -> TokenStream {
    if checks.is_empty() {
        return TokenStream::new();
    }
    let ident = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    quote! {
        const _: () = {
            #[allow(dead_code)]
            trait __TypedCedarChecks { fn check(); }
            impl #impl_generics __TypedCedarChecks for #ident #ty_generics #where_clause {
                fn check() { #checks }
            }
        };
    }
}

/// Rejects generics on types that implement 'static-only traits.
pub fn reject_generics(generics: &syn::Generics, what: &str) -> syn::Result<()> {
    if generics.params.is_empty() {
        Ok(())
    } else {
        Err(syn::Error::new(
            generics.span(),
            format!("{what} can't be generic"),
        ))
    }
}
