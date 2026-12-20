//! Procedural macros for [scah](https://docs.rs/scah).
//!
//! The only macro is [`query!`], re-exported as `scah::query!`; see its
//! documentation there.
//!
//! This crate is an implementation detail of scah and has no stability
//! guarantees of its own; use scah instead.

use std::ops::Range;

use proc_macro::TokenStream;
use proc_macro2::Span;
use quote::quote;
use scah_query_ir::{
    AnPlusB, AttributeCaseSensitivity, AttributeSelectionKind, Combinator, ElementPredicate,
    LocalLogicalPredicate, Query, QueryBuilder, QueryFactory, QuerySection, QuerySectionId, Save,
    SelectionKind, StructuralPredicate, Transition, TransitionId,
};
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::{Expr, LitStr, Result, Token, braced, parenthesized};

// Documented on its re-export, `scah::query!`, where the examples can run.
#[proc_macro]
pub fn query(input: TokenStream) -> TokenStream {
    let root = syn::parse_macro_input!(input as QueryNode);
    match build_query(&root) {
        Ok(query) => emit_static_query(&query).into(),
        Err(error) => error.to_compile_error().into(),
    }
}

#[derive(Clone)]
struct QueryNode {
    kind: SelectionKind,
    selector: LitStr,
    save: Save,
    children: Vec<QueryNode>,
}

impl Parse for QueryNode {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let kind = parse_kind(input)?;
        let content;
        parenthesized!(content in input);
        let selector = parse_selector_literal(&content)?;
        content.parse::<Token![,]>()?;
        let save_expr: Expr = content.parse()?;
        let save = parse_save_expr(&save_expr)?;
        let children = if input.peek(Token![=>]) {
            input.parse::<Token![=>]>()?;
            let children_content;
            braced!(children_content in input);
            Punctuated::<QueryNode, Token![,]>::parse_terminated(&children_content)?
                .into_iter()
                .collect()
        } else {
            Vec::new()
        };

        Ok(Self {
            kind,
            selector,
            save,
            children,
        })
    }
}

fn parse_selector_literal(input: ParseStream<'_>) -> Result<LitStr> {
    if input.peek(LitStr) {
        return input.parse();
    }

    let expr: Expr = input.parse()?;
    Err(syn::Error::new_spanned(
        expr,
        "query! selector must be a string literal, for example `\"a[href]\"`; constants like `QUERY` are not resolved by this macro, so use `Query::all(QUERY, ...)` for shared selector constants",
    ))
}

fn parse_kind(input: ParseStream<'_>) -> Result<SelectionKind> {
    let ident: syn::Ident = input.parse()?;
    match ident.to_string().as_str() {
        "all" => Ok(SelectionKind::All),
        "first" => Ok(SelectionKind::First),
        _ => Err(syn::Error::new(ident.span(), "expected `all` or `first`")),
    }
}

fn parse_save_expr(expr: &Expr) -> Result<Save> {
    if let Expr::MethodCall(call) = expr {
        if call.method == "without_attributes" && call.args.is_empty() {
            return Ok(parse_save_expr(&call.receiver)?.without_attributes());
        }
        return Err(syn::Error::new_spanned(
            expr,
            "unsupported Save modifier in query!",
        ));
    }

    let Expr::Call(call) = expr else {
        return Err(syn::Error::new_spanned(
            expr,
            "expected a supported Save constructor",
        ));
    };
    if !call.args.is_empty() {
        return Err(syn::Error::new_spanned(
            &call.args,
            "save constructors in query! must not take arguments",
        ));
    }

    let Expr::Path(path) = call.func.as_ref() else {
        return Err(syn::Error::new_spanned(
            &call.func,
            "unsupported save expression in query!",
        ));
    };

    let segments: Vec<_> = path
        .path
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect();
    let constructor = match segments.as_slice() {
        [type_name, constructor] if type_name == "Save" => constructor.as_str(),
        _ => {
            return Err(syn::Error::new_spanned(
                expr,
                "unsupported save expression in query! (expected `Save::<constructor>()`)",
            ));
        }
    };
    match constructor {
        "all" => Ok(Save::all()),
        "none" => Ok(Save::none()),
        "only_inner_html" => Ok(Save::only_inner_html()),
        "name_only" => Ok(Save::name_only()),
        "only_raw_text" => Ok(Save::only_raw_text()),
        "only_text" => Ok(Save::only_text()),
        #[allow(deprecated)]
        "only_text_content" => Ok(Save::only_text_content()),
        _ => Err(syn::Error::new_spanned(
            expr,
            "unsupported save expression in query!",
        )),
    }
}

