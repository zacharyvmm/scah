use std::ops::Range;

/// On little-endian NEON, check one block inline. Narrowing each pair
/// of comparison bytes to its middle eight bits leaves four bits per
/// byte, in source order. Most tag and quote searches end in this block.
#[cfg(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
))]
#[inline(always)]
pub(crate) fn find_byte(source: &[u8], from: usize, needle: u8) -> Option<usize> {
    use std::arch::aarch64::*;
    let bytes = &source[from..];
    let Some(block) = bytes.first_chunk::<16>() else {
        return bytes.iter().position(|&b| b == needle).map(|i| from + i);
    };
    // SAFETY: the target has NEON and `block` contains all 16 bytes.
    let mask = unsafe {
        let matches = vceqq_u8(vld1q_u8(block.as_ptr()), vdupq_n_u8(needle));
        let packed = vshrn_n_u16::<4>(vreinterpretq_u16_u8(matches));
        vget_lane_u64::<0>(vreinterpret_u64_u8(packed))
    };
    if mask != 0 {
        return Some(from + mask.trailing_zeros() as usize / 4);
    }
    find_long(&bytes[16..], needle).map(|i| from + 16 + i)
}

// Keep the bulk search out of the short-span path in the parse loop.
#[cfg(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
))]
#[inline(never)]
fn find_long(bytes: &[u8], needle: u8) -> Option<usize> {
    memchr::memchr(needle, bytes)
}

#[cfg(not(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
)))]
/// Probe short spans inline before dispatching to the vectorized search.
#[inline]
pub(crate) fn find_byte(source: &[u8], from: usize, needle: u8) -> Option<usize> {
    let bytes = &source[from..];
    // On other platforms keep using memchr directly for text spans.
    if needle == b'<' {
        return memchr::memchr(needle, bytes).map(|i| from + i);
    }
    let n = bytes.len().min(8);
    if let Some(offset) = bytes[..n].iter().position(|&b| b == needle) {
        return Some(from + offset);
    }
    memchr::memchr(needle, &bytes[n..]).map(|offset| from + n + offset)
}

/// Both tokenizing an attribute and skipping it must agree about escaped quotes.
#[inline]
pub(crate) fn find_unescaped(source: &[u8], mut from: usize, delimiter: u8, escape: u8) -> usize {
    while let Some(candidate) = find_byte(source, from, delimiter) {
        let mut start = candidate;
        while start > 0 && source[start - 1] == escape {
            start -= 1;
        }
        if (candidate - start).is_multiple_of(2) {
            return candidate;
        }
        from = candidate + 1;
    }
    source.len()
}

/// A byte cursor over a string.
///
/// The cursor moves by bytes, but [`slice`](Reader::slice) only returns
/// whole characters, so a reader never yields invalid UTF-8.
pub struct Reader<'a> {
    text: &'a str,
    position: usize,
}

impl<'a> Reader<'a> {
    pub fn new(input: &'a str) -> Self {
        Self {
            text: input,
            position: 0,
        }
    }

    /// A reader over `input`, or an error when it is not UTF-8.
    pub fn from_bytes(input: &'a [u8]) -> Result<Self, std::str::Utf8Error> {
        std::str::from_utf8(input).map(Self::new)
    }

    #[inline]
    pub fn get_position(&self) -> usize {
        self.position
    }

