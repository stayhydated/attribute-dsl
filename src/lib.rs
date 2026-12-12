#![doc = include_str!("../README.md")]

mod chain;
mod infer;

#[cfg(test)]
mod property_tests;

pub use chain::{
    AttributeChain, ChainCall, ChainCompletion, ChainEntry, ChainList, ChainParseOptions,
    ChainParser, CompletionProbeParsing, DEFAULT_COMPLETION_MARKER, NamedChainGroup,
};
pub use infer::{
    SingleTypeArg, split_terminal_single_type_arg, substitute_infer_in_expr,
    substitute_infer_in_path, substitute_infer_in_type,
};

// Exercise the book with Cargo's resolved dependencies without exposing it in rustdoc.
#[cfg(doctest)]
mod book {
    #[doc = include_str!("../book/src/getting_started.md")]
    mod getting_started {}
    #[doc = include_str!("../book/src/parse_chain_syntax.md")]
    mod parse_chain_syntax {}
    #[doc = include_str!("../book/src/completion_probes.md")]
    mod completion_probes {}
    #[doc = include_str!("../book/src/infer_placeholders.md")]
    mod infer_placeholders {}
    #[doc = include_str!("../book/src/proc_macro_expansion.md")]
    mod proc_macro_expansion {}
}