fn build_query(root: &QueryNode) -> Result<Query<'static>> {
    // `compile_node` already puts each error on the selector it came from.
    let builder = compile_node(root, Placement::Root)?;
    Ok(builder.build())
}

#[derive(Clone, Copy)]
enum Placement {
    Root,
    Nested,
}

fn compile_node(node: &QueryNode, placement: Placement) -> Result<QueryBuilder<'static>> {
    // The IR borrows its selector, and the macro only lives for one
    // expansion, so leaking the literal's text is cheaper than owning it.
    let selector: &'static str = Box::leak(node.selector.value().into_boxed_str());
    let mut builder = match (placement, node.kind) {
        (Placement::Root, SelectionKind::All) => Query::all(selector, node.save),
        (Placement::Root, SelectionKind::First) => Query::first(selector, node.save),
        (Placement::Nested, SelectionKind::All) => QueryFactory {}.all(selector, node.save),
        (Placement::Nested, SelectionKind::First) => QueryFactory {}.first(selector, node.save),
    }
    .map_err(|error| syn::Error::new(node.selector.span(), error.to_string()))?;

    let own_section = QuerySectionId(0);
    for child in &node.children {
        let child_builder = compile_node(child, Placement::Nested)?;
        builder
            .append(own_section, child_builder)
            .map_err(|error| syn::Error::new(child.selector.span(), error.to_string()))?;
    }

    Ok(builder)
}

