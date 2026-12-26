use syn::spanned::Spanned as _;
use syn::visit_mut::{self, VisitMut as _};
use syn::{Error, Expr, GenericArgument, Path, PathArguments, Result, Type};

/// Single terminal type argument split from a path.
#[derive(Clone, Debug)]
pub enum SingleTypeArg {
    /// The path's final segment had no generic arguments.
    None,
    /// The path's final segment used `_` as its only type argument.
    Infer,
    /// The path's final segment used one explicit type argument.
    Explicit(Box<Type>),
}

impl SingleTypeArg {
    /// Return the explicit type argument, if one was present.
    pub fn explicit_type(&self) -> Option<&Type> {
        match self {
            Self::Explicit(ty) => Some(ty),
            Self::None | Self::Infer => None,
        }
    }

    /// Return whether the terminal type argument was `_`.
    pub fn is_infer(&self) -> bool {
        matches!(self, Self::Infer)
    }
}

/// Split a path's final generic argument into a normalized single type arg.
///
/// This is useful for DSLs where `Thing::<_>` means "infer the field type" and
/// `Thing::<T>` pins an explicit target type. An underscore forwarded through
/// a `macro_rules!` type fragment still counts as inferred.
///
/// # Errors
///
/// Returns [`syn::Error`] when the path has no final segment, the final segment
/// has angle brackets without exactly one argument, the argument is not a type,
/// or the final segment uses parenthesized generic arguments.
pub fn split_terminal_single_type_arg(
    mut path: Path,
    subject: &str,
) -> Result<(Path, SingleTypeArg)> {
    let path_span = path.span();
    let last_segment = path
        .segments
        .last_mut()
        .ok_or_else(|| Error::new(path_span, format!("expected {subject} path")))?;

    let args = std::mem::replace(&mut last_segment.arguments, PathArguments::None);
    let type_arg = match args {
        PathArguments::None => SingleTypeArg::None,
        PathArguments::AngleBracketed(mut angle_args) => {
            if angle_args.args.len() != 1 {
                return Err(Error::new(
                    angle_args.span(),
                    format!("{subject} type syntax expects exactly one type argument"),
                ));
            }

            let arg = angle_args.args.pop().expect("len checked");
            match arg {
                GenericArgument::Type(ty) if matches!(ungroup(&ty), Type::Infer(_)) => {
                    SingleTypeArg::Infer
                },
                GenericArgument::Type(ty) => SingleTypeArg::Explicit(Box::new(ty)),
                _ => Err(Error::new(
                    arg.span(),
                    format!("{subject} type syntax expects a type argument"),
                ))?,
            }
        },
        PathArguments::Parenthesized(args) => {
            return Err(Error::new(
                args.span(),
                format!("{subject} path does not support parenthesized arguments"),
            ));
        },
    };

    Ok((path, type_arg))
}

// A macro_rules! type fragment can have invisible delimiters. Look through
// them for classification while preserving the original tree for expansion.
fn ungroup(mut ty: &Type) -> &Type {
    while let Type::Group(group) = ty {
        ty = &group.elem;
    }
    ty
}

/// Substitute `replacement` for every `_` type placeholder inside a type.
///
/// Traverses parsed type nodes, including qualified-self types and types inside
/// const expressions. Macro token bodies are opaque and remain unchanged.
/// Placeholders inside the replacement itself are not substituted.
/// Bounds joined by `+` are parenthesized where Rust requires a type without
/// a top-level `+`, such as the target of a reference.
pub fn substitute_infer_in_type(ty: &Type, replacement: &Type) -> Type {
    let mut ty = ty.clone();
    InferSubstitutor { replacement }.visit_type_mut(&mut ty);
    ty
}

/// Substitute `replacement` for every `_` type placeholder inside an expression.
///
/// Uses the same traversal rules as [`substitute_infer_in_type`].
pub fn substitute_infer_in_expr(expr: &Expr, replacement: &Type) -> Expr {
    let mut expr = expr.clone();
    InferSubstitutor { replacement }.visit_expr_mut(&mut expr);
    expr
}

