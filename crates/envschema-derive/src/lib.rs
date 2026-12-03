//! `#[derive(Settings)]` for [envschema](https://docs.rs/envschema). The attributes are documented on the derive's
//! re-export, `envschema::Settings`. Depend on envschema, not on this crate: the code the derive generates refers to
//! `::envschema`.
#![deny(missing_docs)]

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::quote;
use syn::parse::{Parse, ParseStream};
use syn::{
    Attribute, Data, DeriveInput, Error, Expr, Fields, GenericArgument, Ident, Lit, LitStr, PathArguments, Token, Type,
};

/// `#[derive(Settings)]`: implements `envschema::Settings` and a `Debug` that masks secrets. See `envschema::Settings`
/// for the attributes.
#[proc_macro_derive(Settings, attributes(env, settings))]
pub fn derive_settings(input: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(input as DeriveInput);
    match expand(&input) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

/// One field's `#[env("NAME", ...)]`.
struct EnvAttr {
    name: LitStr,
    default: Option<String>,
    example: Option<String>,
    required: bool,
    required_in_production: bool,
    secret: bool,
}

impl Parse for EnvAttr {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let name: LitStr = input.parse()?;
        let mut attr = EnvAttr {
            name,
            default: None,
            example: None,
            required: false,
            required_in_production: false,
            secret: false,
        };
        while !input.is_empty() {
            input.parse::<Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let key: Ident = input.parse()?;
            match key.to_string().as_str() {
                "required" => attr.required = true,
                "required_in_production" => attr.required_in_production = true,
                "secret" => attr.secret = true,
                "default" => {
                    input.parse::<Token![=]>()?;
                    attr.default = Some(literal_text(&input.parse()?)?);
                }
                "example" => {
                    input.parse::<Token![=]>()?;
                    let lit: LitStr = input.parse()?;
                    attr.example = Some(lit.value());
                }
                other => {
                    return Err(Error::new(
                        key.span(),
                        format!(
                            "unknown `env` option `{other}`: expected default, example, required, \
                             required_in_production or secret"
                        ),
                    ));
                }
            }
        }
        Ok(attr)
    }
}

/// A default's text, as the docs show it and the value parses it: a string's contents, a number's digits, or
/// `true`/`false`.
fn literal_text(lit: &Lit) -> syn::Result<String> {
    match lit {
        Lit::Str(s) => Ok(s.value()),
        Lit::Int(i) => Ok(i.base10_digits().to_string()),
        Lit::Float(f) => Ok(f.base10_digits().to_string()),
        Lit::Bool(b) => Ok(b.value.to_string()),
        other => Err(Error::new(other.span(), "a default is a string, number or boolean literal")),
    }
}

/// `#[settings(nested)]` on a field, `#[settings(title = "...")]` on the struct.
#[derive(Default)]
struct SettingsAttr {
    nested: bool,
    title: Option<String>,
}

fn settings_attr(attrs: &[Attribute]) -> syn::Result<SettingsAttr> {
    let mut out = SettingsAttr::default();
    for attr in attrs.iter().filter(|a| a.path().is_ident("settings")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("nested") {
                out.nested = true;
                Ok(())
            } else if meta.path.is_ident("title") {
                let lit: LitStr = meta.value()?.parse()?;
                out.title = Some(lit.value());
                Ok(())
            } else {
                Err(meta.error("expected `nested` or `title = \"...\"`"))
            }
        })?;
    }
    Ok(out)
}

/// The doc comment's text: lines joined with spaces, a blank line kept as a paragraph break.
fn doc_text(attrs: &[Attribute]) -> String {
    let mut lines = Vec::new();
    for attr in attrs.iter().filter(|a| a.path().is_ident("doc")) {
        if let syn::Meta::NameValue(nv) = &attr.meta
            && let Expr::Lit(expr) = &nv.value
            && let Lit::Str(s) = &expr.lit
        {
            lines.push(s.value().trim().to_string());
        }
    }
    let mut text = String::new();
    for line in lines {
        if line.is_empty() {
            if !text.is_empty() && !text.ends_with("\n\n") {
                text.push_str("\n\n");
            }
        } else {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push(' ');
            }
            text.push_str(&line);
        }
    }
    text.trim().to_string()
}

