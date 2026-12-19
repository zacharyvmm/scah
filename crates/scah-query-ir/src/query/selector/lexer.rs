use super::builder::ElementPredicate;
use super::is_css_whitespace;
use crate::query::compiler::SelectorParseError;
use scah_html::Reader;

#[derive(Debug, PartialEq, Clone)]
pub enum Combinator {
    Child,       // `>`
    Descendant,  // ` `
    NextSibling, // `+`
    /// Later element siblings under the same parent (same document depth).
    SubsequentSibling, // `~`
    Namespace,   // `|`
}

impl Combinator {
    fn next(reader: &mut Reader<'_>) -> Option<Self> {
        match reader.peek()? {
            b'>' => {
                reader.skip();
                Some(Self::Child)
            }
            b'+' => {
                reader.skip();
                Some(Self::NextSibling)
            }
            b'~' => {
                reader.skip();
                Some(Self::SubsequentSibling)
            }
            b'|' => {
                reader.skip();
                Some(Self::Namespace)
            }
            byte if is_css_whitespace(byte) => {
                reader.skip();
                Some(Self::Descendant)
            }
            _ => None,
        }
    }
}

impl<'a> Combinator {
    pub fn try_from(reader: &mut Reader<'a>) -> Option<Self> {
        let mut combinator: Option<Self> = None;
        while let Some(next_combinator) = Combinator::next(reader) {
            match combinator {
                Option::None => combinator = Some(next_combinator),
                Some(c) if c == Self::Descendant && next_combinator != Self::Descendant => {
                    combinator = Some(next_combinator);
                }
                _ => (),
            }
        }

        combinator
    }
}

/// Where a compound selector sits in its complex selector. A sibling
/// combinator needs a compound before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompoundPosition {
    First,
    Later,
}

/// One compound selector and the combinator that leads to it.
#[derive(Debug, PartialEq)]
pub(crate) struct Step<'query> {
    pub combinator: Combinator,
    pub predicate: ElementPredicate<'query>,
}

/// Reads the next step of a complex selector, or `None` at the end of the
/// source.
pub(crate) fn next_step<'query>(
    reader: &mut Reader<'query>,
    position: CompoundPosition,
) -> Result<Option<Step<'query>>, SelectorParseError> {
    let Some(combinator) = parse_combinator(reader, position)? else {
        return Ok(None);
    };

    let predicate = ElementPredicate::try_from(reader)?;
    Ok(Some(Step {
        combinator,
        predicate,
    }))
}

fn skip_css_whitespace(reader: &mut Reader<'_>) {
    while let Some(token) = reader.peek() {
        if !is_css_whitespace(token) {
            break;
        }
        reader.skip();
    }
}

fn parse_combinator(
    reader: &mut Reader<'_>,
    position: CompoundPosition,
) -> Result<Option<Combinator>, SelectorParseError> {
    skip_css_whitespace(reader);

    let is_first = position == CompoundPosition::First;
    match reader.peek() {
        None => Ok(None),
        Some(b'>') => {
            reader.skip();
            skip_css_whitespace(reader);
            Ok(Some(Combinator::Child))
        }
        Some(b'+') => {
            if is_first {
                return Err(SelectorParseError::new(
                    "combinator '+' requires a preceding selector",
                    reader.get_position(),
                ));
            }
            reader.skip();
            skip_css_whitespace(reader);
            Ok(Some(Combinator::NextSibling))
        }
        Some(b'~') => {
            if is_first {
                return Err(SelectorParseError::new(
                    "combinator '~' requires a preceding selector",
                    reader.get_position(),
                ));
            }
            reader.skip();
            skip_css_whitespace(reader);
            Ok(Some(Combinator::SubsequentSibling))
        }
        Some(b'|') => Err(SelectorParseError::new(
            "unsupported combinator '|'",
            reader.get_position(),
        )),
        Some(_) => Ok(Some(Combinator::Descendant)),
    }
}

