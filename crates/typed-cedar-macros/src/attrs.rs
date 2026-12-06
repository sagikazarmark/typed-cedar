//! Parsing `#[cedar(...)]` attributes.

use proc_macro2::Span;
use syn::{
    Attribute, Ident, LitStr, Path, Token, bracketed,
    parse::{Parse, ParseStream},
    punctuated::Punctuated,
    spanned::Spanned,
};
use typed_cedar_ir::case::RenameRule;

/// A value given to a key.
#[derive(Clone)]
pub enum Value {
    Flag,
    Str(LitStr),
    Path(Path),
    List(Vec<Path>),
    /// `attr(name = "...", with = path)`
    Computed(Computed),
}

#[derive(Clone)]
pub struct Computed {
    pub name: LitStr,
    pub with: Path,
}

/// One `key` or `key = value` item, with its span.
#[derive(Clone)]
pub struct Item {
    pub key: Ident,
    pub value: Value,
}

/// All `#[cedar(...)]` items of one attribute list, validated against an allowed key set.
#[derive(Default, Clone)]
pub struct Attrs {
    pub items: Vec<Item>,
}

struct ListOfPaths(Vec<Path>);

impl Parse for ListOfPaths {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        if input.peek(syn::token::Bracket) {
            let content;
            bracketed!(content in input);
            let items: Punctuated<Path, Token![,]> =
                content.parse_terminated(Path::parse, Token![,])?;
            Ok(Self(items.into_iter().collect()))
        } else {
            Ok(Self(vec![input.parse()?]))
        }
    }
}

impl Attrs {
    /// Parses every `#[cedar(...)]` attribute in `attrs`, accepting only `allowed` keys.
    pub fn parse(attrs: &[Attribute], allowed: &[&str]) -> syn::Result<Self> {
        let mut out = Attrs::default();
        let mut errors: Option<syn::Error> = None;
        for attr in attrs.iter().filter(|a| a.path().is_ident("cedar")) {
            let res = attr.parse_nested_meta(|meta| {
                let Some(key) = meta.path.get_ident().cloned() else {
                    return Err(meta.error("expected an option name"));
                };
                let name = key.to_string();
                if !allowed.contains(&name.as_str()) {
                    let mut msg = format!("unknown option `{name}`");
                    if let Some(s) = crate::suggest::closest(&name, allowed.iter().copied()) {
                        msg.push_str(&format!("; did you mean `{s}`?"));
                    } else {
                        msg.push_str(&format!("; expected one of: {}", allowed.join(", ")));
                    }
                    return Err(syn::Error::new(key.span(), msg));
                }
                let value = if name == "attr" && meta.input.peek(syn::token::Paren) {
                    let mut cname = None;
                    let mut with = None;
                    meta.parse_nested_meta(|inner| {
                        if inner.path.is_ident("name") {
                            cname = Some(inner.value()?.parse::<LitStr>()?);
                        } else if inner.path.is_ident("with") {
                            with = Some(inner.value()?.parse::<Path>()?);
                        } else {
                            return Err(inner.error("expected `name = \"...\"` or `with = path`"));
                        }
                        Ok(())
                    })?;
                    match (cname, with) {
                        (Some(name), Some(with)) => Value::Computed(Computed { name, with }),
                        _ => {
                            return Err(meta.error(
                                "computed attributes need `attr(name = \"...\", with = path)`",
                            ));
                        }
                    }
                } else if meta.input.peek(Token![=]) {
                    let v = meta.value()?;
                    if v.peek(LitStr) {
                        Value::Str(v.parse()?)
                    } else if v.peek(syn::token::Bracket) {
                        Value::List(v.parse::<ListOfPaths>()?.0)
                    } else {
                        Value::Path(v.parse()?)
                    }
                } else {
                    Value::Flag
                };
                out.items.push(Item { key, value });
                Ok(())
            });
            if let Err(e) = res {
                match &mut errors {
                    Some(all) => all.combine(e),
                    None => errors = Some(e),
                }
            }
        }
        match errors {
            Some(e) => Err(e),
            None => Ok(out),
        }
    }

