use std::ops::Range;

/// Append-only shared text storage for one representation (`raw_text` or `text`).
///
/// Once an element range has been finalized, previously emitted bytes must not
/// be removed, shifted, or rewritten. Separator canonicalization must therefore
/// occur in pending parser state before bytes are appended.
///
/// The tape is always valid UTF-8, so reading a range back only checks that
/// its ends fall on character boundaries.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TextTape {
    content: String,
}

impl TextTape {
    pub fn new() -> Self {
        Self {
            content: String::new(),
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.content.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.content.is_empty()
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.content.capacity()
    }

    /// # Panics
    ///
    /// If `range` is out of bounds or does not fall on character boundaries.
    #[inline]
    pub fn slice(&self, range: Range<usize>) -> &str {
        &self.content[range]
    }

    /// Empty the tape, keeping its allocation.
    pub fn clear(&mut self) {
        self.content.clear();
    }

    /// Make room for `additional` more bytes.
    pub fn reserve(&mut self, additional: usize) {
        self.content.reserve(additional);
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        self.content.as_bytes()
    }

    /// Append bytes cut from UTF-8 text without re-validating them.
    ///
    /// # Safety
    ///
    /// `bytes` must be valid UTF-8: cut from a `str` at character boundaries.
    #[inline]
    pub unsafe fn push_bytes(&mut self, bytes: &[u8]) {
        // SAFETY: the caller guarantees `bytes` is valid UTF-8, so the
        // content stays valid UTF-8.
        unsafe { self.content.as_mut_vec() }.extend_from_slice(bytes);
    }

    /// Append an ASCII byte, such as a separator.
    ///
    /// # Panics
    ///
    /// If `byte` is not ASCII. Callers pass constants, so the check folds away.
    #[inline]
    pub fn push_byte(&mut self, byte: u8) {
        assert!(byte.is_ascii(), "the text tape only takes ASCII bytes");
        self.content.push(byte as char);
    }

    #[inline]
    pub fn push_str(&mut self, text: &str) {
        self.content.push_str(text);
    }

    /// Append `value`, an attribute value as written in the HTML, decoded:
    /// character references, CR and CRLF become LF, and NUL becomes U+FFFD.
    #[inline]
    pub fn push_decoded_attribute(&mut self, value: &str) {
        // SAFETY: the decoder appends whole UTF-8 sequences, so the content
        // stays valid UTF-8.
        scah_html::entities::decode_attribute_value_into(value, unsafe {
            self.content.as_mut_vec()
        });
    }

    #[inline]
    pub fn last_byte(&self) -> Option<u8> {
        self.content.as_bytes().last().copied()
    }
}

/// Result-only storage for both text extraction modes.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TextStore {
    pub raw_text: TextTape,
    pub text: TextTape,
}

impl TextStore {
    pub(crate) fn clear(&mut self) {
        self.raw_text.clear();
        self.text.clear();
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.raw_text.capacity() + self.text.capacity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tape_slice_and_push() {
        let mut tape = TextTape::new();
        tape.push_str("Hello");
        tape.push_byte(b' ');
        tape.push_str("world");
        assert_eq!(tape.slice(0..tape.len()), "Hello world");
        assert_eq!(tape.slice(6..11), "world");
    }
}
