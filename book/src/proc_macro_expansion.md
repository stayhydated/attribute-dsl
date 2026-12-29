# Build a proc-macro expansion

Build an expansion by parsing each matching attribute, substituting its subject
type, preserving every call in order, and appending a completion marker only
when the parsed chain contains one.

## Expand one attribute

For each attribute:

1. Parse the arguments with `attr.parse_args::<AttributeChain>()?`.
2. Substitute the field type into `chain.root_path()`.
3. Quote the application-owned constructor using the substituted root.
4. Quote `chain.calls()` in order. Each `ChainCall` preserves its leading dot,
   method, optional turbofish, and argument commas. The parenthesized argument
   list keeps its source span as a group.
5. Append `chain.completion_marker()` when it exists.

```rust
# extern crate attribute_dsl;
# extern crate proc_macro2;
# extern crate quote;
# extern crate syn;
use attribute_dsl::{AttributeChain, substitute_infer_in_path};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Attribute, Type};

fn expand_attribute(
    attr: &Attribute,
    field_ty: &Type,
    field_name: &str,
) -> syn::Result<TokenStream> {
    let chain = attr.parse_args::<AttributeChain>()?;
    let root = substitute_infer_in_path(chain.root_path(), field_ty);

    let calls = chain.calls();
    let completion = chain
        .completion_marker()
        .map(|marker| quote! { .#marker })
        .unwrap_or_default();

    Ok(quote! {
        #root::builder_for(#field_name) #(#calls)* #completion
    })
}

# let attr: Attribute = syn::parse_quote!(#[example(Root::<_>.first(1))]);
# let expanded = expand_attribute(&attr, &syn::parse_quote!(i32), "value")?;
# let expected = quote!(Root::<i32>::builder_for("value").first(1));
# assert_eq!(expanded.to_string(), expected.to_string());
# Ok::<(), syn::Error>(())
```

The consumer owns `builder_for`, its arguments, and the final generated item.
Keeping construction outside the parser lets multiple macro crates share the
chain grammar while producing different domain-specific code.

This example substitutes `_` in the root and preserves call arguments as
written. If the consumer also interprets `_` in call arguments as the field
type, apply `substitute_infer_in_expr` to those arguments before quoting them.

When wrapping the expansion in an inherent `impl`, use
`input.generics.split_for_impl()` to keep lifetimes, type parameters, const
parameters, and the `where` clause in scope for the substituted field type.
The derive-style example below shows how to quote the three returned parts.

## Preserve completion typing

A complete chain has no marker, so its normal expansion ends after the final
call. For trailing-dot input, the marker must follow the same constructor and
calls so rust-analyzer sees the real receiver type at the cursor. Disable probe
parsing when the expansion cannot maintain that invariant.

## Report and test failures

Return parsing and semantic failures as `syn::Error` values. Use
`syn::Error::new_spanned` for consumer-owned checks so the diagnostic points to
the relevant root, method, or argument.

Test at least:

- a root-only chain;
- ordered calls with arguments and turbofish syntax;
- inferred and explicit subject types;
- rejected non-path roots; and
- trailing-dot input when completion probes are enabled.

Run the repository's complete derive-style example from its root:

```console
cargo run -p attribute-dsl --example derive_field_attrs --locked
```

`examples/derive_field_attrs.rs` checks the emitted tokens, including the
substituted field type and completion marker.
