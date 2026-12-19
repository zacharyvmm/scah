//! The result store of [scah](https://docs.rs/scah): the elements a parse
//! saves, one column per field, and an index from each parent to its
//! results.
//!
//! ```text
//! Store          the results, read through ElementRef handles
//! StoreBuilder   the write side: rows, edges and content, as a parse finds them
//! Section        what the store knows of a query section
//! columns        one column per saved field, as spans of the HTML or a text tape
//! field          a row's field read back as a range of its buffer, for zero-copy export
//! text           the raw-text and normalized-text tapes
//! index          the section tree, and the result index `finish` builds
//! decoded        saved attribute values with `&`, CR, or NUL, decoded when first read
//! spare          the buffers of dropped stores, for the next parse
//! ```
//!
//! The store knows nothing of selectors or matching: scah describes the
//! query sections with [`Section`] and saves rows as elements match.
//!
//! This crate is an implementation detail of scah and has no stability
//! guarantees of its own; use scah instead.

mod builder;
mod columns;
mod decoded;
mod element;
mod field;
mod id;
mod index;
mod spare;
mod text;

pub use builder::StoreBuilder;
pub use columns::Content;
use columns::{Columns, Span};
use decoded::{DecodedCache, DecodedValues};
pub use element::{Attributes, ElementRef, Elements};
pub use field::{Buffer, Field};
pub use id::ElementId;
use index::StoreSection;
pub use text::{TextStore, TextTape};

/// A query section, as the store needs to know it: the selector its
/// results are looked up by, the section whose rows they are listed under,
/// and the content its rows keep. scah builds one per section of its
/// compiled queries for [`StoreBuilder::set_sections`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Section<'query> {
    /// The selector the section was built from, which [`Store::get`] and
    /// [`ElementRef::get`] look results up by.
    pub selector: &'query str,
    /// Index of the section this one is nested under, or `None` for the
    /// root section of a query.
    pub parent: Option<u32>,
    /// The content columns its rows fill.
    pub content: Content,
}

/// The result set returned by
/// [`parse`](https://docs.rs/scah/latest/scah/fn.parse.html).
///
/// A `Store` holds flat tables: one row per element and query section that
/// saved it, stored as one column per field (name, attributes, inner HTML,
/// text), and an index from each parent (the document, or a row of the
/// parent section) to its results, grouped by section in document order.
/// Rows are read through [`ElementRef`] handles. Look results up by
/// selector string with [`Store::get`], or by position with
/// [`Store::query`].
///
/// Strings are stored as 32-bit `(offset, len)` spans, so the parsed HTML
/// must be shorter than 4 GiB.
///
/// # Example
///
/// ```rust,ignore
/// use scah::{Query, Save, parse};
///
/// let html = "<div><a href='x'>Link1</a><a href='y'>Link2</a></div>";
/// let queries = &[Query::all("a", Save::all())
///     .expect("valid selector")
///     .build()];
/// let store = parse(html, queries).expect("parse succeeds");
///
/// // Retrieve all matched <a> elements
/// let anchors: Vec<_> = store.get("a").unwrap().collect();
/// assert_eq!(anchors.len(), 2);
///
/// // Access attributes
/// assert_eq!(anchors[0].attribute("href"), Some("x"));
/// ```
#[derive(Debug, PartialEq)]
pub struct Store<'html, 'query> {
    /// The parsed HTML, which name, class, id and inner HTML spans index.
    html: &'html str,
    /// One row per element and section that saved it. An element saved by a
    /// nested section under several parent matches has one row, listed
    /// under each parent.
    columns: Columns,
    /// Accumulated raw-text and normalized-text buffers shared by all elements.
    text: TextStore,
    /// Saved attribute values with `&`, CR, or NUL, decoded when one of
    /// them is first read, so parses that never read one decode nothing.
    decoded: DecodedCache,
    /// A text range or an attribute index did not fit in 32 bits.
    overflowed: bool,
    /// Sections of the parsed queries, in declaration order.
    sections: Box<[StoreSection<'query>]>,
    /// Root sections, one per query, in query order.
    roots: Box<[u32]>,
    /// Nested sections of every section, in declaration order.
    children: Box<[u32]>,
    /// `(parent group, row)` per save, in document order. Group 0 is the
    /// document; group `r + 1` is row `r`. Not recorded when every section
    /// is a root: then every row is a document result.
    edges: Vec<(u32, u32)>,
    record_edges: bool,
    /// Group `g` owns one result slot per section it can hold results of
    /// (the roots for the document, the row section's nested sections
    /// otherwise), starting at slot `slot_starts[g]`. Built by
    /// [`StoreBuilder::finish`].
    slot_starts: Vec<u32>,
    /// Results of slot `s` are `results[slot_offsets[s]..slot_offsets[s + 1]]`,
    /// in document order.
    slot_offsets: Vec<u32>,
    results: Vec<ElementId>,
}

/// Heap bytes a [`Store`] holds, by role, as reported by
/// [`Store::heap_usage`]. Each figure is allocated capacity, not length.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeapUsage {
    /// Row columns and each row's section.
    pub rows: usize,
    /// The result index, including the tables of query sections.
    pub results: usize,
    /// The attribute key and value columns, and the values decoded so far
    /// (see [`ElementRef`]).
    pub attributes: usize,
    /// The raw-text and normalized-text buffers.
    pub text: usize,
}

