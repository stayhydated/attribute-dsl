use proc_macro2::{Span, TokenStream, TokenTree};
use quote::{ToTokens as _, quote};
use syn::parse::{Parse, ParseStream, discouraged::Speculative as _};
use syn::punctuated::Pair;
use syn::spanned::Spanned as _;
use syn::{AngleBracketedGenericArguments, Error, Expr, Ident, Path, Result, Token, parenthesized};

/// The method name rust-analyzer should complete against after a trailing dot.
///
/// Attribute parsers can accept incomplete syntax such as `TypeName.` by
/// appending this marker, then generated code can emit a method access on the
/// real builder value so rust-analyzer offers builder methods at the original
/// cursor.
pub const DEFAULT_COMPLETION_MARKER: &str = "raCompletionMarker";

/// Options for [`AttributeChain`] and [`ChainParser`].
#[derive(Clone, Debug)]
pub struct ChainParseOptions {
    completion_marker: String,
    allow_completion_probe: CompletionProbeParsing,
}

impl Default for ChainParseOptions {
    fn default() -> Self {
        Self {
            completion_marker: DEFAULT_COMPLETION_MARKER.to_owned(),
            allow_completion_probe: CompletionProbeParsing::Enabled,
        }
    }
}

/// Whether completion-probe syntax is accepted while parsing a chain.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompletionProbeParsing {
    /// Accept trailing-dot recovery and explicit completion-marker syntax.
    Enabled,
    /// Reject trailing-dot recovery and explicit completion-marker syntax.
    Disabled,
}

impl CompletionProbeParsing {
    fn is_enabled(self) -> bool {
        matches!(self, Self::Enabled)
    }
}

impl ChainParseOptions {
    /// Create parser options with completion probes enabled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the field/method marker inserted when the input ends in a dot.
    ///
    /// Use a valid Rust 2024 identifier, including the raw prefix for reserved
    /// words such as `r#gen`. Invalid markers cause trailing-dot recovery to
    /// return a parse error.
    pub fn completion_marker(mut self, marker: impl Into<String>) -> Self {
        self.completion_marker = marker.into();
        self
    }

    /// Set whether completion-probe parsing is enabled.
    ///
    /// Completion probes are useful for consumers that emit typed
    /// rust-analyzer probe code. Consumers that only accept complete chains can
    /// disable probes to reject both trailing-dot recovery and explicit marker
    /// syntax.
    pub fn allow_completion_probe(mut self, allow: CompletionProbeParsing) -> Self {
        self.allow_completion_probe = allow;
        self
    }

    fn completion_marker_ident(&self, dot: Span) -> Result<Ident> {
        // Parsing alone also accepts surrounding whitespace and comments,
        // but explicit probes compare the identifier to the entire setting.
        if let Ok(mut marker) = syn::parse_str::<Ident>(&self.completion_marker)
            && marker == self.completion_marker.as_str()
        {
            marker.set_span(dot);
            return Ok(marker);
        }
        Err(Error::new(
            dot,
            "completion marker must be a valid Rust identifier",
        ))
    }
}

/// Apply one set of completion options to every chain in an attribute.
///
/// Pass the selected parser to [`syn::Attribute::parse_args_with`] or use
/// [`syn::parse::Parser`] to parse tokens or strings. The syntax types' own
/// [`Parse`] implementations continue to use the default options.
///
/// ```
/// use attribute_dsl::ChainParser;
///
/// let attr: syn::Attribute = syn::parse_quote!(#[check(each(First, next = Other.))]);
/// let parser = ChainParser::strict();
/// assert!(attr.parse_args_with(parser.group()).is_err());
/// ```
#[derive(Clone, Debug, Default)]
pub struct ChainParser {
    options: ChainParseOptions,
}

impl ChainParser {
    /// Use the given options for all four syntax forms.
    pub fn new(options: ChainParseOptions) -> Self {
        Self { options }
    }

    /// Reject trailing dots and explicit completion markers.
    ///
    /// The error points at the trailing dot or the marker identifier.
    pub fn strict() -> Self {
        Self::new(ChainParseOptions::new().allow_completion_probe(CompletionProbeParsing::Disabled))
    }

    /// Parse one [`AttributeChain`].
    pub fn chain(&self) -> impl Fn(ParseStream<'_>) -> Result<AttributeChain> {
        |input| AttributeChain::parse_with_options(input, &self.options)
    }

    /// Parse one optionally labeled [`ChainEntry`].
    pub fn entry(&self) -> impl Fn(ParseStream<'_>) -> Result<ChainEntry> {
        |input| ChainEntry::parse_with_options(input, &self.options)
    }

    /// Parse a comma-separated [`ChainList`], allowing a trailing comma.
    pub fn list(&self) -> impl Fn(ParseStream<'_>) -> Result<ChainList> {
        |input| ChainList::parse_with_options(input, &self.options)
    }

