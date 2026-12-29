use attribute_dsl::{AttributeChain, substitute_infer_in_path};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Data, DeriveInput, Field, Fields, parse_quote};

fn main() -> syn::Result<()> {
    let input: DeriveInput = parse_quote! {
        struct Input {
            #[attribute_dsl(RootType::<_>.first(1).map::<A, B>(x, y,).)]
            value: i32,
        }
    };

    let expanded: syn::ItemImpl = syn::parse2(expand_derive(&input)?)?;
    let expected: syn::ItemImpl = parse_quote! {
        impl Input {
            fn __attribute_dsl_probe() {
                let _ = RootType::<i32>::builder_for(stringify!(value))
                    .first(1).map::<A, B>(x, y,).raCompletionMarker;
            }
        }
    };
    assert_eq!(expanded, expected);

    Ok(())
}

#[test]
fn expands_field_with_completion_probe() -> syn::Result<()> {
    main()
}

#[test]
fn preserves_generics_and_where_clause_in_the_generated_impl() -> syn::Result<()> {
    let input: DeriveInput = parse_quote! {
        struct Input<'a, T, const N: usize = 4> where T: Copy {
            #[attribute_dsl(RootType::<_>)]
            items: &'a [T; N],
        }
    };

    let expanded: syn::ItemImpl = syn::parse2(expand_derive(&input)?)?;
    let expected: syn::ItemImpl = parse_quote! {
        impl<'a, T, const N: usize> Input<'a, T, N> where T: Copy {
            fn __attribute_dsl_probe() {
                let _ = RootType::<&'a [T; N]>::builder_for(stringify!(items));
            }
        }
    };
    assert_eq!(expanded, expected);
    Ok(())
}

fn expand_derive(input: &DeriveInput) -> syn::Result<TokenStream> {
    let struct_ident = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let mut field_expansions = Vec::new();

    for field in named_fields(input)? {
        field_expansions.extend(expand_field_attrs(field)?);
    }

    Ok(quote! {
        impl #impl_generics #struct_ident #ty_generics #where_clause {
            fn __attribute_dsl_probe() {
                #(#field_expansions)*
            }
        }
    })
}

fn named_fields(
    input: &DeriveInput,
) -> syn::Result<&syn::punctuated::Punctuated<Field, syn::token::Comma>> {
    match &input.data {
        Data::Struct(data) => match &data.fields {
            Fields::Named(fields) => Ok(&fields.named),
            _ => Err(syn::Error::new_spanned(
                input,
                "example expects a struct with named fields",
            )),
        },
        _ => Err(syn::Error::new_spanned(input, "example expects a struct")),
    }
}

fn expand_field_attrs(field: &Field) -> syn::Result<Vec<TokenStream>> {
    let field_ident = field
        .ident
        .as_ref()
        .expect("named_fields only returns named struct fields");
    let mut expansions = Vec::new();

    for attr in &field.attrs {
        if !attr.path().is_ident("attribute_dsl") {
            continue;
        }

        let chain = attr.parse_args::<AttributeChain>()?;
        let root = substitute_infer_in_path(chain.root_path(), &field.ty);

        let calls = chain.calls();

        let completion = chain
            .completion_marker()
            .map(|marker| quote! { .#marker })
            .unwrap_or_default();

        expansions.push(quote! {
            let _ = #root::builder_for(stringify!(#field_ident)) #(#calls)* #completion;
        });
    }

    Ok(expansions)
}