    /// Return the complete byte source backing this reader.
    ///
    /// This is primarily useful for structural scanners that discover a
    /// bounded region before the token parser consumes it.
    #[inline]
    pub fn source(&self) -> &'a [u8] {
        self.text.as_bytes()
    }

    /// Advance the reader to an already-discovered byte boundary.
    ///
    /// Structural scanners use this to hand a completed tag span back to the
    /// streaming parser without making the parser search for `>` again.
    #[inline]
    pub fn advance_to(&mut self, position: usize) {
        assert!(
            position >= self.position && position <= self.source().len(),
            "reader can only advance to an in-bounds position"
        );
        self.position = position;
    }

    /// The complete source as a string.
    #[inline]
    pub fn source_str(&self) -> &'a str {
        self.text
    }

    /// The source in `range`.
    ///
    /// # Panics
    ///
    /// When `range` is out of bounds or splits a character. Positions where
    /// the cursor stopped at an ASCII byte or the end of the source never
    /// split one.
    #[inline]
    pub fn slice(&self, range: Range<usize>) -> &'a str {
        &self.text[range]
    }

    /// [`slice`](Self::slice) without the character boundary checks.
    ///
    /// # Safety
    ///
    /// `range` must start and end on character boundaries.
    #[inline]
    pub unsafe fn slice_unchecked(&self, range: Range<usize>) -> &'a str {
        debug_assert!(self.text.get(range.clone()).is_some());
        // SAFETY: the range is bounds-checked, and the caller guarantees it
        // starts and ends on character boundaries.
        unsafe { std::str::from_utf8_unchecked(&self.text.as_bytes()[range]) }
    }

    #[inline]
    pub fn peek(&self) -> Option<u8> {
        self.source().get(self.position).copied()
    }

    #[inline]
    pub fn next_while_list(&mut self, characters: &[u8]) {
        let len = self.source().len();
        while self.position < len && characters.contains(&self.source()[self.position]) {
            self.position += 1;
        }
    }

    #[inline]
    pub fn next_until_list(&mut self, characters: &[u8]) {
        let len = self.source().len();
        while self.position < len && !characters.contains(&self.source()[self.position]) {
            self.position += 1;
        }
    }

    #[inline]
    pub fn next_until(&mut self, character: u8) {
        let len = self.source().len();
        while self.position < len && self.source()[self.position] != character {
            self.position += 1;
        }
    }

    /// Advance past characters until an unescaped `delimiter` byte, skipping
    /// over any `delimiter` that is preceded by an odd run of `escape` bytes.
    ///
    /// Uses a delimiter-first strategy: find the next delimiter, then scan
    /// backward through the immediately preceding escape run to decide
    /// whether it is escaped. This avoids per-byte escape-parity tracking
    /// on the hot path, which matters for ordinary (no-backslash) values.
    ///
    /// Odd-length escape runs escape the delimiter; even-length runs do not.
    /// Any non-escape byte resets the escape-run parity.
    ///
    /// On return the cursor sits at the unescaped delimiter, or at
    /// `source.len()` if no unescaped delimiter was found.
    #[inline]
    pub fn next_until_unescaped(&mut self, delimiter: u8, escape: u8) {
        self.position = find_unescaped(self.source(), self.position, delimiter, escape);
    }

    #[inline]
    pub fn skip(&mut self) {
        if self.position < self.source().len() {
            self.position += 1;
        }
    }

    #[inline]
    pub fn eof(&self) -> bool {
        if self.position >= self.source().len() {
            return true;
        }

        self.source()[self.position..]
            .iter()
            .all(|b| b.is_ascii_whitespace())
    }

    /// Check whether the bytes immediately before the cursor match `suffix`,
    /// without interpreting them as UTF-8. Safe to call when the cursor sits
    /// in the middle of a multibyte character.
    #[cfg(test)]
    pub(crate) fn preceding_bytes_eq(&self, suffix: &[u8]) -> bool {
        let position = self.position;
        position >= suffix.len() && &self.source()[position - suffix.len()..position] == suffix
    }

    #[cfg(test)]
    pub(crate) fn match_ignore_case(&self, s: &str) -> bool {
        if self.position + s.len() > self.source().len() {
            return false;
        }
        let slice = &self.source()[self.position..self.position + s.len()];
        slice.eq_ignore_ascii_case(s.as_bytes())
    }
}