    /// Parse a [`NamedChainGroup`] and all its entries.
    pub fn group(&self) -> impl Fn(ParseStream<'_>) -> Result<NamedChainGroup> {
        |input| NamedChainGroup::parse_with_options(input, &self.options)
    }
}

/// A parsed Rust attribute expression made from a path root and zero or more dot calls.
///
/// Accepted roots are:
///
/// - a path, such as `RangeValidation::<_>`.
///
/// Qualified-self roots such as `<T as Trait>::Builder` are rejected because
/// their type qualification cannot be represented by the stored [`Path`].
/// Outer attributes on the chain or its receivers are also rejected because
/// expansion would discard them. Attributes on call arguments are preserved.
#[derive(Clone, Debug)]
pub struct AttributeChain {
    root: Path,
    calls: Vec<ChainCall>,
    completion: ChainCompletion,
    span: Span,
}

impl AttributeChain {
    /// Parse an [`AttributeChain`] from a [`ParseStream`] with custom options.
    ///
    /// # Errors
    ///
    /// Returns [`syn::Error`] when the token stream is not a supported path or
    /// dot-call chain, completion probes are disabled for probe syntax, or the
    /// configured completion marker cannot be emitted as a Rust identifier.
    pub fn parse_with_options(input: ParseStream<'_>, options: &ChainParseOptions) -> Result<Self> {
        parse_chain_with_options(input, options)
    }

    /// Parse an [`AttributeChain`] from tokens with custom options.
    ///
    /// # Errors
    ///
    /// Returns [`syn::Error`] for the same syntax and option failures as
    /// [`Self::parse_with_options`].
    pub fn parse_tokens_with_options(
        tokens: TokenStream,
        options: &ChainParseOptions,
    ) -> Result<Self> {
        syn::parse::Parser::parse2(
            |input: ParseStream<'_>| Self::parse_with_options(input, options),
            tokens,
        )
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn root_path(&self) -> &Path {
        &self.root
    }

    pub fn calls(&self) -> &[ChainCall] {
        &self.calls
    }

    pub fn completion(&self) -> &ChainCompletion {
        &self.completion
    }

    pub fn has_completion_probe(&self) -> bool {
        matches!(self.completion, ChainCompletion::DotProbe { .. })
    }

    /// Return the explicit marker or a recovered marker carrying the trailing dot's span.
    pub fn completion_marker(&self) -> Option<&Ident> {
        match &self.completion {
            ChainCompletion::None => None,
            ChainCompletion::DotProbe { marker } => Some(marker),
        }
    }

    pub fn span(&self) -> Span {
        self.span
    }
}

impl Parse for AttributeChain {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        Self::parse_with_options(input, &ChainParseOptions::default())
    }
}

impl quote::ToTokens for AttributeChain {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        self.root.to_tokens(tokens);
        for call in &self.calls {
            call.to_tokens(tokens);
        }
        if let ChainCompletion::DotProbe { marker } = &self.completion {
            quote! { .#marker }.to_tokens(tokens);
        }
    }
}

/// One dot-call in an [`AttributeChain`].
///
/// Quoting the call preserves the span of the dot and each argument comma,
/// including an optional trailing comma. [`syn::token::Paren::surround`]
/// preserves one group span for the entire parenthesized argument list.
#[derive(Clone, Debug)]
pub struct ChainCall {
    dot_token: Token![.],
    method: Ident,
    turbofish: Option<AngleBracketedGenericArguments>,
    paren_token: syn::token::Paren,
    args: Vec<Expr>,
    // Keep args() contiguous while retaining each argument's punctuation.
    commas: Vec<Option<Token![,]>>,
}

impl ChainCall {
    pub fn method(&self) -> &Ident {
        &self.method
    }

    pub fn turbofish(&self) -> Option<&AngleBracketedGenericArguments> {
        self.turbofish.as_ref()
    }

    pub fn args(&self) -> &[Expr] {
        &self.args
    }
}

impl quote::ToTokens for ChainCall {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        self.dot_token.to_tokens(tokens);
        self.method.to_tokens(tokens);
        self.turbofish.to_tokens(tokens);
        self.paren_token.surround(tokens, |tokens| {
            for (arg, comma) in self.args.iter().zip(&self.commas) {
                arg.to_tokens(tokens);
                comma.to_tokens(tokens);
            }
        });
    }
}

/// Completion state for a parsed chain.
#[derive(Clone, Debug)]
pub enum ChainCompletion {
    /// The chain ended without a completion probe.
    None,
    /// The chain ended at a completion marker after a dot.
    DotProbe {
        /// Marker identifier emitted by completion-probe recovery.
        marker: Ident,
    },
}

/// A single chain entry, optionally labeled as `label = Chain`.
#[derive(Clone, Debug)]
pub struct ChainEntry {
    label: Option<Ident>,
    chain: AttributeChain,
}

impl ChainEntry {
    fn parse_with_options(input: ParseStream<'_>, options: &ChainParseOptions) -> Result<Self> {
        let label = parse_optional_label(input)?;
        let chain = AttributeChain::parse_with_options(input, options)?;
        Ok(Self { label, chain })
    }

