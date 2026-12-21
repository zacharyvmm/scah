use scah_html::XHtmlElement;
use std::ops::Range;

use crate::columns::{Columns, RowHead, Span};
use crate::index::Edge;
use crate::{CapacityOptions, Content, ElementId, Section, Store, TextStore};

/// The write side of a [`Store`], which scah's parser fills as it reads a
/// document: it records the query sections and the document, saves a row
/// per match and lists it under its parents, writes each row's content once
/// its element closes, and [`StoreBuilder::finish`] indexes the results.
///
/// The methods scah calls per tag or per match are `#[inline]`, so its
/// parse loop can inline them across the crate boundary.
#[derive(Debug, Default)]
pub struct StoreBuilder<'html, 'query> {
    /// The rows saved so far. Its result index is empty until `finish`.
    store: Store<'html, 'query>,
}

impl<'html, 'query: 'html> StoreBuilder<'html, 'query> {
    /// A builder whose store reserves room for an input of `capacity` bytes
    /// like [`Store::with_capacity_options`], but reserves the attribute
    /// columns only if `reserve_attributes`.
    pub fn with_capacity_requirements(
        capacity: usize,
        options: CapacityOptions,
        reserve_attributes: bool,
    ) -> Self {
        Self {
            store: Store::with_capacity_requirements(capacity, options, reserve_attributes),
        }
    }

    /// Record the sections of the queries being parsed, copied because the
    /// store outlives the queries. A section's nested sections, and the
    /// root sections, keep the order they have in `sections`.
    ///
    /// # Panics
    ///
    /// If rows were already saved, since they belong to the old sections and
    /// their columns follow the old content, or if a section's parent is not
    /// an index of `sections`.
    pub fn set_sections(&mut self, sections: &[Section<'query>]) {
        assert!(
            self.store.is_empty(),
            "sections are set before any row is saved"
        );
        let store = &mut self.store;
        store.set_section_tree(sections);
        let plan = sections.iter().fold(Content::default(), |plan, section| {
            plan.union(section.content)
        });
        store.columns.plan = plan;
        // Give the optional columns the rows this parse reserved.
        store.columns.reserve_optional();
    }

    /// Record the HTML being parsed, which stored strings borrow from.
    ///
    /// # Panics
    ///
    /// If `html` is not shorter than `u32::MAX` bytes, or rows were already
    /// saved from a different document.
    pub fn set_html(&mut self, html: &'html str) {
        assert!(
            html.len() < u32::MAX as usize,
            "the store indexes HTML with 32-bit offsets"
        );
        assert!(
            self.store.is_empty() || self.bound_to(html.as_bytes()),
            "a store's results borrow from one document"
        );
        self.store.html = html;
    }

    /// Whether the store reads strings from `source`.
    #[inline]
    pub fn bound_to(&self, source: &[u8]) -> bool {
        self.store.bound_to(source)
    }

    /// Number of rows saved so far.
    #[inline]
    pub fn len(&self) -> usize {
        self.store.len()
    }

    /// Save `element` as a new row of section `section`, with its
    /// attributes if `save_attributes`.
    ///
    /// The row is not a result until [`StoreBuilder::add_edge`] lists it
    /// under a parent, unless no section is nested: then every row is a
    /// result of its section, and edges are not recorded.
    ///
    /// # Panics
    ///
    /// If `section` is not an index of the sections, or a non-empty string
    /// of `element` does not borrow from the HTML. The store is unchanged
    /// then.
    #[inline]
    pub fn add_row(
        &mut self,
        section: u32,
        save_attributes: bool,
        element: &XHtmlElement<'html>,
    ) -> ElementId {
        let store = &mut self.store;
        assert!(
            (section as usize) < store.sections.len(),
            "a row belongs to one of the store's sections"
        );
        let name = store.html_span(element.name);
        let row = ElementId::from(store.len());
        let saved = store.columns.attribute_keys.len();
        if save_attributes && !element.attributes.is_empty() {
            // Rows of several sections can save one tag's attributes each, so
            // the count is not bounded by the HTML's length. Past `u32` the
            // row keeps none and the parse fails with `InputTooLarge`.
            if attributes_fit(saved, element.attributes.len()) {
                store.save_attributes(element);
            } else {
                store.overflowed = true;
            }
        }
        // Saving stops before the count passes `u32::MAX`.
        let attributes = saved as u32;
        let head = RowHead {
            name,
            section,
            attributes,
        };
        store.columns.push(head);
        row
    }

    /// List `row` among the results of `parent` (the document when `None`).
    ///
    /// Does nothing when no section is nested, since every row is then a
    /// result of its root section (see [`StoreBuilder::add_row`]).
    ///
    /// # Panics
    ///
    /// If `row` or `parent` is not a saved row, or `row`'s section is not
    /// nested in `parent`'s (a root section, for the document).
    #[inline]
    pub fn add_edge(&mut self, parent: Option<ElementId>, row: ElementId) {
        let store = &mut self.store;
        let rows = &store.columns.rows;
        let section = rows[row.index()].section;
        let parent_section = parent.map(|parent| rows[parent.index()].section);
        assert!(
            store.sections[section as usize].parent == parent_section,
            "a row is listed under a row of its section's parent"
        );
        if store.record_edges {
            let group = parent.map_or(0, |parent| parent.0 + 1);
            store.index.edges.push(Edge { group, row: row.0 });
        }
    }

    /// Record the content of `element_id`, once its element closed.
    #[inline]
    pub fn set_content(
        &mut self,
        element_id: ElementId,
        inner_html: Option<&'html str>,
        raw_text: Option<Range<usize>>,
        text: Option<Range<usize>>,
    ) {
        let store = &mut self.store;
        let row = element_id.index();
        assert!(row < store.len());

        if inner_html.is_some() {
            let span = store.optional_html_span(inner_html);
            store.columns.inner_html[row] = span;
        }
        for (range, column) in [
            (raw_text, &mut store.columns.raw_text),
            (text, &mut store.columns.text),
        ] {
            let Some(range) = range else { continue };
            match Span::of(range) {
                Some(span) => column[row] = span,
                None => store.overflowed = true,
            }
        }
    }

    /// Tag name of `row`, a row saved earlier.
    pub fn name(&self, row: ElementId) -> &'html str {
        let store = &self.store;
        store
            .html_value(store.columns.rows[row.index()].name)
            .unwrap_or_default()
    }

    /// Build the result index and return the finished store.
    pub fn finish(mut self) -> Store<'html, 'query> {
        self.store.build_index();
        self.store
    }
}