fn emit_static_query(query: &Query<'_>) -> proc_macro2::TokenStream {
    let transitions = query.states.iter().map(transition_tokens);
    let sections = query.queries.iter().map(query_section_tokens);
    let alternatives = query
        .alternatives
        .iter()
        .map(|ranges| ranges_tokens(ranges));
    let transition_count = query.states.len();
    let section_count = query.queries.len();
    quote! {
        ::scah::StaticQuery::<#transition_count, #section_count>::new(
            [#(#transitions),*],
            [#(#sections),*],
            const { &[#(#alternatives),*] },
        )
    }
}

fn transition_tokens(transition: &Transition<'_>) -> proc_macro2::TokenStream {
    let guard = combinator_tokens(&transition.guard);
    let predicate = inline_predicate_tokens(transition.predicate());
    let name = option_str_tokens(transition.predicate().name);
    let metadata = transition.metadata();
    let needs_id = metadata.needs_id();
    let needs_class = metadata.needs_class();
    let local_name_only = metadata.local_name_only();
    let attribute_names = metadata.attribute_names();
    quote! {
        const {
            const __SCAH_ATTRIBUTE_NAMES: &[&'static str] = &[#(#attribute_names),*];
            ::scah::Transition::new_const(
                #guard,
                #predicate,
                ::scah::__private::PredicateMetadata::new_const(
                    #name,
                    #needs_id,
                    #needs_class,
                    #local_name_only,
                    ::scah::__private::AttributeNames::from_static(__SCAH_ATTRIBUTE_NAMES),
                ),
            )
        }
    }
}

fn ranges_tokens(ranges: &[Range<TransitionId>]) -> proc_macro2::TokenStream {
    let ranges = ranges.iter().map(|range| {
        let start = range.start.index();
        let end = range.end.index();
        quote! { ::std::ops::Range { start: ::scah::TransitionId(#start), end: ::scah::TransitionId(#end) } }
    });
    quote! { const { &[#(#ranges),*] } }
}

fn logical_tokens(logical: &scah_query_ir::LogicalPredicates<'_>) -> proc_macro2::TokenStream {
    let predicates = logical.as_slice().iter().map(|predicate| {
        let (variant, selectors) = match predicate {
            LocalLogicalPredicate::Not(selectors) => ("Not", selectors),
            LocalLogicalPredicate::Any(selectors) => ("Any", selectors),
        };
        let selector_tokens = selectors.as_slice().iter().map(inline_predicate_tokens);
        let variant_ident = syn::Ident::new(variant, Span::call_site());
        quote! {
            ::scah::LocalLogicalPredicate::#variant_ident(
                ::scah::LocalSelectorList::from_static(const { &[#(#selector_tokens),*] })
            )
        }
    });
    quote! { ::scah::LogicalPredicates::from_static(const { &[#(#predicates),*] }) }
}

fn inline_predicate_tokens(predicate: &ElementPredicate<'_>) -> proc_macro2::TokenStream {
    let name = option_str_tokens(predicate.name);
    let id = option_str_tokens(predicate.id);
    let classes = predicate.classes.as_slice().iter();
    let attrs = predicate
        .attributes
        .as_slice()
        .iter()
        .map(attribute_selection_tokens);
    let logical = logical_tokens(&predicate.logical);
    let structural = structural_tokens(&predicate.structural);
    quote! {
        const {
            const __SCAH_CLASSES: &[&'static str] = &[#(#classes),*];
            const __SCAH_ATTRS: &[::scah::AttributeSelection<'static>] = &[#(#attrs),*];
            ::scah::ElementPredicate::new_const(
                #name,
                #id,
                ::scah::ClassSelections::from_static(__SCAH_CLASSES),
                ::scah::AttributeSelections::from_static(__SCAH_ATTRS),
                #logical,
                #structural,
            )
        }
    }
}

fn structural_tokens(structural: &scah_query_ir::StructuralPredicates) -> proc_macro2::TokenStream {
    let predicates = structural
        .as_slice()
        .iter()
        .map(|predicate| match predicate {
            StructuralPredicate::Root => quote! { ::scah::StructuralPredicate::Root },
            StructuralPredicate::Scope => quote! { ::scah::StructuralPredicate::Scope },
            StructuralPredicate::FirstChild => quote! { ::scah::StructuralPredicate::FirstChild },
            StructuralPredicate::FirstOfType => quote! { ::scah::StructuralPredicate::FirstOfType },
            StructuralPredicate::NthChild(formula) => {
                let formula = an_plus_b_tokens(formula);
                quote! { ::scah::StructuralPredicate::NthChild(#formula) }
            }
            StructuralPredicate::NthOfType(formula) => {
                let formula = an_plus_b_tokens(formula);
                quote! { ::scah::StructuralPredicate::NthOfType(#formula) }
            }
            StructuralPredicate::NthChildOf(formula, filter) => {
                let formula = an_plus_b_tokens(formula);
                let filter = filter
                    .as_slice()
                    .iter()
                    .map(inline_predicate_tokens)
                    .collect::<Vec<_>>();
                quote! {
                    ::scah::StructuralPredicate::NthChildOf(
                        #formula,
                        ::scah::LocalSelectorList::from_static(const { &[#(#filter),*] }),
                    )
                }
            }
        });
    quote! { ::scah::StructuralPredicates::from_static(const { &[#(#predicates),*] }) }
}

fn an_plus_b_tokens(formula: &AnPlusB) -> proc_macro2::TokenStream {
    let a = formula.a;
    let b = formula.b;
    quote! { ::scah::AnPlusB { a: #a, b: #b } }
}

fn attribute_selection_tokens(
    attribute: &scah_query_ir::AttributeSelection<'_>,
) -> proc_macro2::TokenStream {
    let name = attribute.name;
    let value = option_str_tokens(attribute.value);
    let kind = attribute_selection_kind_tokens(&attribute.kind);
    let case_sensitivity = match attribute.case_sensitivity {
        AttributeCaseSensitivity::Default => quote! { ::scah::AttributeCaseSensitivity::Default },
        AttributeCaseSensitivity::AsciiInsensitive => {
            quote! { ::scah::AttributeCaseSensitivity::AsciiInsensitive }
        }
        AttributeCaseSensitivity::Sensitive => {
            quote! { ::scah::AttributeCaseSensitivity::Sensitive }
        }
    };
    quote! {
        ::scah::AttributeSelection::new_const(#name, #value, #kind, #case_sensitivity)
    }
}

fn query_section_tokens(section: &QuerySection<'_>) -> proc_macro2::TokenStream {
    let source = section.source;
    let save = save_tokens(section.save);
    let kind = selection_kind_tokens(section.kind);
    let start = section.range.start.index();
    let end = section.range.end.index();
    let parent = option_query_section_id_tokens(section.parent);
    let next_sibling = option_query_section_id_tokens(section.next_sibling);
    quote! {
        ::scah::QuerySection::new_const(
            #source,
            #save,
            #kind,
            ::scah::TransitionId(#start)..::scah::TransitionId(#end),
            #parent,
            #next_sibling,
        )
    }
}

fn save_tokens(save: Save) -> proc_macro2::TokenStream {
    let inner_html = save.inner_html;
    let raw_text = save.raw_text;
    let text = save.text;
    let attributes = save.attributes;
    quote! { ::scah::Save { inner_html: #inner_html, raw_text: #raw_text, text: #text, attributes: #attributes } }
}

fn selection_kind_tokens(kind: SelectionKind) -> proc_macro2::TokenStream {
    match kind {
        SelectionKind::All => quote! { ::scah::SelectionKind::All },
        SelectionKind::First => quote! { ::scah::SelectionKind::First },
    }
}

fn combinator_tokens(kind: &Combinator) -> proc_macro2::TokenStream {
    match kind {
        Combinator::Child => quote! { ::scah::Combinator::Child },
        Combinator::Descendant => quote! { ::scah::Combinator::Descendant },
        Combinator::NextSibling => quote! { ::scah::Combinator::NextSibling },
        Combinator::SubsequentSibling => quote! { ::scah::Combinator::SubsequentSibling },
        Combinator::Namespace => quote! { ::scah::Combinator::Namespace },
    }
}

fn attribute_selection_kind_tokens(kind: &AttributeSelectionKind) -> proc_macro2::TokenStream {
    match kind {
        AttributeSelectionKind::Exact => quote! { ::scah::AttributeSelectionKind::Exact },
        AttributeSelectionKind::Prefix => quote! { ::scah::AttributeSelectionKind::Prefix },
        AttributeSelectionKind::Suffix => quote! { ::scah::AttributeSelectionKind::Suffix },
        AttributeSelectionKind::Substring => quote! { ::scah::AttributeSelectionKind::Substring },
        AttributeSelectionKind::Presence => quote! { ::scah::AttributeSelectionKind::Presence },
        AttributeSelectionKind::WhitespaceSeparated => {
            quote! { ::scah::AttributeSelectionKind::WhitespaceSeparated }
        }
        AttributeSelectionKind::HyphenSeparated => {
            quote! { ::scah::AttributeSelectionKind::HyphenSeparated }
        }
    }
}

fn option_str_tokens(value: Option<&str>) -> proc_macro2::TokenStream {
    match value {
        Some(value) => quote! { Some(#value) },
        None => quote! { None },
    }
}

fn option_query_section_id_tokens(
    value: Option<scah_query_ir::QuerySectionId>,
) -> proc_macro2::TokenStream {
    match value {
        Some(value) => {
            let index = value.index();
            quote! { Some(::scah::QuerySectionId(#index)) }
        }
        None => quote! { None },
    }
}

#[cfg(test)]
mod tests {
    use super::{QueryNode, build_query, emit_static_query, parse_save_expr};
    use syn::Expr;

    #[test]
    fn rejects_selector_constants_with_actionable_error() {
        let error = match syn::parse_str::<QueryNode>("all(QUERY, Save::all())") {
            Ok(_) => panic!("selector constant should not parse"),
            Err(error) => error,
        };

        let message = error.to_string();
        assert!(message.contains("selector must be a string literal"));
        assert!(message.contains("constants like `QUERY` are not resolved by this macro"));
        assert!(message.contains("Query::all(QUERY, ...)"));
    }

    #[test]
    fn accepts_name_only_save_constructor() {
        let expression = syn::parse_str::<Expr>("Save::name_only()").unwrap();
        assert_eq!(
            parse_save_expr(&expression).unwrap(),
            scah_query_ir::Save::name_only()
        );
    }

    #[test]
    #[allow(deprecated)]
    fn accepts_legacy_text_content_save_constructor() {
        let expression = syn::parse_str::<Expr>("Save::only_text_content()").unwrap();
        assert_eq!(
            parse_save_expr(&expression).unwrap(),
            scah_query_ir::Save::only_text()
        );
    }

    #[test]
    fn accepts_without_attributes_save_modifier() {
        let expression = syn::parse_str::<Expr>("Save::only_text().without_attributes()").unwrap();
        assert_eq!(
            parse_save_expr(&expression).unwrap(),
            scah_query_ir::Save::only_text().without_attributes()
        );
    }

    #[test]
    fn save_paths_other_than_save_constructor_name_the_expected_form() {
        for source in [
            "all()",
            "Other::all()",
            "scah::Save::all()",
            "a::b::Save::none()",
        ] {
            let expression = syn::parse_str::<Expr>(source).unwrap();
            let message = parse_save_expr(&expression).unwrap_err().to_string();
            assert!(
                message.contains("expected `Save::<constructor>()`"),
                "{source}: {message}"
            );
            assert!(
                !message.contains("too many segments"),
                "{source}: {message}"
            );
        }
    }

    #[test]
    fn emits_static_query_tokens_for_nested_query() {
        let node = syn::parse_str::<QueryNode>(
            r#"all("main#app.page[data-role=content i]:not(.hidden):nth-child(2n+1 of .item)", Save::only_text()) => {
                first(":scope > a[href^=\"https\"], span", Save::name_only()),
            }"#,
        )
        .unwrap();
        let query = build_query(&node).unwrap();
        let tokens = emit_static_query(&query).to_string();

        assert!(tokens.contains("StaticQuery"));
        assert!(tokens.contains("QuerySection :: new_const"));
        assert!(tokens.contains("PredicateMetadata :: new_const"));
        assert!(tokens.contains("LocalLogicalPredicate :: Not"));
        assert!(tokens.contains("StructuralPredicate :: NthChildOf"));
        assert!(tokens.contains("AttributeCaseSensitivity :: AsciiInsensitive"));
    }

    fn nested_is_query(depth: usize) -> QueryNode {
        let selector = format!("{}div{}", ":is(".repeat(depth), ")".repeat(depth));
        syn::parse_str::<QueryNode>(&format!("all({selector:?}, Save::none())")).unwrap()
    }

    #[test]
    fn macro_construction_enforces_the_selector_nesting_budget() {
        let nesting_error = "selector nesting exceeds the maximum depth";
        let at_limit = nested_is_query(scah_query_ir::MAX_SELECTOR_NESTING_DEPTH);
        if let Err(error) = build_query(&at_limit) {
            assert!(!error.to_string().contains(nesting_error), "{error}");
        }

        for depth in [scah_query_ir::MAX_SELECTOR_NESTING_DEPTH + 1, 10_000] {
            let error = build_query(&nested_is_query(depth)).unwrap_err();
            assert!(
                error.to_string().contains(nesting_error),
                "depth {depth}: {error}"
            );
        }
    }

    fn query_node(selector: &str) -> QueryNode {
        syn::parse_str::<QueryNode>(&format!("all({selector:?}, Save::none())")).unwrap()
    }

    #[test]
    fn macro_rejects_syntax_the_parser_does_not_model_in_forgiving_lists() {
        for inner in [
            r":\6e ot(.missing)",
            ".foo/**/.bar",
            r"[data-x=a\,b]",
            r"[data-x=a\)b]",
            r"[data-x=a\]b]",
        ] {
            for selector in [
                format!("div{inner}"),
                format!("div:is({inner})"),
                format!("div:where({inner})"),
                format!("div:not(:is({inner}))"),
                format!("div:not(:where({inner}))"),
            ] {
                assert!(
                    build_query(&query_node(&selector)).is_err(),
                    "{selector} should be rejected"
                );
            }
        }

        for selector in [
            r#"div:is([data-x="a,b"])"#,
            r#"div:not(:where([data-x="a,b"]))"#,
            "div:is(.a, !!!)",
            "div:not(:where(.a, !!!))",
        ] {
            build_query(&query_node(selector))
                .unwrap_or_else(|error| panic!("{selector}: {error}"));
        }
    }

    fn nested_query_node(selector: &str) -> QueryNode {
        syn::parse_str::<QueryNode>(&format!(
            "all(\"h1\", Save::none()) => {{ all({selector:?}, Save::none()) }}"
        ))
        .unwrap()
    }

    #[test]
    fn macro_rejects_nested_sibling_combinators_on_the_scope() {
        for selector in [":scope + p", ":scope ~ p", "+ p", "~ p", ":scope + p, h2"] {
            let error = build_query(&nested_query_node(selector)).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("nested queries only match inside their parent match"),
                "{selector}: {error}"
            );
        }

        for selector in [":scope > h2 + p", "> h2 ~ p", ":scope h2 ~ p", "h2 + p"] {
            build_query(&nested_query_node(selector))
                .unwrap_or_else(|error| panic!("{selector}: {error}"));
        }
    }

    #[test]
    fn macro_rejects_namespaces_inside_functional_pseudo_class_arguments() {
        for inner in [
            ":nth-child(1 of|div)",
            ":nth-child(1 of *|div)",
            ":nth-last-child(1 of|div)",
            ":is(ns|div)",
            ":not(*|div)",
        ] {
            for selector in [
                format!("div:is({inner})"),
                format!("div:where({inner})"),
                format!("div:not(:is({inner}))"),
                format!("div:not(:where({inner}))"),
                format!("div:not(:is({inner}, .x))"),
            ] {
                assert!(
                    build_query(&query_node(&selector)).is_err(),
                    "{selector} should be rejected"
                );
            }
        }

        for selector in [
            "div[lang|=en]",
            "div:is([lang|=en])",
            "div:not(:where([lang|=en]))",
            r#"div[data-x="a|b"]"#,
            r#"div:is([data-x="a|b"])"#,
            r#"div:not(:is([data-x="a|b"]))"#,
        ] {
            build_query(&query_node(selector))
                .unwrap_or_else(|error| panic!("{selector}: {error}"));
        }
    }
}