    fn find(&self, key: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.key == key)
    }

    pub fn has(&self, key: &str) -> bool {
        self.find(key).is_some()
    }

    pub fn span(&self, key: &str) -> Option<Span> {
        self.find(key).map(|i| i.key.span())
    }

    pub fn flag(&self, key: &str) -> syn::Result<bool> {
        match self.find(key) {
            None => Ok(false),
            Some(Item {
                value: Value::Flag, ..
            }) => Ok(true),
            Some(i) => Err(syn::Error::new(
                i.key.span(),
                format!("`{key}` takes no value"),
            )),
        }
    }

    pub fn str(&self, key: &str) -> syn::Result<Option<LitStr>> {
        match self.find(key) {
            None => Ok(None),
            Some(Item {
                value: Value::Str(s),
                ..
            }) => Ok(Some(s.clone())),
            Some(i) => Err(syn::Error::new(
                i.key.span(),
                format!("`{key}` expects a string: `{key} = \"...\"`"),
            )),
        }
    }

    pub fn path(&self, key: &str) -> syn::Result<Option<Path>> {
        match self.find(key) {
            None => Ok(None),
            Some(Item {
                value: Value::Path(p),
                ..
            }) => Ok(Some(p.clone())),
            Some(Item {
                value: Value::List(l),
                ..
            }) if l.len() == 1 => Ok(Some(l[0].clone())),
            Some(i) => Err(syn::Error::new(
                i.key.span(),
                format!("`{key}` expects a path: `{key} = some::Path`"),
            )),
        }
    }

    /// A list (`key = [A, B]` or `key = A`), concatenated over repeated keys.
    pub fn list(&self, key: &str) -> syn::Result<Vec<Path>> {
        let mut out = Vec::new();
        for i in self.items.iter().filter(|i| i.key == key) {
            match &i.value {
                Value::List(l) => out.extend(l.iter().cloned()),
                Value::Path(p) => out.push(p.clone()),
                _ => {
                    return Err(syn::Error::new(
                        i.key.span(),
                        format!("`{key}` expects types: `{key} = [A, B]`"),
                    ));
                }
            }
        }
        Ok(out)
    }

    /// Either a flag or a string (`common_type` or `common_type = "Name"`).
    pub fn flag_or_str(&self, key: &str) -> syn::Result<Option<Option<LitStr>>> {
        match self.find(key) {
            None => Ok(None),
            Some(Item {
                value: Value::Flag, ..
            }) => Ok(Some(None)),
            Some(Item {
                value: Value::Str(s),
                ..
            }) => Ok(Some(Some(s.clone()))),
            Some(i) => Err(syn::Error::new(
                i.key.span(),
                format!("`{key}` takes no value or a string"),
            )),
        }
    }

    pub fn computed(&self) -> Vec<Computed> {
        self.items
            .iter()
            .filter_map(|i| match &i.value {
                Value::Computed(c) => Some(c.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn rename_all(&self) -> syn::Result<Option<RenameRule>> {
        match self.str("rename_all")? {
            None => Ok(None),
            Some(s) => RenameRule::parse(&s.value()).map(Some).ok_or_else(|| {
                syn::Error::new(
                    s.span(),
                    format!(
                        "unknown rule {:?}; expected one of: {}",
                        s.value(),
                        RenameRule::ALL.join(", ")
                    ),
                )
            }),
        }
    }

    /// Errors if `a` and `b` are both given.
    pub fn exclusive(&self, a: &str, b: &str) -> syn::Result<()> {
        if let (Some(_), Some(sb)) = (self.find(a), self.find(b)) {
            return Err(syn::Error::new(
                sb.key.span(),
                format!("`{a}` and `{b}` can't be combined"),
            ));
        }
        Ok(())
    }
}

/// Collects `///` doc comments into one string (for `@doc` annotations).
pub fn doc(attrs: &[Attribute]) -> Option<String> {
    let lines: Vec<String> = attrs
        .iter()
        .filter(|a| a.path().is_ident("doc"))
        .filter_map(|a| match &a.meta {
            syn::Meta::NameValue(nv) => match &nv.value {
                syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(s),
                    ..
                }) => Some(s.value()),
                _ => None,
            },
            _ => None,
        })
        .map(|l| l.strip_prefix(' ').unwrap_or(&l).trim_end().to_owned())
        .collect();
    let text = lines.join("\n").trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// Combines errors into one.
pub struct Errors(Option<syn::Error>);

impl Errors {
    pub fn new() -> Self {
        Self(None)
    }

    pub fn push(&mut self, e: syn::Error) {
        match &mut self.0 {
            Some(all) => all.combine(e),
            None => self.0 = Some(e),
        }
    }

    pub fn push_spanned(&mut self, span: impl Spanned, msg: impl std::fmt::Display) {
        self.push(syn::Error::new(span.span(), msg));
    }

    pub fn check<T>(&mut self, r: syn::Result<T>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                self.push(e);
                None
            }
        }
    }

    pub fn finish(self) -> syn::Result<()> {
        match self.0 {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}