impl<'html, 'query> StoreBuilder<'html, 'query> {
    /// The text tapes.
    #[inline]
    pub fn text(&self) -> &TextStore {
        &self.store.text
    }

    /// The text tapes, to copy the content of saved elements to.
    #[inline]
    pub fn text_mut(&mut self) -> &mut TextStore {
        &mut self.store.text
    }
}

impl<'html, 'query: 'html> Store<'html, 'query> {
    /// Span of `value`, a string borrowed from the parsed HTML.
    #[inline(always)]
    fn html_span(&self, value: &str) -> Span {
        html_span(self.html, value)
    }

    #[inline(always)]
    fn optional_html_span(&self, value: Option<&str>) -> Span {
        value.map_or(Span::ABSENT, |value| self.html_span(value))
    }

    /// Whether the store reads strings from `source`.
    #[inline]
    fn bound_to(&self, source: &[u8]) -> bool {
        std::ptr::eq(self.html.as_bytes(), source)
    }

    /// Append `element`'s attributes to the attribute columns as spans of
    /// the HTML. The parser lists its `class` and `id` first, as the columns
    /// keep them, and their keys become markers (see [`Columns`]).
    #[inline]
    fn save_attributes(&mut self, element: &XHtmlElement<'html>) {
        let html = self.html;
        let attributes = element.attributes;
        let start = self.columns.attribute_keys.len();
        // Attributes left by a panicking span would join the previous row,
        // whose range ends where the next row's starts.
        let guard = AttributeRollback {
            columns: &mut self.columns,
            len: start,
        };
        let columns = &mut *guard.columns;
        columns.attribute_keys.reserve(attributes.len());
        columns.attribute_values.reserve(attributes.len());
        for (offset, attribute) in attributes.iter().enumerate() {
            let key = if offset == 0 && element.class.is_some() {
                debug_assert_eq!(attribute.value, element.class);
                Span::CLASS_KEY
            } else if offset == usize::from(element.class.is_some()) && element.id.is_some() {
                debug_assert_eq!(attribute.value, element.id);
                Span::ID_KEY
            } else {
                html_span(html, attribute.key)
            };
            let value = attribute
                .value
                .map_or(Span::ABSENT, |value| html_span(html, value));
            // Both spans are made before either is pushed, so the columns
            // stay the same length even if a span panics.
            columns.attribute_keys.push(key);
            columns.attribute_values.push(value);
        }
        debug_assert_eq!(columns.attribute_keys.len(), start + attributes.len());
        std::mem::forget(guard);
    }
}

