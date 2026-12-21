use crate::Reader;

#[derive(Debug, PartialEq)]
pub enum ElementAttributeToken<'a> {
    String(&'a str),
    Equal,
}

const DOUBLEQUOTE: u8 = b'"';
const SINGLEQUOTE: u8 = b'\'';
const EQUAL: u8 = b'=';
const BACKSLASH: u8 = b'\\';
const END_OF_ELEMENT: u8 = b'>';

/// HTML whitespace: space, tab, line feed, form feed (U+000C), carriage return.
const WHITESPACE: [u8; 5] = [b' ', b'\t', b'\n', 0x0C, b'\r'];

/// Characters that terminate an unquoted attribute name/value token: HTML
/// whitespace, quotes, `=`, and the end-of-tag `>`.
const WORD_BOUNDARIES: [u8; 9] = [
    b' ',
    b'\t',
    b'\n',
    0x0C,
    b'\r',
    DOUBLEQUOTE,
    SINGLEQUOTE,
    EQUAL,
    END_OF_ELEMENT,
];

impl<'a> ElementAttributeToken<'a> {
    /// Read a quoted value immediately after its key. The caller falls
    /// back to individual tokens for whitespace, unquoted values and EOF.
    #[inline]
    pub(crate) fn quoted_assignment(reader: &mut Reader<'a>) -> Option<&'a str> {
        let [EQUAL, quote @ (DOUBLEQUOTE | SINGLEQUOTE), ..] =
            reader.source()[reader.get_position()..]
        else {
            return None;
        };
        reader.advance_to(reader.get_position() + 2);
        Some(Self::quoted(reader, quote))
    }

    /// The opening quote has already been consumed.
    #[inline]
    fn quoted(reader: &mut Reader<'a>, quote: u8) -> &'a str {
        let start = reader.get_position();
        reader.next_until_unescaped(quote, BACKSLASH);
        let value = reader.slice(start..reader.get_position());
        reader.skip();
        value
    }

    /// Read the next attribute token.
    ///
    /// `in_value` must be `true` when the caller is expecting an unquoted
    /// attribute *value* (i.e. the previous token was `=`). In HTML a `/` is
    /// only the self-closing marker in tag/attribute-*name* position; inside an
    /// unquoted value every `/` is a literal character (e.g. `data=/foo/`), so
    /// the trailing-solidus handling below is skipped when `in_value` is set.
    ///
    /// # Safety
    ///
    /// `reader` must be at a character boundary. It is again on return: every
    /// token ends at an ASCII byte or the end of the source.
    pub unsafe fn next(reader: &mut Reader<'a>, in_value: bool) -> Option<Self> {
        reader.next_while_list(&WHITESPACE);
        // In name position a `/` separates attributes like whitespace does:
        // `<div/id=x>` has the attribute `id`. Before `>` it ends the tag.
        while !in_value && reader.peek() == Some(b'/') {
            reader.skip();
            reader.next_while_list(&WHITESPACE);
        }

        let start_pos = reader.get_position();

        match reader.next()? {
            quote @ (DOUBLEQUOTE | SINGLEQUOTE) => Some(Self::String(Self::quoted(reader, quote))),
            EQUAL => Some(Self::Equal),
            END_OF_ELEMENT => None,
            _ => {
                reader.next_until_list(&WORD_BOUNDARIES);
                // SAFETY: the word starts at the boundary the caller
                // guarantees (or after ASCII whitespace or `/`) and ends at an
                // ASCII boundary byte or the end of the source.
                let word = unsafe { reader.slice_unchecked(start_pos..reader.get_position()) };

                // A trailing solidus immediately before `>` is the HTML
                // self-closing marker (`<hr/>`, `<input disabled/>`), but only
                // in name position. It must not glue to the tag name nor leak
                // as an attribute. A `/` in value position (`data=/foo/`) or
                // anywhere else is left untouched.
                if !in_value
                    && reader.peek() == Some(END_OF_ELEMENT)
                    && let Some(stripped) = word.strip_suffix('/')
                {
                    if stripped.is_empty() {
                        // Bare `/>`; consume the `>` and end the tag.
                        reader.skip();
                        return None;
                    }
                    return Some(Self::String(stripped));
                }

                Some(Self::String(word))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_assignment_consumes_exactly_two_tokens_or_nothing() {
        for input in [r#"="λ\"x" next"#, "=''/>", "='a>b' c", "='unfinished"] {
            let mut fast = Reader::new(input);
            let mut tokens = Reader::new(input);
            let value = ElementAttributeToken::quoted_assignment(&mut fast).unwrap();
            // SAFETY: both reads start at character boundaries, at the start
            // of the string and immediately after the ASCII equals sign.
            unsafe {
                assert_eq!(
                    ElementAttributeToken::next(&mut tokens, false),
                    Some(ElementAttributeToken::Equal)
                );
                assert_eq!(
                    ElementAttributeToken::next(&mut tokens, true),
                    Some(ElementAttributeToken::String(value))
                );
            }
            assert_eq!(fast.get_position(), tokens.get_position());
        }
        for input in ["", "=", " =''", "= ''", "=unquoted", ">", " next"] {
            let mut reader = Reader::new(input);
            assert_eq!(ElementAttributeToken::quoted_assignment(&mut reader), None);
            assert_eq!(reader.get_position(), 0);
        }
    }

    #[test]
    fn basic_attribute_iterator() {
        let string: String = String::from("key=\"value\"");

        let mut reader = Reader::new(&string);

        let mut next_iter = unsafe { ElementAttributeToken::next(&mut reader, false) };
        assert!(next_iter.is_some());

        let mut next_value = next_iter.unwrap();

        assert_eq!(next_value, ElementAttributeToken::String("key"));

        next_iter = unsafe { ElementAttributeToken::next(&mut reader, false) };
        assert!(next_iter.is_some());

        next_value = next_iter.unwrap();
        assert_eq!(next_value, ElementAttributeToken::Equal);

        next_iter = unsafe { ElementAttributeToken::next(&mut reader, true) };
        assert!(next_iter.is_some());

        next_value = next_iter.unwrap();
        assert_eq!(next_value, ElementAttributeToken::String("value"));
    }

    // TOKENIZER / FSM attribute robustness tests
    // TODO: key="value's" <-- `'` should be part of the string
    // TODO: k'ey="value" <-- `'` should be part of the string
    // TODO: key="v"alue" <-- parsed as `key="v"` and `alue"` which is equal to true.
}
