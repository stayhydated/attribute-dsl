# Emit completion probes

Completion probes let an incomplete trailing dot produce rust-analyzer method
completion inside an attribute token tree. Use them only when the macro emits
the marker after a real typed receiver.

## Handle a trailing dot

With the default options, `Root::<_>.first(1).` parses as a chain whose terminal
marker is `raCompletionMarker`:

```rust
# extern crate attribute_dsl;
# extern crate quote;
# extern crate syn;
use attribute_dsl::AttributeChain;
use quote::quote;

let chain: AttributeChain = syn::parse_str("Root::<_>.first(1).")?;
assert!(chain.has_completion_probe());

let completion = chain
    .completion_marker()
    .map(|marker| quote! { .#marker })
    .unwrap_or_default();

# Ok::<(), syn::Error>(())
```

Append `completion` after the application-owned constructor and parsed calls.
At that position, the missing marker method gives rust-analyzer a typed
receiver and allows it to offer the receiver's methods at the original dot.
A recovered marker carries the trailing dot's source span. An explicit marker
such as `Root::<_>.raCompletionMarker` keeps its own span.

## Configure the marker

Use one stable Rust identifier when the consumer needs a custom marker:

```rust
# extern crate attribute_dsl;
# extern crate quote;
# extern crate syn;
use attribute_dsl::{AttributeChain, ChainParseOptions};
use quote::quote;

let options = ChainParseOptions::new().completion_marker("completeHere");
let chain = AttributeChain::parse_tokens_with_options(
    quote!(Root::<_>.first(1).),
    &options,
)?;

assert_eq!(
    chain
        .completion_marker()
        .expect("the input ends with a probe")
        .to_string(),
    "completeHere"
);

# Ok::<(), syn::Error>(())
```

Use the exact identifier spelling without surrounding spaces or comments.
For a Rust 2024 keyword, use a raw identifier such as `r#gen` in both the
configuration and explicit probes (`Root.r#gen`).
An invalid marker produces a `syn::Error` at the trailing dot during recovery.

## Apply options to every entry

Use `ChainParser::new(options)` to reuse the same settings across attributes.
Select `chain()`, `entry()`, `list()`, or `group()` to match the outer syntax.
Both recovered and explicit markers use those settings, even in later entries.

```rust
# extern crate attribute_dsl;
# extern crate syn;
use attribute_dsl::{ChainParseOptions, ChainParser};

let parser = ChainParser::new(ChainParseOptions::new().completion_marker("probe"));
let attr: syn::Attribute = syn::parse_quote! {
    #[check(each(Root::<A, B>., next = Other.probe))]
};
let group = attr.parse_args_with(parser.group())?;
for entry in group.entries() {
    assert_eq!(entry.chain().completion_marker().unwrap(), "probe");
}

# Ok::<(), syn::Error>(())
```

For token streams or strings, import `syn::parse::Parser` and call
`parser.list().parse2(tokens)` or `parser.list().parse_str(source)`.
The ordinary `syn::parse::Parse` implementations still use the default options.

## Reject probe syntax

When a macro cannot emit a typed receiver, use `ChainParser::strict()`.
Propagate the parse error with `?` to highlight the trailing dot or explicit
marker, even in a later list entry. A method call such as
`Root.raCompletionMarker()` remains a regular call.

```rust
# extern crate attribute_dsl;
# extern crate syn;
use attribute_dsl::ChainParser;
use syn::parse::Parser;

let parser = ChainParser::strict();
assert!(parser.list().parse_str("First, next = Other.").is_err());
assert!(parser.list().parse_str("First, next = Other.raCompletionMarker").is_err());
assert!(parser.list().parse_str("First, next = Other.first(1)").is_ok());
```

This is equivalent to setting
`ChainParseOptions::new().allow_completion_probe(CompletionProbeParsing::Disabled)`.
It rejects both trailing-dot recovery and an explicit terminal completion marker.

## Preserve later list entries

Completion recovery stops at the next list separator. Commas inside generic
arguments stay with the current entry, so later entries remain available:

```rust
# extern crate attribute_dsl;
# extern crate syn;
use attribute_dsl::ChainList;

let list: ChainList = syn::parse_str(
    "first = Root::<A, B>., second = Other::<String>",
)?;

assert!(list.entries()[0].chain().has_completion_probe());
assert_eq!(list.entries().len(), 2);

# Ok::<(), syn::Error>(())
```

If parsing succeeds but rust-analyzer offers no methods, inspect the generated
expression. The constructor and all preceding calls must resolve to the desired
receiver type before the marker access.
