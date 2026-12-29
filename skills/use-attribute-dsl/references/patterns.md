# attribute-dsl integration patterns

These patterns use this checkout of `attribute-dsl` with `syn` 3. Parsing examples assume a
`syn::Attribute` named `attr` inside a function returning `syn::Result`. The
substitution and expansion examples also use a parsed `chain` and a
`syn::Field` named `field`.

## Choose the outer parser

| Attribute arguments | Parser |
|---|---|
| `Root::<_>.first(1)` | `AttributeChain` |
| `name = Root::<_>` | `ChainEntry` |
| `Root::<_>, name = Other::<i32>` | `ChainList` |
| `fields(Root::<_>, name = Other::<i32>)` | `NamedChainGroup` |

Parse through the attribute to preserve its source spans:

```rust
let chain = attr.parse_args::<attribute_dsl::AttributeChain>()?;
let entry = attr.parse_args::<attribute_dsl::ChainEntry>()?;
let list = attr.parse_args::<attribute_dsl::ChainList>()?;
let group = attr.parse_args::<attribute_dsl::NamedChainGroup>()?;
```

The four lines are alternatives; choose the one matching the consumer's
complete outer grammar.

Keep outer attributes off the chain and its receivers. Use `cfg_attr` on the
field to conditionally apply a helper attribute. Preserve attributes on call
arguments when quoting the parsed expressions.

## Substitute the subject type

Replace `_` in a parsed root with the annotated field type:

```rust
let root = attribute_dsl::substitute_infer_in_path(
    chain.root_path(),
    &field.ty,
);
```

Use `substitute_infer_in_type` for a standalone `syn::Type` and
`substitute_infer_in_expr` for paths and types nested in a `syn::Expr`. Use
`split_terminal_single_type_arg(path, "validator")?` when absent, inferred, and
explicit final type arguments select different expansion behavior.
A `macro_rules!` wrapper can forward `_` as a `$ty:ty` fragment without
changing its classification. A forwarded `Option<_>` stays explicit.

Quote the substituted tree directly. Preserve any parentheses the helper
adds around bounds, as in `&(dyn Send + Sync)`, including when a macro
forwards the placeholder or replacement.

Root substitution leaves call arguments and method turbofish as parsed. If `_`
inside a call argument also denotes the subject type, apply
`substitute_infer_in_expr` to that argument before quoting it. Handle method
type arguments according to the consumer's grammar.

## Quote calls and completion

Quote the calls directly to keep the span of each dot and argument comma,
including a trailing comma. The parenthesized argument list keeps one group
span. For diagnostics, pass the `ChainCall` to
`syn::Error::new_spanned` to highlight the whole call or pass `call.method()`
to highlight only its name.

```rust
let calls = chain.calls();

let completion = chain
    .completion_marker()
    .map(|marker| quote::quote! { .#marker })
    .unwrap_or_default();

let expanded = quote::quote! {
    #root::builder_for("field") #(#calls)* #completion
};
```

`builder_for` is the consumer-owned constructor in this example. It must return
the real receiver type before the marker access.

## Configure completion parsing

Use the exact marker identifier without spaces or comments. Spell Rust 2024
keywords as raw identifiers such as `r#gen`. Quote the returned identifier
directly to preserve the span of the trailing dot or explicit marker.
Choose `chain()`, `entry()`, `list()`, or `group()` to apply the same options to
every chain in the attribute.

```rust
let options = attribute_dsl::ChainParseOptions::new()
    .completion_marker("completeHere");
let parser = attribute_dsl::ChainParser::new(options);
let group = attr.parse_args_with(parser.group())?;
```

When the consumer cannot emit typed completion probes, use strict parsing.
Propagate its error with `?` to highlight the trailing dot or explicit marker.

```rust
let parser = attribute_dsl::ChainParser::strict();
let list = attr.parse_args_with(parser.list())?;
```

The ordinary `Parse` implementations use the default chain options.
For a single chain, `AttributeChain::parse_with_options` and
`AttributeChain::parse_tokens_with_options` also accept custom options.

## Focus consumer tests

- Accept root-only chains and ordered calls with arguments and turbofish.
- Accept labels, empty lists or groups, and trailing commas when the grammar
  exposes those forms.
- Reject associated-constructor roots, arbitrary expressions, and ordinary
  field access.
- Cover absent, `_`, and explicit terminal type arguments when they select
  different behavior.
- Cover trailing-dot input and disabled probes when completion behavior is part
  of the contract.