impl HeapUsage {
    /// Sum of all roles.
    pub fn total(&self) -> usize {
        self.rows + self.results + self.attributes + self.text
    }
}

/// Advanced allocation tuning for [`Store::with_capacity_options`].
///
/// Controls how the `Store` pre-allocates arena capacity from a total
/// HTML byte-length hint. The defaults are the optimized parser/store
/// heuristics used by [`Store::with_capacity`] and are suitable for the
/// vast majority of workloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CapacityOptions {
    /// Approximate HTML bytes per reserved element slot.
    ///
    /// Default: 48 (derived from valgrind massif profiling).
    pub element_bytes_per_slot: usize,

    /// Approximate HTML bytes per reserved attribute slot.
    ///
    /// Default: 24.
    pub attribute_bytes_per_slot: usize,

    /// Whether to reserve the raw-text buffer using the full input capacity.
    /// Set to `false` when no query needs raw text.
    ///
    /// Default: `true`, preserving the public [`Store::with_capacity`]
    /// behaviour of reserving raw-text storage.
    pub reserve_raw_text: bool,

    /// Whether to reserve the normalized-text buffer using the full input
    /// capacity. Set to `false` when no query needs normalized text.
    ///
    /// Default: `true`, preserving the public [`Store::with_capacity`]
    /// behaviour of reserving normalized-text storage.
    pub reserve_text: bool,

    /// Maximum preallocation of scah's trace log, which scah records with
    /// its `trace` feature. The store itself does not read it.
    ///
    /// Default: 4096.
    pub trace_capacity_limit: usize,
}

impl Default for CapacityOptions {
    fn default() -> Self {
        Self {
            element_bytes_per_slot: 48,
            attribute_bytes_per_slot: 24,
            reserve_raw_text: true,
            reserve_text: true,
            trace_capacity_limit: 4096,
        }
    }
}

/// Whether a looked-up selector names a section's selector. Callers usually
/// pass the same string the query was built from, so compare addresses
/// before bytes.
#[inline]
fn same_selector(section: &str, selector: &str) -> bool {
    section.len() == selector.len()
        && (std::ptr::eq(section.as_ptr(), selector.as_ptr()) || section == selector)
}

impl<'html, 'query: 'html> Default for Store<'html, 'query> {
    fn default() -> Self {
        Self::from_buffers(spare::take().unwrap_or_default())
    }
}

impl Drop for Store<'_, '_> {
    /// Keep the store's allocations for the next parse on this thread.
    fn drop(&mut self) {
        fn emptied<T>(vec: &mut Vec<T>) -> Vec<T> {
            let mut vec = std::mem::take(vec);
            vec.clear();
            vec
        }
        let mut columns = std::mem::take(&mut self.columns);
        columns.clear();
        let mut text = std::mem::take(&mut self.text);
        text.raw_text.clear();
        text.text.clear();
        spare::keep(spare::StoreBuffers {
            columns,
            text,
            edges: emptied(&mut self.edges),
            slot_starts: emptied(&mut self.slot_starts),
            slot_offsets: emptied(&mut self.slot_offsets),
            results: emptied(&mut self.results),
        });
    }
}