#[cfg(test)]
mod tests {
    use super::CompoundPosition::{First, Later};
    use super::*;
    use crate::{AttributeSelections, ClassSelections};

    fn expect_step<'query>(
        reader: &mut Reader<'query>,
        position: CompoundPosition,
    ) -> (Combinator, ElementPredicate<'query>) {
        let step = next_step(reader, position).unwrap().unwrap();
        (step.combinator, step.predicate)
    }

    #[test]
    fn test_whitespace_only_returns_none() {
        let mut reader = Reader::new("   \n\t  ");
        assert_eq!(next_step(&mut reader, First).unwrap(), None);
    }

    #[test]
    fn test_leading_whitespace_uses_descendant_combinator() {
        let mut reader = Reader::new("   article#main.hero");
        let (combinator, element) = expect_step(&mut reader, First);

        assert_eq!(combinator, Combinator::Descendant);
        assert_eq!(
            element,
            ElementPredicate {
                name: Some("article"),
                id: Some("main"),
                classes: ClassSelections::from_static(&["hero"]),
                attributes: AttributeSelections::from_static(&[]),
                logical: crate::LogicalPredicates::from_static(&[]),
                structural: crate::StructuralPredicates::from_static(&[]),
            }
        );
    }

    #[test]
    fn test_basic_element_selection_with_combinator() {
        let mut reader = Reader::new("element#id.class > other#other_id.other_class");
        let (first_combinator, first_element) = expect_step(&mut reader, First);
        let (second_combinator, second_element) = expect_step(&mut reader, Later);

        assert_eq!(first_combinator, Combinator::Descendant);

        assert_eq!(
            first_element,
            ElementPredicate {
                name: Some("element"),
                id: Some("id"),
                classes: ClassSelections::from_static(&["class"]),
                attributes: AttributeSelections::from_static(&[]),
                logical: crate::LogicalPredicates::from_static(&[]),
                structural: crate::StructuralPredicates::from_static(&[]),
            }
        );

        assert_eq!(second_combinator, Combinator::Child);

        assert_eq!(
            second_element,
            ElementPredicate {
                name: Some("other"),
                id: Some("other_id"),
                classes: ClassSelections::from_static(&["other_class"]),
                attributes: AttributeSelections::from_static(&[]),
                logical: crate::LogicalPredicates::from_static(&[]),
                structural: crate::StructuralPredicates::from_static(&[]),
            }
        );
    }

    #[test]
    fn test_leading_subsequent_sibling_requires_selector() {
        let mut reader = Reader::new("~ element#id.class > other#other_id.other_class");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(
            error.message(),
            "combinator '~' requires a preceding selector"
        );
    }

    #[test]
    fn test_child_combinator_after_seen_selector() {
        let mut reader = Reader::new("> span.highlight");
        let (combinator, element) = expect_step(&mut reader, First);

        assert_eq!(combinator, Combinator::Child);
        assert_eq!(
            element,
            ElementPredicate {
                name: Some("span"),
                id: None,
                classes: ClassSelections::from_static(&["highlight"]),
                attributes: AttributeSelections::from_static(&[]),
                logical: crate::LogicalPredicates::from_static(&[]),
                structural: crate::StructuralPredicates::from_static(&[]),
            }
        );
    }

    #[test]
    fn test_missing_selector_after_child_combinator() {
        let mut reader = Reader::new(">   ");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "missing selector element");
    }

    #[test]
    fn test_leading_adjacent_sibling_requires_selector() {
        let mut reader = Reader::new("+ a");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(
            error.message(),
            "combinator '+' requires a preceding selector"
        );
    }

    #[test]
    fn test_unsupported_namespace_combinator_after_selector() {
        let mut reader = Reader::new("| a");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "unsupported combinator '|'");
    }

    // ── Sibling combinators ─────────────────────────────────────

    fn assert_sibling_pair(selector: &str, expected: Combinator) {
        let mut reader = Reader::new(selector);
        let (first_guard, first) = expect_step(&mut reader, First);
        let (second_guard, second) = expect_step(&mut reader, Later);

        assert_eq!(first_guard, Combinator::Descendant);
        assert_eq!(first.name, Some("h1"));
        assert_eq!(second_guard, expected);
        assert_eq!(second.name, Some("p"));
        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    #[test]
    fn adjacent_sibling_with_spaces_decomposes() {
        assert_sibling_pair("h1 + p", Combinator::NextSibling);
    }

    #[test]
    fn adjacent_sibling_without_spaces_decomposes() {
        assert_sibling_pair("h1+p", Combinator::NextSibling);
    }

    #[test]
    fn adjacent_sibling_with_extra_spaces_decomposes() {
        assert_sibling_pair("h1   +   p", Combinator::NextSibling);
    }

    #[test]
    fn subsequent_sibling_with_spaces_decomposes() {
        assert_sibling_pair("h1 ~ p", Combinator::SubsequentSibling);
    }

    #[test]
    fn subsequent_sibling_without_spaces_decomposes() {
        assert_sibling_pair("h1~p", Combinator::SubsequentSibling);
    }

    #[test]
    fn subsequent_sibling_with_extra_spaces_decomposes() {
        assert_sibling_pair("h1   ~   p", Combinator::SubsequentSibling);
    }

    #[test]
    fn mixed_child_and_subsequent_sibling_decomposes() {
        let mut reader = Reader::new("main > div ~ p > span");
        let steps = [
            (Combinator::Descendant, "main"),
            (Combinator::Child, "div"),
            (Combinator::SubsequentSibling, "p"),
            (Combinator::Child, "span"),
        ];
        let mut position = First;
        for (expected_guard, expected_name) in steps {
            let (guard, element) = expect_step(&mut reader, position);
            assert_eq!(guard, expected_guard);
            assert_eq!(element.name, Some(expected_name));
            position = Later;
        }
        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    #[test]
    fn missing_selector_after_adjacent_sibling_is_rejected() {
        let mut reader = Reader::new("a +");
        let _ = expect_step(&mut reader, First);
        let error = next_step(&mut reader, Later).unwrap_err();
        assert_eq!(error.message(), "missing selector element");
    }

    #[test]
    fn missing_selector_after_subsequent_sibling_is_rejected() {
        let mut reader = Reader::new("a ~");
        let _ = expect_step(&mut reader, First);
        let error = next_step(&mut reader, Later).unwrap_err();
        assert_eq!(error.message(), "missing selector element");
    }

    #[test]
    fn adjacent_then_subsequent_combinator_sequence_is_rejected() {
        let mut reader = Reader::new("a + ~ b");
        let _ = expect_step(&mut reader, First);
        let error = next_step(&mut reader, Later).unwrap_err();
        assert_eq!(error.message(), "missing selector element");
    }

    #[test]
    fn subsequent_then_adjacent_combinator_sequence_is_rejected() {
        let mut reader = Reader::new("a ~ + b");
        let _ = expect_step(&mut reader, First);
        let error = next_step(&mut reader, Later).unwrap_err();
        assert_eq!(error.message(), "missing selector element");
    }

    #[test]
    fn test_illegal_character_bang() {
        let mut reader = Reader::new("!");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "illegal selector token");
    }

    #[test]
    fn test_illegal_character_at() {
        let mut reader = Reader::new("@");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "illegal selector token");
    }

    #[test]
    fn test_illegal_character_dollar() {
        let mut reader = Reader::new("$");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "illegal selector token");
    }

    #[test]
    fn test_illegal_character_percent() {
        let mut reader = Reader::new("%");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "illegal selector token");
    }

    #[test]
    fn test_illegal_character_caret() {
        let mut reader = Reader::new("^");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "illegal selector token");
    }

    #[test]
    fn test_illegal_character_ampersand() {
        let mut reader = Reader::new("&");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "illegal selector token");
    }

    #[test]
    fn test_illegal_character_open_paren() {
        let mut reader = Reader::new("(");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "illegal selector token");
    }

    #[test]
    fn test_illegal_character_close_paren() {
        let mut reader = Reader::new(")");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "illegal selector token");
    }

    #[test]
    fn test_illegal_character_question_mark() {
        let mut reader = Reader::new("?");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "illegal selector token");
    }

    #[test]
    fn test_illegal_character_backtick() {
        let mut reader = Reader::new("`");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "illegal selector token");
    }

    #[test]
    fn test_illegal_character_less_than() {
        let mut reader = Reader::new("<");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "illegal selector token");
    }

    #[test]
    fn test_illegal_character_colon() {
        let mut reader = Reader::new(":");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "illegal selector token");
    }

    #[test]
    fn test_illegal_character_semicolon() {
        let mut reader = Reader::new(";");
        let error = next_step(&mut reader, First).unwrap_err();

        assert_eq!(error.message(), "illegal selector token");
    }

    // ── Child combinator decomposition ──────────────────────────

    // Verify full decomposition: two elements, correct combinators,
    // and the reader is exhausted.

    #[test]
    fn child_combinator_without_spaces_decomposes() {
        let mut reader = Reader::new("main>section");
        let (first_guard, first) = expect_step(&mut reader, First);
        let (second_guard, second) = expect_step(&mut reader, Later);

        assert_eq!(first_guard, Combinator::Descendant);
        assert_eq!(first.name, Some("main"));

        assert_eq!(second_guard, Combinator::Child);
        assert_eq!(second.name, Some("section"));

        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    #[test]
    fn child_combinator_with_left_space_decomposes() {
        let mut reader = Reader::new("main >section");
        let (first_guard, first) = expect_step(&mut reader, First);
        let (second_guard, second) = expect_step(&mut reader, Later);

        assert_eq!(first_guard, Combinator::Descendant);
        assert_eq!(first.name, Some("main"));

        assert_eq!(second_guard, Combinator::Child);
        assert_eq!(second.name, Some("section"));

        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    #[test]
    fn child_combinator_with_right_space_decomposes() {
        let mut reader = Reader::new("main> section");
        let (first_guard, first) = expect_step(&mut reader, First);
        let (second_guard, second) = expect_step(&mut reader, Later);

        assert_eq!(first_guard, Combinator::Descendant);
        assert_eq!(first.name, Some("main"));

        assert_eq!(second_guard, Combinator::Child);
        assert_eq!(second.name, Some("section"));

        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    #[test]
    fn child_combinator_with_both_spaces_decomposes() {
        let mut reader = Reader::new("main > section");
        let (first_guard, first) = expect_step(&mut reader, First);
        let (second_guard, second) = expect_step(&mut reader, Later);

        assert_eq!(first_guard, Combinator::Descendant);
        assert_eq!(first.name, Some("main"));

        assert_eq!(second_guard, Combinator::Child);
        assert_eq!(second.name, Some("section"));

        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    // ── Descendant combinator whitespace ────────────────────────

    #[test]
    fn space_descendant_combinator_decomposes() {
        let mut reader = Reader::new("main section");
        let (first_guard, first) = expect_step(&mut reader, First);
        let (second_guard, second) = expect_step(&mut reader, Later);

        assert_eq!(first_guard, Combinator::Descendant);
        assert_eq!(first.name, Some("main"));

        assert_eq!(second_guard, Combinator::Descendant);
        assert_eq!(second.name, Some("section"));

        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    #[test]
    fn tab_descendant_combinator_decomposes() {
        let mut reader = Reader::new("main\tsection");
        let (first_guard, first) = expect_step(&mut reader, First);
        let (second_guard, second) = expect_step(&mut reader, Later);

        assert_eq!(first_guard, Combinator::Descendant);
        assert_eq!(first.name, Some("main"));

        assert_eq!(second_guard, Combinator::Descendant);
        assert_eq!(second.name, Some("section"));

        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    #[test]
    fn newline_descendant_combinator_decomposes() {
        let mut reader = Reader::new("main\nsection");
        let (first_guard, first) = expect_step(&mut reader, First);
        let (second_guard, second) = expect_step(&mut reader, Later);

        assert_eq!(first_guard, Combinator::Descendant);
        assert_eq!(first.name, Some("main"));

        assert_eq!(second_guard, Combinator::Descendant);
        assert_eq!(second.name, Some("section"));

        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    #[test]
    fn carriage_return_descendant_combinator_decomposes() {
        let mut reader = Reader::new("main\rsection");
        let (first_guard, first) = expect_step(&mut reader, First);
        let (second_guard, second) = expect_step(&mut reader, Later);

        assert_eq!(first_guard, Combinator::Descendant);
        assert_eq!(first.name, Some("main"));

        assert_eq!(second_guard, Combinator::Descendant);
        assert_eq!(second.name, Some("section"));

        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    #[test]
    fn form_feed_descendant_combinator_decomposes() {
        let mut reader = Reader::new("main\u{000C}section");
        let (first_guard, first) = expect_step(&mut reader, First);
        let (second_guard, second) = expect_step(&mut reader, Later);

        assert_eq!(first_guard, Combinator::Descendant);
        assert_eq!(first.name, Some("main"));

        assert_eq!(second_guard, Combinator::Descendant);
        assert_eq!(second.name, Some("section"));

        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    #[test]
    fn vertical_tab_is_not_css_whitespace() {
        // 0x0B is NOT CSS whitespace, so it should NOT silently behave as a
        // descendant combinator. The parser must reject it as an illegal token
        // rather than treating it as ordinary whitespace.
        let mut reader = Reader::new("main\u{000B}section");
        let error = next_step(&mut reader, First).unwrap_err();
        assert_eq!(error.message(), "illegal selector token");
    }

    // ── Trailing vertical tab: Fix 1 tests ───────────────────────

    // Case 1: vertical tab after valid CSS whitespace
    #[test]
    fn trailing_vertical_tab_after_css_whitespace_is_rejected() {
        let mut reader = Reader::new("main \u{000B}");
        let first = expect_step(&mut reader, First);
        assert_eq!(first.1.name, Some("main"));
        let error = next_step(&mut reader, Later).unwrap_err();
        assert_eq!(error.message(), "illegal selector token");
    }

    // Case 2: vertical tab alone
    #[test]
    fn vertical_tab_alone_is_rejected() {
        let mut reader = Reader::new("\u{000B}");
        let error = next_step(&mut reader, First).unwrap_err();
        assert_eq!(error.message(), "illegal selector token");
    }

    // Case 3: valid CSS whitespace followed by vertical tab
    #[test]
    fn tab_vertical_tab_not_treated_as_css_whitespace() {
        let mut reader = Reader::new("main\t\u{000B}");
        let first = expect_step(&mut reader, First);
        assert_eq!(first.1.name, Some("main"));
        let error = next_step(&mut reader, Later).unwrap_err();
        assert_eq!(error.message(), "illegal selector token");
    }

    #[test]
    fn newline_vertical_tab_not_treated_as_css_whitespace() {
        let mut reader = Reader::new("main\n\u{000B}");
        let first = expect_step(&mut reader, First);
        assert_eq!(first.1.name, Some("main"));
        let error = next_step(&mut reader, Later).unwrap_err();
        assert_eq!(error.message(), "illegal selector token");
    }

    #[test]
    fn form_feed_vertical_tab_not_treated_as_css_whitespace() {
        let mut reader = Reader::new("main\u{000C}\u{000B}");
        let first = expect_step(&mut reader, First);
        assert_eq!(first.1.name, Some("main"));
        let error = next_step(&mut reader, Later).unwrap_err();
        assert_eq!(error.message(), "illegal selector token");
    }

    // Case 4: legitimate trailing CSS whitespace terminates successfully
    #[test]
    fn space_trailing_whitespace_terminates() {
        let mut reader = Reader::new("main ");
        let _ = expect_step(&mut reader, First);
        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    #[test]
    fn tab_trailing_whitespace_terminates() {
        let mut reader = Reader::new("main\t");
        let _ = expect_step(&mut reader, First);
        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    #[test]
    fn newline_trailing_whitespace_terminates() {
        let mut reader = Reader::new("main\n");
        let _ = expect_step(&mut reader, First);
        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    #[test]
    fn carriage_return_trailing_whitespace_terminates() {
        let mut reader = Reader::new("main\r");
        let _ = expect_step(&mut reader, First);
        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    #[test]
    fn form_feed_trailing_whitespace_terminates() {
        let mut reader = Reader::new("main\u{000C}");
        let _ = expect_step(&mut reader, First);
        assert!(next_step(&mut reader, Later).unwrap().is_none());
    }

    // ── Combinator::try_from tests ────────────────────────────────

    #[test]
    fn combinator_try_from_space_is_descendant() {
        let mut reader = Reader::new(" ");
        assert_eq!(
            Combinator::try_from(&mut reader),
            Some(Combinator::Descendant)
        );
    }

    #[test]
    fn combinator_try_from_tab_is_descendant() {
        let mut reader = Reader::new("\t");
        assert_eq!(
            Combinator::try_from(&mut reader),
            Some(Combinator::Descendant)
        );
    }

    #[test]
    fn combinator_try_from_newline_is_descendant() {
        let mut reader = Reader::new("\n");
        assert_eq!(
            Combinator::try_from(&mut reader),
            Some(Combinator::Descendant)
        );
    }

    #[test]
    fn combinator_try_from_cr_is_descendant() {
        let mut reader = Reader::new("\r");
        assert_eq!(
            Combinator::try_from(&mut reader),
            Some(Combinator::Descendant)
        );
    }

    #[test]
    fn combinator_try_from_form_feed_is_descendant() {
        let mut reader = Reader::new("\u{000C}");
        assert_eq!(
            Combinator::try_from(&mut reader),
            Some(Combinator::Descendant)
        );
    }

    #[test]
    fn combinator_try_from_whitespace_then_child_is_child() {
        let mut reader = Reader::new(" \t > ");
        assert_eq!(Combinator::try_from(&mut reader), Some(Combinator::Child));
    }

    #[test]
    fn combinator_try_from_plus_is_next_sibling() {
        let mut reader = Reader::new("+");
        assert_eq!(
            Combinator::try_from(&mut reader),
            Some(Combinator::NextSibling)
        );
    }

    #[test]
    fn combinator_try_from_tilde_is_subsequent_sibling() {
        let mut reader = Reader::new("~");
        assert_eq!(
            Combinator::try_from(&mut reader),
            Some(Combinator::SubsequentSibling)
        );
    }

    #[test]
    fn combinator_try_from_pipe_is_namespace() {
        let mut reader = Reader::new("|");
        assert_eq!(
            Combinator::try_from(&mut reader),
            Some(Combinator::Namespace)
        );
    }

    #[test]
    fn combinator_try_from_vertical_tab_is_none() {
        let mut reader = Reader::new("\u{000B}");
        assert_eq!(Combinator::try_from(&mut reader), None);
    }

    #[test]
    fn combinator_try_from_unknown_byte_is_none_and_unconsumed() {
        let mut reader = Reader::new("x");
        assert_eq!(Combinator::try_from(&mut reader), None);
        assert_eq!(reader.peek(), Some(b'x'));
    }
}