    pub fn label(&self) -> Option<&Ident> {
        self.label.as_ref()
    }

    pub fn chain(&self) -> &AttributeChain {
        &self.chain
    }

    pub fn into_chain(self) -> AttributeChain {
        self.chain
    }
}

impl Parse for ChainEntry {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        Self::parse_with_options(input, &ChainParseOptions::default())
    }
}

/// A comma-separated list of [`ChainEntry`] values.
#[derive(Clone, Debug, Default)]
pub struct ChainList {
    entries: Vec<ChainEntry>,
}

impl ChainList {
    fn parse_with_options(input: ParseStream<'_>, options: &ChainParseOptions) -> Result<Self> {
        // syn's parse_terminated_with takes a function pointer, so it cannot
        // capture the options shared by these entries.
        let mut entries = Vec::new();
        while !input.is_empty() {
            entries.push(ChainEntry::parse_with_options(input, options)?);
            if !input.is_empty() {
                input.parse::<Token![,]>()?;
            }
        }
        Ok(Self { entries })
    }

    pub fn entries(&self) -> &[ChainEntry] {
        &self.entries
    }

    pub fn into_entries(self) -> Vec<ChainEntry> {
        self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl Parse for ChainList {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        Self::parse_with_options(input, &ChainParseOptions::default())
    }
}

/// A named parenthesized chain group such as `each(Thing.a(1), other = Thing.b(2))`.
#[derive(Clone, Debug)]
pub struct NamedChainGroup {
    name: Ident,
    entries: Vec<ChainEntry>,
}

impl NamedChainGroup {
    fn parse_with_options(input: ParseStream<'_>, options: &ChainParseOptions) -> Result<Self> {
        let name = input.parse::<Ident>()?;
        let content;
        parenthesized!(content in input);
        let entries = ChainList::parse_with_options(&content, options)?.into_entries();
        Ok(Self { name, entries })
    }

    pub fn name(&self) -> &Ident {
        &self.name
    }

    pub fn entries(&self) -> &[ChainEntry] {
        &self.entries
    }
}

impl Parse for NamedChainGroup {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        Self::parse_with_options(input, &ChainParseOptions::default())
    }
}

fn parse_chain_with_options(
    input: ParseStream<'_>,
    options: &ChainParseOptions,
) -> Result<AttributeChain> {
    let fork = input.fork();
    let (expr, advanced_fork) = match fork.parse::<Expr>() {
        Ok(expr) => {
            if !fork.is_empty() && fork.peek(Token![.]) {
                match parse_trailing_dot_probe_expr(&fork, expr.to_token_stream(), options)? {
                    Some(expr) => (expr, fork),
                    None => return Err(invalid_chain_syntax_error(input)),
                }
            } else {
                (expr, fork)
            }
        },
        Err(_) if input.is_empty() || input.peek(Token![,]) => {
            return Err(invalid_chain_syntax_error(input));
        },
        Err(error) => {
            let fallback = input.fork();
            match parse_trailing_dot_probe_expr(&fallback, TokenStream::new(), options)? {
                Some(expr) => (expr, fallback),
                None => return Err(error),
            }
        },
    };
    input.advance_to(&advanced_fork);

    let span = expr.span();
    let Some((root, calls, completion)) = analyze_chain_expr(expr, true, options)? else {
        return Err(Error::new(
            span,
            "expected attribute path or dot-call chain",
        ));
    };
    Ok(AttributeChain {
        root,
        calls,
        completion,
        span,
    })
}