/// Truncates the attribute columns back to `len` when dropped: a row whose
/// attributes failed to save takes them out again.
struct AttributeRollback<'a> {
    columns: &'a mut Columns,
    len: usize,
}

impl Drop for AttributeRollback<'_> {
    #[cold]
    fn drop(&mut self) {
        self.columns.attribute_keys.truncate(self.len);
        self.columns.attribute_values.truncate(self.len);
    }
}

/// Whether `additional` attributes can follow `saved` ones with every index,
/// and the end of the last, still fitting in a `u32`.
#[inline(always)]
fn attributes_fit(saved: usize, additional: usize) -> bool {
    saved
        .checked_add(additional)
        .is_some_and(|end| end <= u32::MAX as usize)
}

/// Span of `value` in `html`, which `value` borrows from.
///
/// Every string the parser hands over is a subslice of the input. An empty
/// string is stored as an empty span at 0, wherever it points: it may point
/// inside a character, which would make its span unsafe to read back.
#[inline(always)]
fn html_span(html: &str, value: &str) -> Span {
    let offset = value.as_ptr().addr().wrapping_sub(html.as_ptr().addr());
    // `1 <= value.len() <= html.len() - offset` in one comparison: an empty
    // value wraps to `usize::MAX` and goes to `foreign_span`.
    if offset <= html.len() && value.len().wrapping_sub(1) < html.len() - offset {
        // The HTML is shorter than `u32::MAX` bytes (`set_html`).
        Span::new(offset, value.len())
    } else {
        foreign_span(value)
    }
}