impl<'html, 'query: 'html> Store<'html, 'query> {
    /// Creates a `Store` with pre-allocated capacity for the arenas.
    ///
    /// The `capacity` parameter is the total HTML byte length. From this we
    /// derive conservative reservations for the element and attribute arenas
    /// using the default [`CapacityOptions`].
    ///
    /// By default this reserves capacity for **both** text representations
    /// (`raw_text` and normalized `text`). scah's
    /// [`parse`](https://docs.rs/scah/latest/scah/fn.parse.html) reserves
    /// neither, because its tapes only hold the text its queries save.
    ///
    /// This is the non-breaking public API. For advanced tuning (e.g.
    /// skipping text-content reservation or adjusting element/attribute
    /// ratios), use [`Store::with_capacity_options`].
    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_capacity_options(capacity, CapacityOptions::default())
    }

    /// Creates a `Store` with pre-allocated capacity controlled by
    /// [`CapacityOptions`].
    ///
    /// # Allocation policy
    ///
    /// | Storage      | Reservation                        |
    /// |------------- |----------------------------------- |
    /// | element rows | `capacity / element_bytes_per_slot` |
    /// | attributes   | `capacity / attribute_bytes_per_slot`|
    /// | raw_text     | `capacity` if `reserve_raw_text`     |
    /// | text         | `capacity` if `reserve_text`         |
    /// | queries      | none (fixed small per-query alloc)   |
    ///
    /// Every divisor is clamped to at least 1 to avoid division by zero.
    pub fn with_capacity_options(capacity: usize, options: CapacityOptions) -> Self {
        let reserve_attributes = true;
        Self::with_capacity_requirements(capacity, options, reserve_attributes)
    }

    fn with_capacity_requirements(
        capacity: usize,
        options: CapacityOptions,
        reserve_attributes: bool,
    ) -> Self {
        let element_divisor = options.element_bytes_per_slot.max(1);
        let attribute_divisor = options.attribute_bytes_per_slot.max(1);
        let element_slots = capacity / element_divisor;

        // Reuse the buffers of a store dropped earlier on this thread; the
        // reservations below then only allocate when this document needs
        // more room.
        let mut buffers = spare::take().unwrap_or_default();
        buffers.columns.rows.reserve(element_slots);
        buffers.columns.reserved_rows = element_slots;
        if options.reserve_raw_text {
            buffers.text.raw_text.reserve(capacity);
        }
        if options.reserve_text {
            buffers.text.text.reserve(capacity);
        }
        if reserve_attributes {
            let attributes = capacity / attribute_divisor;
            buffers.columns.attribute_keys.reserve(attributes);
            buffers.columns.attribute_values.reserve(attributes);
        }
        Self::from_buffers(buffers)
    }

    /// An empty store on `buffers`, which must be empty.
    fn from_buffers(buffers: spare::StoreBuffers) -> Self {
        let spare::StoreBuffers {
            columns,
            text,
            edges,
            slot_starts,
            slot_offsets,
            results,
        } = buffers;
        Self {
            html: "",
            columns,
            overflowed: false,
            text,
            decoded: DecodedCache::default(),
            sections: Box::default(),
            roots: Box::default(),
            children: Box::default(),
            edges,
            record_edges: true,
            slot_starts,
            slot_offsets,
            results,
        }
    }

    /// Results saved for the first query whose selector is `selector`.
    ///
    /// The `selector` must be the **exact same string** used to build the
    /// [`Query`](https://docs.rs/scah/latest/scah/struct.Query.html) (e.g.
    /// `"main > section > a[href]"`). When several queries share a
    /// selector, use [`Store::query`] to pick one.
    ///
    /// Returns an empty [`Elements`] when the query matched nothing, and
    /// `None` only when no query has that selector.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use scah::{Query, Save, parse};
    ///
    /// let html = "<ul><li>A</li><li>B</li></ul>";
    /// let queries = &[Query::all("li", Save::only_text())
    ///     .expect("valid selector")
    ///     .build()];
    /// let store = parse(html, queries).expect("parse succeeds");
    ///
    /// for li in store.get("li").unwrap() {
    ///     println!("{}", li.text().unwrap_or_default());
    /// }
    /// ```
    #[inline]
    pub fn get(&self, selector: &str) -> Option<Elements<'_, 'html, 'query>> {
        Some(Elements::new(self, self.results(selector)?))
    }

    /// Results saved for the query at `index` in the slice given to
    /// [`parse`](https://docs.rs/scah/latest/scah/fn.parse.html).
    ///
    /// Returns an empty [`Elements`] when the query matched nothing, and
    /// `None` only when there is no such query.
    #[inline]
    pub fn query(&self, index: usize) -> Option<Elements<'_, 'html, 'query>> {
        Some(Elements::new(self, self.query_results(index)?))
    }

    /// The row with id `id`.
    #[inline]
    pub fn element(&self, id: ElementId) -> Option<ElementRef<'_, 'html, 'query>> {
        (id.index() < self.len()).then(|| ElementRef::new(self, id))
    }

    /// Every row, in the order the rows were saved, regardless of query.
    pub fn elements(&self) -> impl ExactSizeIterator<Item = ElementRef<'_, 'html, 'query>> {
        (0..self.len()).map(|row| ElementRef::new(self, ElementId::from(row)))
    }

    /// Number of rows: elements saved, counting an element once per
    /// section that saved it.
    #[inline]
    pub fn len(&self) -> usize {
        self.columns.len()
    }

    /// Number of attributes saved, `class` and `id` included.
    pub fn attribute_count(&self) -> usize {
        self.columns.attribute_keys.len()
    }

    /// Heap bytes held by this store, by role.
    pub fn heap_usage(&self) -> HeapUsage {
        fn bytes<T>(vec: &Vec<T>) -> usize {
            vec.capacity() * std::mem::size_of::<T>()
        }
        fn boxed<T>(slice: &[T]) -> usize {
            std::mem::size_of_val(slice)
        }
        let columns = &self.columns;
        HeapUsage {
            rows: bytes(&columns.rows)
                + bytes(&columns.inner_html)
                + bytes(&columns.raw_text)
                + bytes(&columns.text),
            results: boxed(&self.sections)
                + boxed(&self.roots)
                + boxed(&self.children)
                + bytes(&self.edges)
                + bytes(&self.slot_starts)
                + bytes(&self.slot_offsets)
                + bytes(&self.results),
            attributes: bytes(&columns.attribute_keys)
                + bytes(&columns.attribute_values)
                + self.decoded.0.get().map_or(0, DecodedValues::heap_bytes),
            text: self.text.raw_text.capacity() + self.text.text.capacity(),
        }
    }

    /// Whether nothing was saved.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Row ids of [`Store::get`]'s results: empty when the query matched
    /// nothing, `None` when no query has that selector.
    #[inline]
    pub fn results(&self, selector: &str) -> Option<&[ElementId]> {
        self.slot_results(self.query_index(selector)?)
    }

    /// Row ids of [`Store::query`]'s results: empty when the query matched
    /// nothing, `None` when there is no such query.
    #[inline]
    pub fn query_results(&self, index: usize) -> Option<&[ElementId]> {
        if index >= self.roots.len() {
            return None;
        }
        self.slot_results(index)
    }

    /// Row ids saved under `parent` by its first nested section whose
    /// selector is `selector`: empty when it saved nothing under `parent`,
    /// `None` when `parent`'s section has no such nested section.
    #[inline]
    pub fn child_results(&self, parent: ElementId, selector: &str) -> Option<&[ElementId]> {
        let child = self.child_sections(parent).iter().position(|&section| {
            same_selector(self.sections[section as usize].selector, selector)
        })?;
        self.nested_results(parent, child)
    }

    /// Row ids saved under `parent` by its nested section at `index`, in
    /// the order the sections were declared: empty when it saved nothing
    /// under `parent`, `None` when `parent`'s section has no nested section
    /// at `index`.
    #[inline]
    pub fn nested_results(&self, parent: ElementId, index: usize) -> Option<&[ElementId]> {
        if index >= self.child_sections(parent).len() {
            return None;
        }
        let start = *self.slot_starts.get(parent.index() + 1)? as usize;
        self.slot_results(start + index)
    }

    /// Number of results across all parents; a row listed under several
    /// parents counts once per parent.
    pub fn result_count(&self) -> usize {
        self.results.len()
    }

    /// Index of the first query whose selector is `selector`, the one
    /// [`Store::get`] reads.
    #[inline]
    pub fn query_index(&self, selector: &str) -> Option<usize> {
        self.roots
            .iter()
            .position(|&section| same_selector(self.sections[section as usize].selector, selector))
    }

    /// Index of the first nested section of the query at `query` whose
    /// selector is `selector`: the `index` to give [`Store::nested_results`]
    /// for that query's results. Answers even when the query matched
    /// nothing.
    pub fn query_nested_index(&self, query: usize, selector: &str) -> Option<usize> {
        let (start, end) = self.sections[*self.roots.get(query)? as usize].children;
        self.children[start as usize..end as usize]
            .iter()
            .position(|&section| same_selector(self.sections[section as usize].selector, selector))
    }

    /// Selector of the query at `index`.
    pub fn query_selector(&self, index: usize) -> Option<&'query str> {
        let section = *self.roots.get(index)?;
        Some(self.sections[section as usize].selector)
    }

    /// Selector of `parent`'s nested section at `index`.
    pub fn nested_selector(&self, parent: ElementId, index: usize) -> Option<&'query str> {
        let section = *self.child_sections(parent).get(index)?;
        Some(self.sections[section as usize].selector)
    }

    /// The HTML a span of the name, attribute or inner HTML columns covers.
    #[inline(always)]
    fn html_value(&self, span: Span) -> Option<&'html str> {
        let range = span.range()?;
        debug_assert!(self.html.get(range.clone()).is_some());
        // SAFETY: these spans are only built by `html_span`, from `&str`
        // subslices of `html`, so the range is in bounds and both ends are
        // on character boundaries.
        Some(unsafe { self.html.get_unchecked(range) })
    }
}

