#[inline]
pub(crate) fn is_css_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

#[inline]
pub(crate) fn is_css_whitespace_char(character: char) -> bool {
    character.is_ascii() && is_css_whitespace(character as u8)
}

/// A piece of selector source with its byte offset in the text it was cut
/// from, so errors found in the piece can be positioned in that text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Located<'a> {
    pub offset: usize,
    pub text: &'a str,
}

/// Trims CSS whitespace from both ends of `source`.
pub(crate) fn trim_css_whitespace(source: &str) -> Located<'_> {
    let offset = source.len() - source.trim_start_matches(is_css_whitespace_char).len();
    Located {
        offset,
        text: source[offset..].trim_end_matches(is_css_whitespace_char),
    }
}

mod builder;
mod eq;
mod lexer;
mod scan;
mod string_search;

pub use builder::{
    AnPlusB, AttributeSelection, AttributeSelections, ClassSelections, ElementPredicate, IElement,
    LocalLogicalPredicate, LocalSelectorList, LogicalPredicates, MAX_SELECTOR_NESTING_DEPTH,
    StructuralMatchContext, StructuralPredicate, StructuralPredicates,
};
pub use lexer::Combinator;
pub(super) use lexer::{CompoundPosition, next_step};
pub(crate) use scan::{require_modeled_syntax, split_selector_list};
pub use string_search::{AttributeCaseSensitivity, AttributeSelectionKind};