/// Span of an empty `value`, or a panic for a non-empty one that does not
/// borrow from the HTML.
#[cold]
#[inline(never)]
fn foreign_span(value: &str) -> Span {
    assert!(
        value.is_empty(),
        "stored strings must borrow from the parsed HTML"
    );
    Span::new(0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Content;
    use crate::index::StoreSection;
    use scah_html::Attribute;

    /// Source of the element names the table tests store.
    static HTML: &str = "section a div span";

    /// Content of a section built with `Save::all()`.
    const ALL: Content = Content {
        inner_html: true,
        raw_text: true,
        text: true,
    };

    fn section(selector: &'static str, parent: Option<u32>, content: Content) -> Section<'static> {
        Section {
            selector,
            parent,
            content,
        }
    }

    fn store_for(sections: &[Section<'static>]) -> StoreBuilder<'static, 'static> {
        let mut store = StoreBuilder::default();
        store.set_html(HTML);
        store.set_sections(sections);
        store
    }

    fn element(name: &str) -> XHtmlElement<'static> {
        let start = HTML.find(name).expect("name in HTML");
        XHtmlElement {
            name: &HTML[start..start + name.len()],
            ..Default::default()
        }
    }

    #[test]
    fn results_are_grouped_by_parent_then_section_in_document_order() {
        // `main > section`, with the nested sections `> a[href]` and `div a`.
        let mut store = store_for(&[
            section("main > section", None, ALL),
            section("> a[href]", Some(0), ALL),
            section("div a", Some(0), ALL),
        ]);

        let first = store.add_row(0, true, &element("section"));
        store.add_edge(None, first);
        let deep = store.add_row(2, true, &element("a"));
        store.add_edge(Some(first), deep);
        let direct = store.add_row(1, true, &element("a"));
        store.add_edge(Some(first), direct);
        let second = store.add_row(0, true, &element("section"));
        store.add_edge(None, second);
        let store = store.finish();

        assert_eq!(store.results("main > section"), Some(&[first, second][..]));
        assert_eq!(store.child_results(first, "> a[href]"), Some(&[direct][..]));
        assert_eq!(store.child_results(first, "div a"), Some(&[deep][..]));
        assert_eq!(store.nested_results(first, 1), Some(&[deep][..]));
        assert_eq!(store.child_results(second, "div a"), Some(&[][..]));
        assert_eq!(store.nested_results(second, 0), Some(&[][..]));
        assert_eq!(store.child_results(second, "p"), None, "no such section");
        assert_eq!(store.nested_results(second, 2), None, "no such section");
        assert_eq!(
            store.results("> a[href]"),
            None,
            "nested sections are not roots"
        );
    }

    #[test]
    fn sections_resolve_without_rows() {
        let store = store_for(&[
            section("main > section", None, ALL),
            section("> a[href]", Some(0), ALL),
            section("div a", Some(0), ALL),
            section("p", None, ALL),
        ])
        .finish();

        assert_eq!(store.query_index("p"), Some(1));
        assert_eq!(
            store.query_index("div a"),
            None,
            "nested sections are not roots"
        );
        assert_eq!(store.query_nested_index(0, "div a"), Some(1));
        assert_eq!(store.query_nested_index(1, "div a"), None);
        assert_eq!(store.query_nested_index(2, "div a"), None);
        assert_eq!(store.results("main > section"), Some(&[][..]));
        assert_eq!(store.query_results(1), Some(&[][..]));
        assert_eq!(store.query_results(2), None);
        assert_eq!(store.results("div a"), None);
    }

    #[test]
    fn empty_strings_inside_a_character_are_stored_as_empty() {
        let html = "é";
        let mut store = StoreBuilder::default();
        store.set_html(html);
        store.set_sections(&[section("p", None, Content::default())]);
        // An empty string pointing inside `é`, which `&html[1..1]` would
        // refuse to make.
        let inside = std::str::from_utf8(html.as_bytes().get(1..1).unwrap()).unwrap();
        let row = store.add_row(
            0,
            false,
            &XHtmlElement {
                name: inside,
                ..Default::default()
            },
        );
        assert_eq!(store.name(row), "");
        let store = store.finish();
        assert_eq!(store.element(row).unwrap().name(), "");
    }

    #[test]
    #[should_panic(expected = "sections are set before any row is saved")]
    fn sections_cannot_change_after_a_row_is_saved() {
        let mut store = store_for(&[section("p", None, Content::default())]);
        store.add_row(0, false, &element("a"));
        store.set_sections(&[section("p", None, ALL)]);
    }

    #[test]
    #[should_panic(expected = "a row belongs to one of the store's sections")]
    fn rows_need_a_known_section() {
        let mut store = store_for(&[section("a", None, Content::default())]);
        store.add_row(99, false, &element("a"));
    }

    #[test]
    #[should_panic(expected = "a row is listed under a row of its section's parent")]
    fn edges_follow_the_section_tree() {
        // `a` nests `span`, `div` nests `section`.
        let mut store = store_for(&[
            section("a", None, Content::default()),
            section("div", None, Content::default()),
            section("span", Some(0), Content::default()),
            section("section", Some(1), Content::default()),
        ]);
        let div = store.add_row(1, false, &element("div"));
        store.add_edge(None, div);
        let span = store.add_row(2, false, &element("span"));
        store.add_edge(Some(div), span);
    }

    #[test]
    #[should_panic(expected = "a row is listed under a row of its section's parent")]
    fn root_only_edges_are_listed_under_the_document() {
        let mut store = store_for(&[section("a", None, Content::default())]);
        let first = store.add_row(0, false, &element("a"));
        let second = store.add_row(0, false, &element("a"));
        store.add_edge(Some(first), second);
    }

    #[test]
    fn a_row_that_fails_to_save_leaves_no_attributes() {
        let attributes = [
            Attribute {
                key: &HTML[8..9],
                value: Some(&HTML[10..13]),
            },
            Attribute {
                key: "foreign",
                value: None,
            },
        ];
        for (name, attributes) in [("foreign", &attributes[..1]), ("a", &attributes[..])] {
            let mut store = store_for(&[section("a", None, Content::default())]);
            let saved = store.add_row(0, true, &element("a"));
            let failing = XHtmlElement {
                name: if name == "a" { element("a").name } else { name },
                attributes,
                ..Default::default()
            };
            let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                store.add_row(0, true, &failing);
            }));
            assert!(unwound.is_err());
            assert_eq!(store.len(), 1);
            let store = store.finish();
            assert!(store.element(saved).unwrap().attributes().is_none());
        }
    }

    #[test]
    fn attribute_indexes_stop_at_u32() {
        let max = u32::MAX as usize;
        assert!(attributes_fit(0, 3));
        assert!(attributes_fit(max - 3, 3));
        assert!(!attributes_fit(max - 3, 4));
        assert!(!attributes_fit(usize::MAX, 1));
    }

    #[test]
    fn heap_usage_counts_the_section_tables() {
        let sections = vec![section("p", None, Content::default()); 100];
        let mut store = StoreBuilder::default();
        store.set_html("");
        store.set_sections(&sections);
        let store = store.finish();
        assert!(
            store.heap_usage().results >= 100 * std::mem::size_of::<StoreSection<'_>>(),
            "{:?}",
            store.heap_usage()
        );
    }

    #[test]
    fn one_row_can_be_listed_under_several_parents() {
        // `div a`, with `a` nested under `div`.
        let mut store = store_for(&[
            section("div", None, Content::default()),
            section("a", Some(0), Content::default()),
        ]);

        let outer = store.add_row(0, true, &element("div"));
        store.add_edge(None, outer);
        let inner = store.add_row(0, true, &element("div"));
        store.add_edge(None, inner);
        let link = store.add_row(1, true, &element("a"));
        store.add_edge(Some(outer), link);
        store.add_edge(Some(inner), link);
        let store = store.finish();

        assert_eq!(store.len(), 3);
        assert_eq!(store.child_results(outer, "a"), Some(&[link][..]));
        assert_eq!(store.child_results(inner, "a"), Some(&[link][..]));
    }

    #[test]
    fn test_multi_root_queries() {
        let mut store = store_for(&[section("span", None, ALL), section("a", None, ALL)]);

        let span = store.add_row(0, true, &element("span"));
        store.add_edge(None, span);
        let a = store.add_row(1, true, &element("a"));
        store.add_edge(None, a);
        let store = store.finish();

        assert_eq!(store.get("span").unwrap().count(), 1);
        assert_eq!(store.get("a").unwrap().count(), 1);
        assert_eq!(store.query(1).unwrap().next().unwrap().name(), "a");
    }
}
