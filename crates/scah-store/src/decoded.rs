use scah_html::entities::value_needs_decoding;
use std::ops::Range;
use std::sync::OnceLock;

use crate::{Buffer, Store, TextTape};

impl<'html, 'query: 'html> Store<'html, 'query> {
    /// The value of the saved attribute at `index`, with its character
    /// references decoded.
    ///
    /// `index` must be below the number of saved attributes.
    #[inline]
    pub(crate) fn attribute_value(&self, index: usize) -> Option<&str> {
        let (buffer, range) = self.attribute_location(index)?;
        Some(match buffer {
            Buffer::Html => {
                debug_assert!(self.html.get(range.clone()).is_some());
                // SAFETY: attribute value spans are only built by
                // `html_span`, from `&str` subslices of `html`.
                unsafe { self.html.get_unchecked(range) }
            }
            _ => self.decoded().text.slice(range),
        })
    }

    /// The buffer and range of [`Store::attribute_value`]: the value in the
    /// HTML when it has no `&`, CR, or NUL, and otherwise its decoded text.
    #[inline]
    pub(crate) fn attribute_location(&self, index: usize) -> Option<(Buffer, Range<usize>)> {
        debug_assert!(index < self.columns.attribute_values.len());
        // SAFETY: the caller passes the index of a saved attribute.
        let (_, value) = unsafe { self.columns.attribute_unchecked(index) };
        let range = value.range()?;
        // SAFETY: as in `attribute_value`.
        let raw = unsafe { self.html.get_unchecked(range.clone()) };
        if !value_needs_decoding(raw) {
            return Some((Buffer::Html, range));
        }
        Some((Buffer::Attributes, self.decoded().range(index)))
    }

    /// The saved attribute values with `&`, CR, or NUL, decoded on the
    /// first call.
    #[inline]
    pub(crate) fn decoded(&self) -> &DecodedValues {
        self.decoded.0.get_or_init(|| DecodedValues::new(self))
    }
}

/// [`Store`]'s lazily filled [`DecodedValues`]. It is derived from the rest
/// of the store, so whether it has been filled yet doesn't affect equality.
#[derive(Debug, Default)]
pub(crate) struct DecodedCache(OnceLock<DecodedValues>);

impl DecodedCache {
    pub(crate) fn heap_bytes(&self) -> usize {
        self.0.get().map_or(0, DecodedValues::heap_bytes)
    }
}

impl PartialEq for DecodedCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The saved attribute values that have `&`, CR, or NUL, decoded.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct DecodedValues {
    /// The decoded values, one after another.
    pub(crate) text: TextTape,
    /// Each decoded value, by attribute index.
    values: Vec<DecodedValue>,
}

#[derive(Debug, PartialEq, Eq)]
struct DecodedValue {
    /// Index in the attribute columns.
    attribute: usize,
    /// Where `DecodedValues::text` holds the decoded value.
    range: Range<usize>,
}

impl DecodedValues {
    /// Decode every value of `store` that has `&`, CR, or NUL in it.
    #[cold]
    #[inline(never)]
    fn new(store: &Store<'_, '_>) -> Self {
        let mut decoded = Self::default();
        for (index, value) in store.columns.attribute_values.iter().enumerate() {
            let Some(raw) = store.html_value(*value) else {
                continue;
            };
            if value_needs_decoding(raw) {
                let start = decoded.text.len();
                decoded.text.push_decoded_attribute(raw);
                decoded.values.push(DecodedValue {
                    attribute: index,
                    range: start..decoded.text.len(),
                });
            }
        }
        decoded
    }

    /// The range of `text` that the attribute at `index`, whose value has
    /// `&`, CR, or NUL, decodes to.
    fn range(&self, index: usize) -> Range<usize> {
        let found = self
            .values
            .binary_search_by_key(&index, |value| value.attribute);
        // Every saved value that needs it is decoded, so the search finds it.
        self.values[found.expect("decoded every value that needs it")]
            .range
            .clone()
    }

    fn heap_bytes(&self) -> usize {
        self.text.capacity() + self.values.capacity() * std::mem::size_of::<DecodedValue>()
    }
}
