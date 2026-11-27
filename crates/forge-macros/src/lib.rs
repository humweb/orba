//! The `#[tool]` attribute. Use it through `forge_ai::tool` or
//! `forge::ai::tool`, where it is documented.

use proc_macro::TokenStream;
use proc_macro_crate::{FoundCrate, crate_name};
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{format_ident, quote};
use syn::parse::Parser as _;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::{Attribute, Expr, ExprLit, FnArg, ItemFn, Lit, Meta, Pat, Token};

#[proc_macro_attribute]
pub fn tool(arguments: TokenStream, item: TokenStream) -> TokenStream {
    match expand(arguments.into(), item.into()) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

/// The path of `forge_ai` as the crate using the macro can name it: its
/// own dependency on `forge-ai`, or `forge::ai` if it depends on `forge`.
fn forge_ai() -> TokenStream2 {
    let named = |name: String| {
        let ident = syn::Ident::new(&name, Span::call_site());
        quote!(::#ident)
    };
    match (crate_name("forge-ai"), crate_name("forge")) {
        (Ok(FoundCrate::Itself), _) => quote!(::forge_ai),
        (Ok(FoundCrate::Name(name)), _) => named(name),
        (_, Ok(FoundCrate::Itself)) => quote!(::forge::ai),
        (_, Ok(FoundCrate::Name(name))) => {
            let forge = named(name);
            quote!(#forge::ai)
        }
        _ => quote!(::forge_ai),
    }
}

/// The text of the doc comments among `attributes`, one line each.
fn docs(attributes: &[Attribute]) -> Vec<String> {
    attributes
        .iter()
        .filter(|attribute| attribute.path().is_ident("doc"))
        .filter_map(|attribute| match &attribute.meta {
            Meta::NameValue(pair) => match &pair.value {
                Expr::Lit(ExprLit { lit: Lit::Str(text), .. }) => Some(text.value().trim().to_owned()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn expand(arguments: TokenStream2, item: TokenStream2) -> syn::Result<TokenStream2> {
    let mut function: ItemFn = syn::parse2(item)?;
    let name = function.sig.ident.clone();
    let mut tool_name = name.to_string();
    let mut requires_approval = false;

    for option in Punctuated::<Meta, Token![,]>::parse_terminated.parse2(arguments)? {
        match &option {
            Meta::Path(path) if path.is_ident("requires_approval") => requires_approval = true,
            Meta::NameValue(pair) if pair.path.is_ident("name") => match &pair.value {
                Expr::Lit(ExprLit { lit: Lit::Str(text), .. }) => tool_name = text.value(),
                other => return Err(syn::Error::new(other.span(), "the tool's name must be a string")),
            },
            other => return Err(syn::Error::new(other.span(), "expected `requires_approval` or `name = \"...\"`")),
        }
    }

    let description = docs(&function.attrs).join("\n").trim().to_owned();
    if description.is_empty() {
        return Err(syn::Error::new(
            name.span(),
            "a tool needs a doc comment: it is how the model knows what the tool does and when to call it",
        ));
    }
    if let Some(receiver) = function.sig.receiver() {
        return Err(syn::Error::new(receiver.span(), "a tool must be a free function, not a method"));
    }

    // Each parameter becomes a field of the input the model fills in. Doc
    // comments on a parameter describe that field to the model; they are
    // taken off the function itself, where Rust does not allow them.
    let mut fields = Vec::new();
    let mut names = Vec::new();
    for input in function.sig.inputs.iter_mut() {
        let FnArg::Typed(parameter) = input else { continue };
        let Pat::Ident(pattern) = parameter.pat.as_ref() else {
            return Err(syn::Error::new(parameter.pat.span(), "a tool's parameters must be plain names"));
        };
        let field = pattern.ident.clone();
        let ty = parameter.ty.clone();
        let field_docs = docs(&parameter.attrs);
        parameter.attrs.retain(|attribute| !attribute.path().is_ident("doc"));
        fields.push(quote! {
            #(#[doc = #field_docs])*
            #field: #ty
        });
        names.push(field);
    }

    let forge_ai = forge_ai();
    let private = quote!(#forge_ai::__private);
    let serde_path = quote!(#private::serde).to_string().replace(' ', "");
    let schemars_path = quote!(#private::schemars).to_string().replace(' ', "");
    let input = format_ident!("__{}ToolInput", name);
    let maker = format_ident!("{}_tool", name);
    let visibility = function.vis.clone();
    let call = if function.sig.asyncness.is_some() { quote!(#name(#(input.#names),*).await) } else { quote!(#name(#(input.#names),*)) };
    let maker_doc = format!("The model tool `{tool_name}`, which calls [`{name}`].");

    Ok(quote! {
        #function

        #[doc(hidden)]
        #[allow(non_camel_case_types)]
        #[derive(#private::serde::Deserialize, #private::schemars::JsonSchema)]
        #[serde(crate = #serde_path)]
        #[schemars(crate = #schemars_path)]
        #visibility struct #input {
            #(#fields),*
        }

        #[doc = #maker_doc]
        #visibility fn #maker() -> #forge_ai::Tool {
            #forge_ai::Tool::new(#tool_name, #description, |input: #input| async move {
                #private::ToolOutput::into_tool_output(#call)
            })
            .requires_approval(#requires_approval)
        }
    })
}