/// Substitute `replacement` for every `_` type placeholder inside path arguments.
///
/// Uses the same traversal rules as [`substitute_infer_in_type`].
pub fn substitute_infer_in_path(path: &Path, replacement: &Type) -> Path {
    let mut path = path.clone();
    InferSubstitutor { replacement }.visit_path_mut(&mut path);
    path
}

struct InferSubstitutor<'a> {
    replacement: &'a Type,
}

impl InferSubstitutor<'_> {
    // Group the placeholder before traversal so the normal visitor still
    // handles nested types and never descends into a replacement.
    fn group_bounds_if_needed(&self, ty: &mut Type) {
        if !matches!(ungroup(ty), Type::Infer(_)) {
            return;
        }
        let bounds = match ungroup(self.replacement) {
            Type::TraitObject(object) => &object.bounds,
            Type::ImplTrait(opaque) => &opaque.bounds,
            _ => return,
        };
        if bounds.len() > 1 || bounds.trailing_punct() {
            *ty = Type::Paren(syn::TypeParen {
                attrs: Vec::new(),
                paren_token: syn::token::Paren(ty.span()),
                elem: Box::new(ty.clone()),
            });
        }
    }

    fn group_output(&self, output: &mut syn::ReturnType) {
        if let syn::ReturnType::Type(_, ty) = output {
            self.group_bounds_if_needed(ty);
        }
    }
}