/// `T` when `ty` is `Option<T>`.
fn option_inner(ty: &Type) -> Option<&Type> {
    let Type::Path(path) = ty else { return None };
    let last = path.path.segments.last()?;
    if last.ident != "Option" {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &last.arguments else { return None };
    match args.args.first()? {
        GenericArgument::Type(inner) if args.args.len() == 1 => Some(inner),
        _ => None,
    }
}

fn expand(input: &DeriveInput) -> syn::Result<TokenStream2> {
    let ident = &input.ident;
    if !input.generics.params.is_empty() {
        return Err(Error::new_spanned(&input.generics, "Settings can't be derived for a generic struct"));
    }
    let Data::Struct(data) = &input.data else {
        return Err(Error::new(Span::call_site(), "Settings can only be derived for a struct"));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(Error::new(Span::call_site(), "Settings needs a struct with named fields"));
    };

    let struct_attr = settings_attr(&input.attrs)?;
    let title = struct_attr.title.unwrap_or_else(|| ident.to_string());
    let group_doc = doc_text(&input.attrs);

    let mut variables = Vec::new();
    let mut nested_groups = Vec::new();
    let mut reads = Vec::new();
    let mut shows = Vec::new();
    let mut debugs = Vec::new();

    for field in &fields.named {
        let name = field.ident.as_ref().expect("named field");
        let ty = &field.ty;
        let field_attr = settings_attr(&field.attrs)?;
        let env_attrs: Vec<&Attribute> = field.attrs.iter().filter(|a| a.path().is_ident("env")).collect();

        if field_attr.nested {
            if !env_attrs.is_empty() {
                return Err(Error::new_spanned(name, "a nested field has no `env` attribute"));
            }
            nested_groups.push(quote! { <#ty as ::envschema::Settings>::groups(out); });
            reads.push(quote! { #name: <#ty as ::envschema::Settings>::read(loader), });
            shows.push(quote! { ::envschema::Settings::describe(&self.#name, out); });
            debugs.push(quote! { .field(stringify!(#name), &self.#name) });
            continue;
        }

        let [attr] = env_attrs.as_slice() else {
            return Err(Error::new_spanned(
                name,
                "each field needs one `#[env(\"NAME\", ...)]` attribute, or `#[settings(nested)]`",
            ));
        };
        let env: EnvAttr = attr.parse_args()?;
        let description = doc_text(&field.attrs);
        if description.is_empty() {
            return Err(Error::new_spanned(
                name,
                "document the setting: its doc comment is its description in the docs",
            ));
        }
        let var_name = env.name.value();
        if var_name.is_empty() || !var_name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
            return Err(Error::new(env.name.span(), "a variable's name is upper case letters, digits and underscores"));
        }

        let inner = option_inner(ty);
        let value_ty = inner.unwrap_or(ty);
        let read = match (inner.is_some(), env.default.is_some(), env.required) {
            (true, false, false) => quote! { loader.optional::<#value_ty>(&VARIABLE) },
            (false, true, false) => quote! { loader.defaulted::<#value_ty>(&VARIABLE) },
            (false, false, true) => quote! { loader.required::<#value_ty>(&VARIABLE) },
            (true, _, _) => {
                return Err(Error::new_spanned(ty, "an Option setting takes neither `default` nor `required`"));
            }
            (false, true, true) => {
                return Err(Error::new_spanned(name, "a setting is either `required` or has a `default`"));
            }
            (false, false, false) => {
                return Err(Error::new_spanned(
                    ty,
                    "a setting that isn't an Option needs `default = ...` or `required`",
                ));
            }
        };
        if env.required_in_production && inner.is_none() {
            return Err(Error::new_spanned(ty, "`required_in_production` is for Option settings"));
        }

        let default = match &env.default {
            Some(d) => quote! { ::core::option::Option::Some(#d) },
            None => quote! { ::core::option::Option::None },
        };
        let example = match &env.example {
            Some(e) => quote! { ::core::option::Option::Some(#e) },
            None => quote! { ::core::option::Option::None },
        };
        let (required, required_in_production, secret) = (env.required, env.required_in_production, env.secret);
        let variable = quote! {
            ::envschema::Variable {
                name: #var_name,
                description: #description,
                kind: <#value_ty as ::envschema::Value>::KIND,
                default: #default,
                example: #example,
                required: #required,
                required_in_production: #required_in_production,
                secret: #secret,
            }
        };
        variables.push(variable.clone());
        reads.push(quote! { #name: { const VARIABLE: ::envschema::Variable = #variable; #read }, });

        let shown = if inner.is_some() {
            quote! { self.#name.as_ref().map(::envschema::Value::show) }
        } else {
            quote! { ::core::option::Option::Some(::envschema::Value::show(&self.#name)) }
        };
        shows.push(quote! {
            out.push(::envschema::Shown::new(#var_name, #secret, #shown));
        });
        debugs.push(match (secret, inner.is_some()) {
            (true, true) => quote! { .field(stringify!(#name), &self.#name.as_ref().map(|_| ::envschema::Redacted)) },
            (true, false) => quote! { .field(stringify!(#name), &::envschema::Redacted) },
            (false, _) => quote! { .field(stringify!(#name), &self.#name) },
        });
    }

    let own_group = if variables.is_empty() {
        quote! {}
    } else {
        quote! {
            out.push(::envschema::Group {
                title: #title,
                description: #group_doc,
                variables: ::std::vec![#(#variables),*],
                external: false,
            });
        }
    };

    Ok(quote! {
        impl ::envschema::Settings for #ident {
            fn groups(out: &mut ::std::vec::Vec<::envschema::Group>) {
                #own_group
                #(#nested_groups)*
            }

            fn read(loader: &mut ::envschema::Loader<'_>) -> Self {
                Self { #(#reads)* }
            }

            fn describe(&self, out: &mut ::std::vec::Vec<::envschema::Shown>) {
                #(#shows)*
            }
        }

        impl ::core::fmt::Debug for #ident {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.debug_struct(stringify!(#ident)) #(#debugs)* .finish()
            }
        }
    })
}