/// For scah: its parse checks [`Store::overflowed`], and its tests read how
/// a parse filled the store. Not part of the API.
#[doc(hidden)]
impl<'html, 'query: 'html> Store<'html, 'query> {
    /// Whether a text range or an attribute index did not fit in 32 bits, so
    /// some text or attributes are missing.
    pub fn overflowed(&self) -> bool {
        self.overflowed
    }

    /// Rows reserved in the name column.
    pub fn row_capacity(&self) -> usize {
        self.columns.rows.capacity()
    }

    /// The row and attribute columns.
    pub fn columns(&self) -> &Columns {
        &self.columns
    }

    /// The raw-text and normalized-text tapes.
    pub fn text_tapes(&self) -> &TextStore {
        &self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::columns::RowHead;

    fn tracks_text(store: &Store) -> bool {
        !store.columns.text.is_empty()
    }

    fn tracks_raw_text(store: &Store) -> bool {
        !store.columns.raw_text.is_empty()
    }

    #[test]
    fn with_capacity_reserves_arenas_conservatively() {
        let store = Store::with_capacity(30_000);

        assert_eq!(store.columns.rows.capacity(), 30_000 / 48);
        assert_eq!(store.columns.attribute_keys.capacity(), 30_000 / 24);
        assert_eq!(store.text.raw_text.capacity(), 30_000);
        assert_eq!(store.text.text.capacity(), 30_000);
        assert!(!tracks_text(&store) && !tracks_raw_text(&store));
    }

    #[test]
    fn with_capacity_options_can_skip_text_reservation() {
        let store = Store::with_capacity_options(
            30_000,
            CapacityOptions {
                reserve_raw_text: false,
                reserve_text: false,
                ..CapacityOptions::default()
            },
        );

        assert_eq!(store.columns.rows.capacity(), 30_000 / 48);
        assert_eq!(store.columns.attribute_keys.capacity(), 30_000 / 24);
        assert_eq!(store.text.raw_text.capacity(), 0);
        assert_eq!(store.text.text.capacity(), 0);
        assert!(!tracks_text(&store) && !tracks_raw_text(&store));
    }

    #[test]
    fn with_capacity_options_can_reserve_text_buffers() {
        let store = Store::with_capacity_options(
            30_000,
            CapacityOptions {
                reserve_raw_text: true,
                reserve_text: true,
                ..CapacityOptions::default()
            },
        );

        assert_eq!(store.columns.rows.capacity(), 30_000 / 48);
        assert_eq!(store.columns.attribute_keys.capacity(), 30_000 / 24);
        assert_eq!(store.text.raw_text.capacity(), 30_000);
        assert_eq!(store.text.text.capacity(), 30_000);
        assert!(!tracks_text(&store) && !tracks_raw_text(&store));
    }

    #[test]
    fn with_capacity_options_can_reserve_raw_text_only() {
        let store = Store::with_capacity_options(
            30_000,
            CapacityOptions {
                reserve_raw_text: true,
                reserve_text: false,
                ..CapacityOptions::default()
            },
        );

        assert_eq!(store.text.raw_text.capacity(), 30_000);
        assert_eq!(store.text.text.capacity(), 0);
        assert!(!tracks_text(&store) && !tracks_raw_text(&store));
    }

    #[test]
    fn row_cells_are_compact() {
        assert_eq!(std::mem::size_of::<Span>(), 8);
        assert_eq!(std::mem::size_of::<RowHead>(), 16);
    }

    #[test]
    fn with_capacity_options_uses_custom_element_and_attribute_ratios() {
        let store = Store::with_capacity_options(
            1200,
            CapacityOptions {
                element_bytes_per_slot: 12,
                attribute_bytes_per_slot: 6,
                ..CapacityOptions::default()
            },
        );

        assert_eq!(store.columns.rows.capacity(), 100);
        assert_eq!(store.columns.attribute_keys.capacity(), 200);
    }

    #[test]
    fn with_capacity_options_handles_zero_ratios_without_panicking() {
        let store = Store::with_capacity_options(
            16,
            CapacityOptions {
                element_bytes_per_slot: 0,
                attribute_bytes_per_slot: 0,
                ..CapacityOptions::default()
            },
        );

        assert_eq!(store.columns.rows.capacity(), 16);
        assert_eq!(store.columns.attribute_keys.capacity(), 16);
    }
}