impl<'a> Iterator for Reader<'a> {
    type Item = u8;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.position < self.source().len() {
            let b = self.source()[self.position];
            self.position += 1;
            Some(b)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_iterator() {
        let my_string = String::from("Hello World");
        let mut reader = Reader::new(&my_string);

        assert_eq!(reader.get_position(), 0);
        assert_eq!(reader.next(), Some(b'H'));

        assert_eq!(reader.get_position(), 1);
        assert_eq!(reader.next(), Some(b'e'));

        assert_eq!(reader.get_position(), 2);
        assert_eq!(reader.next(), Some(b'l'));

        assert_eq!(reader.get_position(), 3);
        assert_eq!(reader.next(), Some(b'l'));

        assert_eq!(reader.get_position(), 4);
        assert_eq!(reader.next(), Some(b'o'));

        assert_eq!(reader.get_position(), 5);
        assert_eq!(reader.next(), Some(b' '));

        assert_eq!(reader.get_position(), 6);
        assert_eq!(reader.next(), Some(b'W'));

        assert_eq!(reader.get_position(), 7);
        assert_eq!(reader.next(), Some(b'o'));

        assert_eq!(reader.get_position(), 8);
        assert_eq!(reader.next(), Some(b'r'));

        assert_eq!(reader.get_position(), 9);
        assert_eq!(reader.next(), Some(b'l'));

        assert_eq!(reader.get_position(), 10);
        assert_eq!(reader.peek(), Some(b'd'));

        assert_eq!(reader.get_position(), 10);
        assert_eq!(reader.next(), Some(b'd'));

        assert_eq!(reader.slice(0..5), "Hello");
    }

    #[test]
    fn next_until_stops_at_delimiter() {
        let mut reader = Reader::new("abc<def");

        reader.next_until(b'<');

        assert_eq!(reader.get_position(), 3);
        assert_eq!(reader.peek(), Some(b'<'));
    }

    #[test]
    fn next_until_moves_to_end_when_delimiter_is_absent() {
        let mut reader = Reader::new("abcdef");

        reader.next_until(b'<');

        assert_eq!(reader.get_position(), 6);
        assert_eq!(reader.peek(), None);
    }

    #[test]
    fn next_until_does_not_advance_when_delimiter_is_current() {
        let mut reader = Reader::new("<abcdef");

        reader.next_until(b'<');

        assert_eq!(reader.get_position(), 0);
        assert_eq!(reader.peek(), Some(b'<'));
    }

    #[test]
    fn next_until_handles_long_spans() {
        let mut input = "a".repeat(16 * 1024);
        input.push('<');
        input.push_str("tail");
        let mut reader = Reader::new(&input);

        reader.next_until(b'<');

        assert_eq!(reader.get_position(), 16 * 1024);
        assert_eq!(reader.peek(), Some(b'<'));
    }

    #[test]
    fn next_until_unescaped_stops_at_unescaped_delimiter() {
        let mut reader = Reader::new(r#"abc"def"#);

        reader.next_until_unescaped(b'"', b'\\');

        assert_eq!(reader.get_position(), 3);
        assert_eq!(reader.peek(), Some(b'"'));
    }

    #[test]
    fn next_until_unescaped_skips_odd_escape_run() {
        // abc\"def"ghi  →  \" is an odd run, so the first quote is escaped;
        // the later quote at position 10 is unescaped.
        let mut reader = Reader::new(r#"abc\"def"ghi"#);

        reader.next_until_unescaped(b'"', b'\\');

        // Content before the unescaped quote includes the escaped quote.
        assert_eq!(reader.slice(0..reader.get_position()), r#"abc\"def"#);
        assert_eq!(reader.peek(), Some(b'"'));
    }

    #[test]
    fn byte_search_finds_the_first_match_at_every_alignment() {
        for needle in [b'<', b'>', b'\'', b'"', 0, 255] {
            let mut bytes = [b'x'; 80];
            for index in [0, 15, 16, 32, 65] {
                bytes[index] = needle;
            }
            for from in 0..=bytes.len() {
                let expected = (from..bytes.len()).find(|&i| bytes[i] == needle);
                assert_eq!(find_byte(&bytes, from, needle), expected, "from={from}");
            }
        }
    }

    #[test]
    fn escaped_quotes_across_the_short_probe_and_long_search() {
        for len in [6, 7, 8, 15, 16, 63, 64, 4096] {
            let value = format!(r#"{}\"inside\\"#, "x".repeat(len));
            let input = format!(r#"="{value}" next"#);
            let mut reader = Reader::new(&input);
            reader.advance_to(2);
            reader.next_until_unescaped(b'"', b'\\');
            assert_eq!(reader.slice(2..reader.get_position()), value);
        }
    }

    #[test]
    fn next_until_unescaped_stops_after_even_escape_run() {
        // abc\\"def  →  \\ is even, so the quote closes.
        let mut reader = Reader::new(r#"abc\\"def"#);

        reader.next_until_unescaped(b'"', b'\\');

        assert_eq!(reader.slice(0..reader.get_position()), r#"abc\\"#);
        assert_eq!(reader.peek(), Some(b'"'));
    }

    #[test]
    fn next_until_unescaped_skips_triple_escape_run() {
        // abc\\\"def"ghi  →  \\\ is odd (3), so the first quote (pos 6) is
        // escaped; the second quote at position 10 is unescaped.
        let mut reader = Reader::new(r#"abc\\\"def"ghi"#);

        reader.next_until_unescaped(b'"', b'\\');

        assert_eq!(reader.get_position(), 10);
        assert_eq!(reader.peek(), Some(b'"'));
    }

    #[test]
    fn next_until_unescaped_reaches_eof_when_only_delimiter_is_escaped() {
        // abc\"def  →  only quote is escaped; no unescaped quote exists.
        let mut reader = Reader::new(r#"abc\"def"#);

        reader.next_until_unescaped(b'"', b'\\');

        assert_eq!(reader.get_position(), 8);
        assert_eq!(reader.peek(), None);
    }

    #[test]
    fn next_until_unescaped_non_escape_byte_resets_parity() {
        // \a"  →  \ sets parity true, a resets it false, " closes.
        let mut reader = Reader::new(r#"\a""#);

        reader.next_until_unescaped(b'"', b'\\');

        assert_eq!(reader.get_position(), 2);
        assert_eq!(reader.peek(), Some(b'"'));
    }

    #[test]
    fn next_until_unescaped_delimiter_without_escape_byte() {
        // No escape bytes at all — stops at first delimiter.
        let mut reader = Reader::new("data:more");
        reader.next_until_unescaped(b':', b'\\');

        assert_eq!(reader.get_position(), 4);
        assert_eq!(reader.peek(), Some(b':'));
    }

    #[test]
    fn slice_rejects_ranges_inside_a_character() {
        let reader = Reader::new("<p>é");
        assert_eq!(reader.source_str(), "<p>é");
        assert_eq!(reader.slice(3..5), "é");
        assert!(std::panic::catch_unwind(|| reader.slice(3..4)).is_err());
    }

    #[test]
    fn from_bytes_rejects_invalid_utf8() {
        assert_eq!(
            Reader::from_bytes("<p>é".as_bytes()).unwrap().source_str(),
            "<p>é"
        );
        assert!(Reader::from_bytes(b"\xff<p>").is_err());
    }
}