impl visit_mut::VisitMut for InferSubstitutor<'_> {
    fn visit_type_mut(&mut self, node: &mut Type) {
        match node {
            Type::Infer(_) => {
                *node = self.replacement.clone();
                return;
            },
            Type::Reference(reference) => self.group_bounds_if_needed(&mut reference.elem),
            Type::Ptr(pointer) => self.group_bounds_if_needed(&mut pointer.elem),
            Type::FnPtr(function) => self.group_output(&mut function.output),
            _ => {},
        }
        visit_mut::visit_type_mut(self, node);
    }

    fn visit_parenthesized_generic_arguments_mut(
        &mut self,
        args: &mut syn::ParenthesizedGenericArguments,
    ) {
        self.group_output(&mut args.output);
        visit_mut::visit_parenthesized_generic_arguments_mut(self, args);
    }

    fn visit_expr_cast_mut(&mut self, cast: &mut syn::ExprCast) {
        self.group_bounds_if_needed(&mut cast.ty);
        visit_mut::visit_expr_cast_mut(self, cast);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proc_macro2::{Delimiter, Group};
    use quote::quote;
    use syn::{Type, parse_quote};

    fn compact(tokens: impl quote::ToTokens) -> String {
        tokens
            .to_token_stream()
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect()
    }

    fn parenthesized_path(output: Type) -> Path {
        let mut inputs = syn::punctuated::Punctuated::new();
        inputs.push(syn::NamedArg {
            attrs: Vec::new(),
            name: None,
            ty: parse_quote!(_),
        });

        Path::from(syn::PathSegment {
            ident: parse_quote!(FnOnce),
            arguments: PathArguments::Parenthesized(syn::ParenthesizedGenericArguments {
                paren_token: Default::default(),
                inputs,
                output: syn::ReturnType::Type(Default::default(), Box::new(output)),
            }),
        })
    }

    #[test]
    fn splits_terminal_single_type_arg() {
        let path: Path = parse_quote!(crate::RangeValidation::<_>);
        let (path, arg) = split_terminal_single_type_arg(path, "validator").expect("valid path");
        assert_eq!(compact(&path), "crate::RangeValidation");
        assert!(arg.is_infer());

        let path: Path = parse_quote!(crate::RangeValidation::<i32>);
        let (_, arg) = split_terminal_single_type_arg(path, "validator").expect("valid path");
        assert_eq!(compact(arg.explicit_type().expect("explicit type")), "i32");
    }

    #[test]
    fn splits_macro_forwarded_types_without_losing_explicit_groups() {
        let infer = Group::new(Delimiter::None, quote!(_));
        let forwarded = Group::new(Delimiter::None, quote!(#infer));
        for fragment in [infer, forwarded] {
            let path: Path = parse_quote!(Root::<#fragment>);
            let (root, arg) = split_terminal_single_type_arg(path, "subject").unwrap();
            assert_eq!(root, parse_quote!(Root));
            assert!(arg.is_infer(), "{arg:?}");
        }

        let explicit = Group::new(Delimiter::None, quote!(Option<_>));
        let path: Path = parse_quote!(Root::<#explicit>);
        let (_, arg) = split_terminal_single_type_arg(path, "subject").unwrap();
        let expected: Type = parse_quote!(#explicit);
        assert_eq!(arg.explicit_type(), Some(&expected));
    }

    #[test]
    fn splits_absent_terminal_type_arg_and_rejects_invalid_args() {
        let path: Path = parse_quote!(crate::RangeValidation);
        let (path, arg) = split_terminal_single_type_arg(path, "validator").expect("valid path");
        assert_eq!(compact(&path), "crate::RangeValidation");
        assert!(!arg.is_infer());
        assert!(arg.explicit_type().is_none());

        let path: Path = parse_quote!(crate::RangeValidation::<i32, String>);
        let err = split_terminal_single_type_arg(path, "validator").expect_err("too many args");
        assert!(
            err.to_string()
                .contains("validator type syntax expects exactly one type argument"),
            "{err}"
        );

        let path: Path = parse_quote!(crate::RangeValidation::<3>);
        let err = split_terminal_single_type_arg(path, "validator").expect_err("const arg");
        assert!(
            err.to_string()
                .contains("validator type syntax expects a type argument"),
            "{err}"
        );

        let path = parenthesized_path(parse_quote!(i32));
        let err = split_terminal_single_type_arg(path, "validator").expect_err("function args");
        assert!(
            err.to_string()
                .contains("validator path does not support parenthesized arguments"),
            "{err}"
        );
    }

    #[test]
    fn rejects_empty_path_and_empty_terminal_arguments() {
        let empty_path = Path {
            leading_colon: None,
            segments: Default::default(),
        };
        let error = split_terminal_single_type_arg(empty_path, "validator")
            .expect_err("an empty path has no terminal segment");
        assert!(error.to_string().contains("expected validator path"));

        let mut path: Path = parse_quote!(crate::RangeValidation::<i32>);
        let segment = path
            .segments
            .last_mut()
            .expect("a parsed path has a segment");
        let PathArguments::AngleBracketed(arguments) = &mut segment.arguments else {
            panic!("the test path has angle-bracketed arguments");
        };
        arguments.args.clear();
        let error = split_terminal_single_type_arg(path, "validator")
            .expect_err("empty angle brackets are not absent arguments");
        assert!(
            error
                .to_string()
                .contains("expects exactly one type argument"),
            "{error}"
        );
    }

    #[test]
    fn substitution_preserves_expression_placeholders() {
        let input: Expr = parse_quote!({
            let _: Option<_> = None;
            _ = value;
        });
        let replacement: Type = parse_quote!(String);
        let expected: Expr = parse_quote!({
            let _: Option<String> = None;
            _ = value;
        });

        assert_eq!(substitute_infer_in_expr(&input, &replacement), expected);
    }

    #[test]
    fn substitutes_infer_in_paths_types_and_exprs() {
        let replacement: Type = parse_quote!(String);
        let path: Path = parse_quote!(crate::Input<Option<_>>);
        assert_eq!(
            compact(substitute_infer_in_path(&path, &replacement)),
            "crate::Input<Option<String>>"
        );

        let ty: Type = parse_quote!(fn([_; 2], &[_]) -> Option<_>);
        assert_eq!(
            compact(substitute_infer_in_type(&ty, &replacement)),
            "fn([String;2],&[String])->Option<String>"
        );

        let expr: Expr = parse_quote!(crate::Select::<_>.searchable(true));
        assert_eq!(
            compact(substitute_infer_in_expr(&expr, &replacement)),
            "crate::Select::<String>.searchable(true)"
        );
    }

    #[test]
    fn substitutes_infer_in_additional_type_forms() {
        let replacement: Type = parse_quote!(String);

        let ptr: Type = parse_quote!(*const _);
        assert_eq!(
            compact(substitute_infer_in_type(&ptr, &replacement)),
            "*constString"
        );

        let trait_object: Type = parse_quote!(dyn Iterator<Item = _> + Send);
        assert_eq!(
            compact(substitute_infer_in_type(&trait_object, &replacement)),
            "dynIterator<Item=String>+Send"
        );

        let impl_trait: Type = parse_quote!(impl Into<_> + Send);
        assert_eq!(
            compact(substitute_infer_in_type(&impl_trait, &replacement)),
            "implInto<String>+Send"
        );

        let tuple: Type = parse_quote!((_, Option<_>));
        assert_eq!(
            compact(substitute_infer_in_type(&tuple, &replacement)),
            "(String,Option<String>)"
        );

        let paren: Type = parse_quote!((Option<_>));
        assert_eq!(
            compact(substitute_infer_in_type(&paren, &replacement)),
            "(Option<String>)"
        );

        let group = Type::Group(syn::TypeGroup {
            attrs: Vec::new(),
            group_token: Default::default(),
            elem: Box::new(parse_quote!(Option<_>)),
        });
        assert_eq!(
            compact(substitute_infer_in_type(&group, &replacement)),
            "Option<String>"
        );

        let never: Type = parse_quote!(!);
        assert_eq!(compact(substitute_infer_in_type(&never, &replacement)), "!");
    }

    #[test]
    fn substitutes_infer_in_path_argument_variants() {
        let replacement: Type = parse_quote!(String);

        let parenthesized = parenthesized_path(parse_quote!(_));
        assert_eq!(
            compact(substitute_infer_in_path(&parenthesized, &replacement)),
            "FnOnce(String)->String"
        );

        let assoc_type: Path = parse_quote!(Trait<Assoc<_> = Result<_, _>>);
        assert_eq!(
            compact(substitute_infer_in_path(&assoc_type, &replacement)),
            "Trait<Assoc<String>=Result<String,String>>"
        );

        let constraint: Path = parse_quote!(Trait<Assoc<_>: Into<_> + From<_>>);
        assert_eq!(
            compact(substitute_infer_in_path(&constraint, &replacement)),
            "Trait<Assoc<String>:Into<String>+From<String>>"
        );

        let lifetime_and_const: Path = parse_quote!(Trait<'static, 3, _>);
        assert_eq!(
            compact(substitute_infer_in_path(&lifetime_and_const, &replacement)),
            "Trait<'static,3,String>"
        );
    }

    #[test]
    fn substitutes_infer_inside_expression_types() {
        let replacement: Type = parse_quote!(String);
        let expr: Expr = parse_quote!(value as *const _);

        assert_eq!(
            compact(substitute_infer_in_expr(&expr, &replacement)),
            "valueas*constString"
        );
    }

    #[test]
    fn substitutes_infer_in_qualified_self_and_const_expressions() {
        let replacement: Type = parse_quote!(String);
        let qualified: Type = parse_quote!(<Vec<_> as Trait>::Item);
        assert_eq!(
            substitute_infer_in_type(&qualified, &replacement),
            parse_quote!(<Vec<String> as Trait>::Item)
        );

        let array: Type = parse_quote!([u8; size_of::<_>()]);
        assert_eq!(
            substitute_infer_in_type(&array, &replacement),
            parse_quote!([u8; size_of::<String>()])
        );

        let path: Path = parse_quote!(Buffer<{ size_of::<_>() }>);
        assert_eq!(
            substitute_infer_in_path(&path, &replacement),
            parse_quote!(Buffer<{ size_of::<String>() }>)
        );
    }

    #[test]
    fn groups_bounds_when_macros_forward_the_placeholder_and_replacement() {
        let infer = Group::new(Delimiter::None, quote!(_));
        let bounds = Group::new(Delimiter::None, quote!(dyn Send + Sync));
        let output = substitute_infer_in_type(&parse_quote!(&#infer), &parse_quote!(#bounds));

        // Like rustc, the printed form drops the invisible delimiters.
        let reparsed: Type = syn::parse_str(&quote!(#output).to_string())
            .expect("bounds must remain inside the reference");
        assert_eq!(reparsed, parse_quote!(&(dyn Send + Sync)));
    }

    #[test]
    fn groups_bounds_in_references_and_pointers_when_quoted() {
        let replacement: Type = parse_quote!(dyn Iterator<Item = _> + Send);
        let path: Path = syn::parse_str("Root::<&'static _, *mut _, Box<_>,>").unwrap();
        let output = substitute_infer_in_path(&path, &replacement);
        let expected: Path = parse_quote!(
            Root::<
                &'static (dyn Iterator<Item = _> + Send),
                *mut (dyn Iterator<Item = _> + Send),
                Box<dyn Iterator<Item = _> + Send>,
            >
        );
        let reparsed: Path = syn::parse2(quote::quote!(#output)).expect("valid generic arguments");
        assert_eq!(reparsed, expected);
    }

    #[test]
    fn groups_bounds_when_macros_forward_the_placeholder_or_replacement() {
        let infer = Group::new(Delimiter::None, quote!(_));
        let bounds = Group::new(Delimiter::None, quote!(dyn Send + Sync));
        for (input, replacement) in [
            (parse_quote!(&#infer), parse_quote!(dyn Send + Sync)),
            (parse_quote!(&_), parse_quote!(#bounds)),
        ] {
            let output = substitute_infer_in_type(&input, &replacement);
            // Invisible groups do not disambiguate `+` in emitted Rust.
            assert_eq!(compact(output), "&(dynSend+Sync)");
        }
    }

    #[test]
    fn keeps_return_type_bounds_inside_the_callable() {
        let replacement: Type = parse_quote!(dyn Display + Sync);
        let input: Type = parse_quote!((fn() -> _, dyn Fn() -> _ + Send));
        let output = substitute_infer_in_type(&input, &replacement);
        let reparsed: Type = syn::parse2(quote::quote!(#output)).expect("valid return types");
        assert_eq!(
            reparsed,
            parse_quote!((
                fn() -> (dyn Display + Sync),
                dyn Fn() -> (dyn Display + Sync) + Send
            ))
        );
    }

    #[test]
    fn keeps_bounds_inside_casts_and_impl_trait_references() {
        let expr: Expr = parse_quote!(value as _);
        let output = substitute_infer_in_expr(&expr, &parse_quote!(dyn Display + Send));
        let reparsed: Expr = syn::parse2(quote::quote!(#output)).expect("valid cast syntax");
        assert_eq!(reparsed, parse_quote!(value as (dyn Display + Send)));

        let reference =
            substitute_infer_in_type(&parse_quote!(&_), &parse_quote!(impl Display + Send));
        assert_eq!(reference, parse_quote!(&(impl Display + Send)));
    }

    #[test]
    fn substitution_leaves_macro_tokens_opaque() {
        let input: Type = parse_quote!(SomeMacro!(_));
        let replacement: Type = parse_quote!(String);
        assert_eq!(substitute_infer_in_type(&input, &replacement), input);
    }

    #[test]
    fn substitution_preserves_input_and_infer_inside_replacement() {
        let input: Type = parse_quote!(Result<Vec<_>, [_; 2]>);
        let replacement: Type = parse_quote!(Option<_>);

        let output = substitute_infer_in_type(&input, &replacement);

        assert_eq!(compact(output), "Result<Vec<Option<_>>,[Option<_>;2]>");
        assert_eq!(compact(input), "Result<Vec<_>,[_;2]>");
        assert_eq!(compact(replacement), "Option<_>");
    }
}