fn parse_trailing_dot_probe_expr(
    input: ParseStream<'_>,
    mut probe_expr: TokenStream,
    options: &ChainParseOptions,
) -> Result<Option<Expr>> {
    // Angle brackets are not token groups. Let syn consume qualified roots
    // and turbofishes whole so only list separators stop recovery.
    if probe_expr.is_empty() && (input.peek(Token![<]) || input.peek(Token![#])) {
        // An attribute may precede a qualified path or a parenthesized chain.
        let fork = input.fork();
        if let Ok(path) = fork.parse::<syn::ExprPath>() {
            input.advance_to(&fork);
            path.to_tokens(&mut probe_expr);
        }
    }

    let mut trailing_dot = None;

    while !input.is_empty() && !input.peek(Token![,]) {
        if input.peek(Token![::]) && input.peek3(Token![<]) {
            let Ok(args) = AngleBracketedGenericArguments::parse_turbofish(input) else {
                return Ok(None);
            };
            args.to_tokens(&mut probe_expr);
            trailing_dot = None;
            continue;
        }

        let token: TokenTree = input.parse()?;
        trailing_dot = match &token {
            TokenTree::Punct(punct) if punct.as_char() == '.' => Some(punct.span()),
            _ => None,
        };
        probe_expr.extend([token]);
    }

    let Some(dot) = trailing_dot else {
        return Ok(None);
    };

    // Recognize probes even in strict mode so the diagnostic points at the
    // dot. Let syn's original error stand if the call itself is malformed.
    let marker = match options.completion_marker_ident(dot) {
        Err(_) if !options.allow_completion_probe.is_enabled() => return Ok(None),
        result => result?,
    };
    marker.to_tokens(&mut probe_expr);
    Ok(syn::parse2::<Expr>(probe_expr).ok())
}

fn reject_chain_attributes(attrs: &[syn::Attribute]) -> Result<()> {
    if let Some(attr) = attrs.first() {
        return Err(Error::new_spanned(
            attr,
            "outer attributes are not supported on attribute chains",
        ));
    }
    Ok(())
}

fn analyze_chain_expr(
    expr: Expr,
    is_terminal: bool,
    options: &ChainParseOptions,
) -> Result<Option<(Path, Vec<ChainCall>, ChainCompletion)>> {
    match expr {
        Expr::Group(group) => {
            reject_chain_attributes(&group.attrs)?;
            analyze_chain_expr(*group.expr, is_terminal, options)
        },
        Expr::Paren(paren) => {
            reject_chain_attributes(&paren.attrs)?;
            analyze_chain_expr(*paren.expr, is_terminal, options)
        },
        Expr::Field(field) => {
            reject_chain_attributes(&field.attrs)?;
            let Some((root, calls, _completion)) = analyze_chain_expr(*field.base, false, options)?
            else {
                return Ok(None);
            };

            let syn::Member::Named(marker) = field.member else {
                return Ok(None);
            };

            if !is_terminal || marker != options.completion_marker.as_str() {
                return Ok(None);
            }
            if !options.allow_completion_probe.is_enabled() {
                return Err(Error::new(
                    marker.span(),
                    "expected a complete chain (completion probes are disabled)",
                ));
            }
            // syn accepts `gen` for older editions, but emitting it unescaped
            // would break the generated field access in Rust 2024.
            if marker == "gen" {
                return Err(Error::new(
                    marker.span(),
                    "use `r#gen` as the completion marker because Rust 2024 reserves `gen`",
                ));
            }

            Ok(Some((root, calls, ChainCompletion::DotProbe { marker })))
        },
        Expr::MethodCall(method_call) => {
            reject_chain_attributes(&method_call.attrs)?;
            let Some((root, mut calls, _completion)) =
                analyze_chain_expr(*method_call.receiver, false, options)?
            else {
                return Ok(None);
            };

            let (args, commas) = method_call.args.into_pairs().map(Pair::into_tuple).unzip();
            calls.push(ChainCall {
                dot_token: method_call.dot_token,
                method: method_call.method,
                turbofish: method_call.turbofish,
                paren_token: method_call.paren_token,
                args,
                commas,
            });
            Ok(Some((root, calls, ChainCompletion::None)))
        },
        Expr::Path(path) => {
            reject_chain_attributes(&path.attrs)?;
            if let Some(qself) = &path.qself {
                return Err(Error::new(
                    qself.lt_token.span,
                    "expected an attribute path, not a qualified self type",
                ));
            }
            Ok(Some((path.path, Vec::new(), ChainCompletion::None)))
        },
        _ => Ok(None),
    }
}

fn parse_optional_label(input: ParseStream<'_>) -> Result<Option<Ident>> {
    if !input.peek(Ident) {
        return Ok(None);
    }

    let fork = input.fork();
    let _: Ident = fork.parse()?;
    if !fork.peek(Token![=]) {
        return Ok(None);
    }

    let label = input.parse::<Ident>()?;
    input.parse::<Token![=]>()?;
    Ok(Some(label))
}

fn invalid_chain_syntax_error(input: ParseStream<'_>) -> Error {
    Error::new(
        input.span(),
        "attribute chain syntax expects a path such as `Thing::<_>` or a dot-call chain such as `Thing::<_>.option(value)`",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::assert_matches;
    use syn::parse::Parser as _;
    use syn::{parse_quote, parse_str};

    fn compact(tokens: impl quote::ToTokens) -> String {
        tokens
            .to_token_stream()
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect()
    }

    #[test]
    fn parses_path_root_dot_chain() {
        let chain: AttributeChain = parse_str("validators::RangeValidation::<_>.min(0).max(100)")
            .expect("chain should parse");

        assert_eq!(compact(chain.root()), "validators::RangeValidation::<_>");
        assert_eq!(chain.calls().len(), 2);
        assert_eq!(chain.calls()[0].method().to_string(), "min");
        assert_eq!(chain.calls()[0].args().len(), 1);
        assert_eq!(chain.calls()[1].method().to_string(), "max");
        assert_eq!(
            compact(&chain),
            "validators::RangeValidation::<_>.min(0).max(100)"
        );
    }

    #[test]
    fn parses_root_only_chain_and_accessors() {
        let chain: AttributeChain =
            parse_str("::validators::RangeValidation").expect("root-only chain should parse");

        assert_eq!(compact(chain.root_path()), "::validators::RangeValidation");
        assert_matches!(chain.completion(), ChainCompletion::None);
        assert!(chain.completion_marker().is_none());
        assert!(!chain.has_completion_probe());
        let _span = chain.span();
    }

    #[test]
    fn parses_method_turbofish_and_entry_accessors() {
        let entry: ChainEntry =
            parse_str("field = Validator.map::<String>(value)").expect("labeled entry");

        assert_eq!(entry.label().map(ToString::to_string), Some("field".into()));
        let chain = entry.chain();
        assert_eq!(chain.calls().len(), 1);
        assert_eq!(chain.calls()[0].method().to_string(), "map");
        assert!(chain.calls()[0].turbofish().is_some());

        let chain = entry.into_chain();
        assert_eq!(compact(&chain), "Validator.map::<String>(value)");
    }

    #[test]
    fn quoted_calls_keep_their_source_spans_and_argument_punctuation() {
        for suffix in ["", ".", ".raCompletionMarker"] {
            let source = format!("#[check(Root.first().map::<A, B>(x, y,){suffix})]");
            let attrs = syn::Attribute::parse_outer.parse_str(&source).unwrap();
            let chain = attrs[0].parse_args::<AttributeChain>().unwrap();
            let call = &chain.calls()[1];

            let error = Error::new_spanned(call, "unsupported call");
            assert_eq!(
                error.span().source_text().as_deref(),
                Some(".map::<A, B>(x, y,)"),
                "{source}"
            );
            let emitted: syn::ExprMethodCall = syn::parse2(quote!(receiver #call)).unwrap();
            assert_eq!(
                emitted.paren_token.span.join().source_text().as_deref(),
                Some("(x, y,)"),
                "{source}"
            );
            assert!(emitted.args.trailing_punct(), "{source}");
            let commas: Vec<_> = emitted
                .args
                .pairs()
                .map(|pair| pair.punct().unwrap().span.byte_range())
                .collect();
            let separator = source.find(", y").unwrap();
            let trailing = source.find(",)").unwrap();
            assert_eq!(
                commas,
                [separator..separator + 1, trailing..trailing + 1],
                "{source}"
            );
        }
    }

    #[test]
    fn rejects_associated_call_root_dot_chain() {
        let result = parse_str::<AttributeChain>("StringFaker::builder().with_min_length(5)");

        assert!(result.is_err());
    }

    #[test]
    fn rejects_qualified_self_roots() {
        for input in [
            "<T>::Builder",
            "<T as Trait>::Builder",
            "<T as Trait>::Builder.min(0)",
            "<T as Trait>::Builder.",
            "<T as Trait<A, B>>::Builder.",
        ] {
            let error = parse_str::<AttributeChain>(input).expect_err("qualified root");
            assert!(
                error.to_string().contains("qualified self"),
                "{input}: {error}"
            );
        }
    }

    #[test]
    fn rejects_outer_attributes_at_the_attribute_span() {
        for source in [
            "#[cfg(test)] Root",
            "#[cfg(test)] Root.first()",
            "#[cfg(test)] (Root.first())",
            "#[cfg(test)] (Root.first()).",
            "(#[cfg(test)] Root).first()",
            "(#[cfg(test)] Root.first()).second().",
            "#[cfg(test)] Root.raCompletionMarker",
            "#[cfg(test)] Root.first().",
            "#[cfg(test)] <T as Trait<A, B>>::Builder",
            "#[cfg(test)] <T as Trait<A, B>>::Builder.",
        ] {
            let error = parse_str::<AttributeChain>(source).expect_err(source);
            assert!(
                error.to_string().contains("outer attributes"),
                "{source}: {error}"
            );
            assert_eq!(
                error.span().source_text().as_deref(),
                Some("#[cfg(test)]"),
                "{source}"
            );
        }
    }

    #[test]
    fn rejects_outer_attributes_on_invisible_groups() {
        let group = proc_macro2::Group::new(proc_macro2::Delimiter::None, quote!(Root));
        let error = syn::parse2::<AttributeChain>(quote!(#[cfg(test)] #group))
            .expect_err("attribute on grouped receiver");
        assert!(error.to_string().contains("outer attributes"), "{error}");
    }

    #[test]
    fn preserves_attributes_on_call_arguments() {
        for suffix in ["", "."] {
            let source = format!("Root.first(#[cfg(test)] value){suffix}");
            let chain = parse_str::<AttributeChain>(&source).expect("attributed argument");
            let expected: Expr = parse_quote!(
                #[cfg(test)]
                value
            );
            assert_eq!(chain.calls()[0].args(), std::slice::from_ref(&expected));
            let reparsed = syn::parse2::<AttributeChain>(quote!(#chain)).expect("quoted chain");
            assert_eq!(reparsed.calls()[0].args(), &[expected]);
            assert_eq!(reparsed.has_completion_probe(), !suffix.is_empty());
        }
    }

    #[test]
    fn preserves_qualified_self_in_call_arguments() {
        let chain: AttributeChain =
            parse_str("Validator.value(<T as Trait>::VALUE)").expect("qualified argument");
        assert_eq!(compact(chain), "Validator.value(<TasTrait>::VALUE)");
    }

    #[test]
    fn rejects_non_chain_expressions() {
        assert!(parse_str::<AttributeChain>("1u8..=3u8").is_err());
        assert!(parse_str::<AttributeChain>("\"legacy shorthand\"").is_err());
        assert!(parse_str::<AttributeChain>("make_faker() + other").is_err());
        assert!(parse_str::<AttributeChain>("left + right.").is_err());
        assert!(parse_str::<AttributeChain>("RangeValidation::<_>..").is_err());
    }

    #[test]
    fn malformed_arguments_keep_the_inner_parse_error() {
        let call = "Root.map(1, , 2)";
        let expected = parse_str::<Expr>(call).expect_err("missing argument");
        for suffix in ["", "."] {
            let source = format!("First, next = {call}{suffix}, Last");
            for parser in [ChainParser::default(), ChainParser::strict()] {
                let error = parser
                    .list()
                    .parse_str(&source)
                    .expect_err("invalid second entry");
                assert_eq!(
                    error.span().start().column,
                    "First, next = Root.map(1, ".len()
                );
                assert_eq!(error.to_string(), expected.to_string());
            }
        }
    }

    #[test]
    fn rejects_empty_chain() {
        let result = parse_str::<AttributeChain>("");

        assert!(result.is_err());
    }

    #[test]
    fn rejects_field_expressions_that_are_not_completion_markers() {
        assert!(parse_str::<AttributeChain>("true.raCompletionMarker").is_err());
        assert!(parse_str::<AttributeChain>("RangeValidation.0").is_err());
        assert!(parse_str::<AttributeChain>("RangeValidation.field").is_err());
    }

    #[test]
    fn analyzes_parenthesized_and_grouped_chain_expressions() {
        let chain: AttributeChain =
            parse_str("(RangeValidation::<_>.min(0))").expect("parenthesized chain");
        assert_eq!(compact(&chain), "RangeValidation::<_>.min(0)");

        let expr = Expr::Group(syn::ExprGroup {
            attrs: Vec::new(),
            group_token: Default::default(),
            expr: Box::new(parse_quote!(RangeValidation::<_>)),
        });
        let (root, calls, completion) =
            analyze_chain_expr(expr, true, &ChainParseOptions::default())
                .expect("group analysis should parse")
                .expect("grouped path should be a chain");
        assert_eq!(compact(root), "RangeValidation::<_>");
        assert!(calls.is_empty());
        assert_matches!(completion, ChainCompletion::None);
    }

    #[test]
    fn parses_trailing_dot_completion_probe() {
        let chain: AttributeChain =
            parse_str("RangeValidation::<_>.min(0).").expect("trailing dot should recover");

        assert!(chain.has_completion_probe());
        assert_eq!(
            chain.completion_marker().map(ToString::to_string),
            Some(DEFAULT_COMPLETION_MARKER.to_owned())
        );
        assert_eq!(chain.calls().len(), 1);
        assert_eq!(
            compact(&chain),
            "RangeValidation::<_>.min(0).raCompletionMarker"
        );
    }

    #[test]
    fn completion_spans_distinguish_inserted_and_explicit_markers() {
        let list: ChainList = parse_str("Root.map::<A, B>()., Next.raCompletionMarker")
            .expect("both probes should parse");
        let recovered = list.entries()[0].chain().completion_marker().unwrap();
        let explicit = list.entries()[1].chain().completion_marker().unwrap();

        assert_eq!(recovered.span().source_text().as_deref(), Some("."));
        assert_eq!(recovered.span().start().column, "Root.map::<A, B>()".len());
        assert_eq!(
            explicit.span().source_text().as_deref(),
            Some(DEFAULT_COMPLETION_MARKER)
        );
    }

    #[test]
    fn invalid_marker_errors_point_to_the_recovery_dot() {
        for marker in ["not a marker", " complete ", "complete /* comment */"] {
            let options = ChainParseOptions::new().completion_marker(marker);
            let error = AttributeChain::parse_tokens_with_options(
                "Root.first().".parse().unwrap(),
                &options,
            )
            .expect_err("expected invalid marker");
            assert!(
                error.to_string().contains("valid Rust identifier"),
                "{marker}: {error}"
            );
            assert_eq!(error.span().source_text().as_deref(), Some("."));
        }
    }

    #[test]
    fn completion_markers_respect_rust_2024_keywords() {
        let parser = ChainParser::new(ChainParseOptions::new().completion_marker("gen"));
        for (source, span) in [("Root.", "."), ("Root.gen", "gen")] {
            let error = parser.chain().parse_str(source).expect_err(source);
            assert!(error.to_string().contains("r#gen"), "{error}");
            assert_eq!(error.span().source_text().as_deref(), Some(span));
        }

        let parser = ChainParser::new(ChainParseOptions::new().completion_marker("r#gen"));
        for source in ["Root.", "Root.r#gen"] {
            let chain = parser.chain().parse_str(source).unwrap();
            assert_eq!(chain.completion_marker().unwrap(), "r#gen");
        }
    }

    #[test]
    fn parses_root_trailing_dot_completion_probe() {
        let chain: AttributeChain =
            parse_str("RangeValidation::<_>.").expect("root trailing dot should recover");

        assert!(chain.has_completion_probe());
        assert_eq!(chain.calls().len(), 0);
        assert_eq!(compact(&chain), "RangeValidation::<_>.raCompletionMarker");
    }

    #[test]
    fn parses_root_trailing_dot_completion_probe_before_comma() {
        let list: ChainList =
            parse_str("RangeValidation::<_>., Other").expect("trailing dot before comma");

        assert_eq!(list.entries().len(), 2);
        assert!(list.entries()[0].chain().has_completion_probe());
        assert_eq!(
            compact(list.entries()[0].chain()),
            "RangeValidation::<_>.raCompletionMarker"
        );
    }

    #[test]
    fn recovers_probes_with_generic_commas_before_list_separators() {
        let list: ChainList =
            parse_str("Root::<A, B>., next = Other.map::<Result<A, B>, fn() -> C>(value)., Last")
                .expect("generic commas belong to their chain");

        let entries = list.entries();
        assert_eq!(entries.len(), 3);
        assert_eq!(
            compact(entries[0].chain()),
            "Root::<A,B>.raCompletionMarker"
        );
        assert_eq!(entries[1].label().unwrap(), "next");
        assert_eq!(
            compact(entries[1].chain()),
            "Other.map::<Result<A,B>,fn()->C>(value).raCompletionMarker"
        );
        assert_eq!(compact(entries[2].chain()), "Last");
    }

    #[test]
    fn parses_named_completion_probe_with_infer_placeholder() {
        let chain: AttributeChain = parse_str("RangeValidation::<_>.min(0).raCompletionMarker")
            .expect("named completion marker should parse");

        assert!(chain.has_completion_probe());
        assert_eq!(chain.calls().len(), 1);
        assert_eq!(
            compact(&chain),
            "RangeValidation::<_>.min(0).raCompletionMarker"
        );
    }

    #[test]
    fn rejects_trailing_dot_completion_probe_when_disabled() {
        let options =
            ChainParseOptions::new().allow_completion_probe(CompletionProbeParsing::Disabled);
        let result = AttributeChain::parse_tokens_with_options(
            quote!(RangeValidation::<i32>.min(0).),
            &options,
        );

        assert!(result.is_err());
    }

    #[test]
    fn rejects_root_trailing_dot_completion_probe_when_disabled() {
        let options =
            ChainParseOptions::new().allow_completion_probe(CompletionProbeParsing::Disabled);
        let result =
            AttributeChain::parse_tokens_with_options(quote!(RangeValidation::<i32>.), &options);

        assert!(result.is_err());
    }

    #[test]
    fn rejects_named_completion_probe_when_disabled() {
        let options =
            ChainParseOptions::new().allow_completion_probe(CompletionProbeParsing::Disabled);
        let result = AttributeChain::parse_tokens_with_options(
            quote!(RangeValidation::<i32>.min(0).raCompletionMarker),
            &options,
        );

        assert!(result.is_err());
    }

    #[test]
    fn parses_trailing_dot_completion_probe_with_custom_marker() {
        let options = ChainParseOptions::new().completion_marker("completeHere");
        let chain = AttributeChain::parse_tokens_with_options(
            quote!(RangeValidation::<_>.min(0).),
            &options,
        )
        .expect("trailing dot should recover with custom marker");

        assert!(chain.has_completion_probe());
        assert_eq!(
            chain.completion_marker().map(ToString::to_string),
            Some("completeHere".to_owned())
        );
        assert_eq!(compact(&chain), "RangeValidation::<_>.min(0).completeHere");
    }

    #[test]
    fn strict_parser_rejects_both_probes_in_every_shape() {
        let parser = ChainParser::strict();
        for probe in ["Root.first().", "Root.raCompletionMarker"] {
            let entry = format!("next = {probe}");
            let list = format!("First, {entry}, Last");
            let group = format!("each({list})");
            assert!(parser.chain().parse_str(probe).is_err());
            assert!(parser.entry().parse_str(&entry).is_err());
            assert!(parser.list().parse_str(&list).is_err());
            assert!(parser.group().parse_str(&group).is_err());

            let default: NamedChainGroup = parse_str(&group).unwrap();
            assert!(default.entries()[1].chain().has_completion_probe());
        }

        // A method call with the marker's name is an ordinary call.
        let attr: syn::Attribute =
            parse_quote!(#[check(each(First, next = Root.raCompletionMarker(),))]);
        let group = attr.parse_args_with(parser.group()).unwrap();
        assert_eq!(
            group.entries()[1].chain().calls()[0].method(),
            DEFAULT_COMPLETION_MARKER
        );
    }

    #[test]
    fn disabled_probe_errors_highlight_the_dot_or_marker_in_later_entries() {
        for marker in [DEFAULT_COMPLETION_MARKER, "probe"] {
            let parser = ChainParser::new(
                ChainParseOptions::new()
                    .completion_marker(marker)
                    .allow_completion_probe(CompletionProbeParsing::Disabled),
            );
            for (suffix, expected) in [("", "."), (marker, marker)] {
                let source =
                    format!("#[check(each(First, next = Other.map::<A, B>().{suffix}, Last))]");
                let attrs = syn::Attribute::parse_outer.parse_str(&source).unwrap();
                let error = attrs[0].parse_args_with(parser.group()).unwrap_err();
                assert!(error.to_string().contains("completion probes are disabled"));
                assert_eq!(
                    error.span().source_text().as_deref(),
                    Some(expected),
                    "{source}"
                );
            }
        }
    }

    #[test]
    fn configured_parser_preserves_markers_and_spans_across_entries() {
        let parser = ChainParser::new(ChainParseOptions::new().completion_marker("probe"));
        let chain = parser.chain().parse2(quote!(Root.)).unwrap();
        assert_eq!(chain.completion_marker().unwrap(), "probe");
        let entry = parser.entry().parse_str("next = Root.probe").unwrap();
        assert_eq!(entry.chain().completion_marker().unwrap(), "probe");

        let source = "Root::<A, B>., next = Other.map::<C, D>().probe, Last,";
        let list = parser.list().parse_str(source).unwrap();
        let group = parser
            .group()
            .parse_str(&format!("each({source})"))
            .unwrap();
        for entries in [list.entries(), group.entries()] {
            assert_eq!(entries.len(), 3);
            let recovered = entries[0].chain().completion_marker().unwrap();
            let explicit = entries[1].chain().completion_marker().unwrap();
            assert_eq!(recovered, "probe");
            assert_eq!(recovered.span().source_text().as_deref(), Some("."));
            assert_eq!(entries[1].label().unwrap(), "next");
            assert_eq!(explicit.span().source_text().as_deref(), Some("probe"));
            assert_eq!(compact(entries[2].chain()), "Last");
        }
        assert!(
            parser
                .group()
                .parse_str("each(First, Other.raCompletionMarker)")
                .is_err()
        );
        assert!(parse_str::<ChainList>(source).is_err());
    }

    #[test]
    fn configured_groups_validate_markers_only_at_recovery() {
        let parser = ChainParser::new(ChainParseOptions::new().completion_marker("bad marker"));
        assert!(parser.group().parse_str("each(First, Other)").is_ok());
        let error = parser.group().parse_str("each(First, Other.)").unwrap_err();
        assert!(error.to_string().contains("valid Rust identifier"));
        assert_eq!(error.span().source_text().as_deref(), Some("."));
    }

    #[test]
    fn lists_and_groups_keep_their_separator_rules() {
        let parser = ChainParser::default();
        for (source, valid) in [
            ("", true),
            ("First", true),
            ("First, next = Other,", true),
            (",", false),
            (",First", false),
            ("First,,Other", false),
            ("First Other", false),
            ("First, next = ,", false),
        ] {
            let group = format!("each({source})");
            assert_eq!(parser.list().parse_str(source).is_ok(), valid, "{source}");
            assert_eq!(parser.group().parse_str(&group).is_ok(), valid, "{group}");
        }
    }

    #[test]
    fn parses_empty_chain_list() {
        let list: ChainList = parse_str("").expect("empty list");

        assert!(list.is_empty());
        assert!(list.entries().is_empty());
    }

    #[test]
    fn parses_unlabeled_chain_entry_starting_with_colon() {
        let entry: ChainEntry = parse_str("::Validator").expect("unlabeled absolute path");

        assert!(entry.label().is_none());
        assert_eq!(compact(entry.chain()), "::Validator");
    }

    #[test]
    fn parses_labeled_chain_lists() {
        let list: ChainList = syn::parse_quote! {
            first = Validator::<_>.min(1),
            Validator::<String>,
            built = Faker.weight(2)
        };

        assert_eq!(list.entries().len(), 3);
        assert_eq!(
            list.entries()[0].label().map(ToString::to_string),
            Some("first".to_owned())
        );
        assert!(list.entries()[1].label().is_none());
        assert_eq!(
            list.entries()[2].label().map(ToString::to_string),
            Some("built".to_owned())
        );
    }

    #[test]
    fn parses_named_chain_group() {
        let group: NamedChainGroup = syn::parse_quote! {
            each(tag = TagFaker.length(8), OtherFaker)
        };

        assert_eq!(group.name().to_string(), "each");
        assert_eq!(group.entries().len(), 2);
        assert_eq!(
            group.entries()[0].label().map(ToString::to_string),
            Some("tag".to_owned())
        );
    }
}
