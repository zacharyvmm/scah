use super::SelectorParseError;
use super::query::{Query, QuerySection, QuerySectionId, TransitionId};
use super::transition::{
    NESTED_NEXT_SIBLING, NESTED_SUBSEQUENT_SIBLING, SelectorScope, Transition,
};

/// Controls which pieces of content to capture for matched elements.
///
/// When an element matches a CSS selector, scah can optionally capture:
/// - **inner HTML** — raw markup between the opening and closing tags
/// - **raw text** — source-preserving descendant text
/// - **text** — normalized, human-readable descendant text
///
/// Use the convenience constructors [`Save::all`], [`Save::none`],
/// [`Save::only_inner_html`], [`Save::only_raw_text`], and [`Save::only_text`]
/// for common configurations.
///
/// # Example
///
/// ```rust
/// use scah_query_ir::Save;
///
/// // Capture everything
/// let save = Save::all();
/// assert!(save.inner_html);
/// assert!(save.raw_text);
/// assert!(save.text);
///
/// // Capture only normalized text (lighter weight)
/// let save = Save::only_text();
/// assert!(!save.inner_html);
/// assert!(!save.raw_text);
/// assert!(save.text);
/// ```
#[derive(PartialEq, Debug, Clone, Copy)]
pub struct Save {
    /// When `true`, the raw HTML between the element's opening and closing
    /// tags is stored as [`ElementRef::inner_html()`](https://docs.rs/scah/latest/scah/struct.ElementRef.html#method.inner_html).
    pub inner_html: bool,
    /// When `true`, source-preserving descendant text is stored and
    /// retrievable via [`ElementRef::raw_text()`](https://docs.rs/scah/latest/scah/struct.ElementRef.html#method.raw_text).
    pub raw_text: bool,
    /// When `true`, normalized human-readable descendant text is stored and
    /// retrievable via [`ElementRef::text()`](https://docs.rs/scah/latest/scah/struct.ElementRef.html#method.text).
    ///
    /// This is not layout-aware browser `innerText`.
    pub text: bool,
    /// When `true`, the matched element's `id`, `class`, and generic
    /// attributes are retained in the result store.
    pub attributes: bool,
}

impl Default for Save {
    fn default() -> Self {
        Self::none()
    }
}

impl Save {
    /// Capture only the raw inner HTML of matched elements.
    pub fn only_inner_html() -> Self {
        Self {
            inner_html: true,
            raw_text: false,
            text: false,
            attributes: true,
        }
    }

    /// Capture only source-preserving descendant text.
    pub fn only_raw_text() -> Self {
        Self {
            inner_html: false,
            raw_text: true,
            text: false,
            attributes: true,
        }
    }

    /// Capture only normalized, human-readable descendant text.
    pub fn only_text() -> Self {
        Self {
            inner_html: false,
            raw_text: false,
            text: true,
            attributes: true,
        }
    }

    /// Capture only normalized descendant text.
    ///
    /// This compatibility name uses the new [`Save::text`] semantics and is
    /// not byte-for-byte compatible with the former text-content extractor.
    #[deprecated(since = "0.1.0", note = "use `Save::only_text()`")]
    pub fn only_text_content() -> Self {
        Self::only_text()
    }

    /// Capture inner HTML, raw text, and normalized text.
    pub fn all() -> Self {
        Self {
            inner_html: true,
            raw_text: true,
            text: true,
            attributes: true,
        }
    }

    /// Capture neither inner HTML nor text.
    ///
    /// The matched element's tag name, id, class, and attributes are still
    /// stored; only the heavier content extraction is skipped.
    pub fn none() -> Self {
        Self {
            inner_html: false,
            raw_text: false,
            text: false,
            attributes: true,
        }
    }

    /// Save only the element name. Selector attributes are still parsed as
    /// needed for matching but are not copied into the result store.
    pub const fn name_only() -> Self {
        Self {
            inner_html: false,
            raw_text: false,
            text: false,
            attributes: false,
        }
    }

    /// Disable result attribute capture while preserving the selected content
    /// policy.
    pub const fn without_attributes(mut self) -> Self {
        self.attributes = false;
        self
    }
}

/// Whether a query section should match **all** occurrences or only the
/// **first** one.
///
/// Using [`SelectionKind::First`] enables an early-exit optimisation:
/// once the first match is found (and its content captured), the parser
/// can skip the remaining document for that query branch.
#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub enum SelectionKind {
    /// Match every occurrence of the selector.
    All,
    /// Match only the first occurrence, enabling early exit.
    First,
}

/// An in-progress query being assembled via a builder pattern.
///
/// You typically don't construct a `QueryBuilder` directly; instead,
/// start with [`Query::all`](crate::Query::all) or
/// [`Query::first`](crate::Query::first) and then chain further
/// selectors with [`.all()`](QueryBuilder::all),
/// [`.first()`](QueryBuilder::first), and [`.then()`](QueryBuilder::then).
/// Finalise with [`.build()`](QueryBuilder::build) to produce a [`Query`].
///
/// # Example
///
/// ```rust
/// use scah_query_ir::{Query, Save};
///
/// let query = Query::all("main > section", Save::all())?
///     .then(|ctx| Ok([
///         ctx.all("> a[href]", Save::all())?,
///         ctx.all("div a", Save::only_text())?,
///     ]))?
///     .build();
/// # Ok::<(), scah_query_ir::SelectorParseError>(())
/// ```
#[derive(Debug, Clone)]
pub struct QueryBuilder<'query> {
    /// Internal automaton transitions (compiled selector segments).
    pub states: Vec<Transition<'query>>,
    /// Internal ordered list of query sections.
    pub selection: Vec<QuerySection<'query>>,
    pub alternatives: Vec<Vec<std::ops::Range<TransitionId>>>,
}

impl<'query> QueryBuilder<'query> {
    /// Append a child selector that matches **all** occurrences.
    ///
    /// The new selector is scoped to elements that already matched
    /// the previous selector in the chain.
    ///
    /// # Errors
    ///
    /// Returns [`SelectorParseError`] if `query` is not a selector scah can
    /// evaluate.
    pub fn all(mut self, query: &'query str, save: Save) -> Result<Self, SelectorParseError> {
        self.push_child(query, save, SelectionKind::All)?;
        Ok(self)
    }

    /// Append a child selector that matches only the **first** occurrence.
    ///
    /// The new selector is scoped to elements that already matched
    /// the previous selector in the chain.
    ///
    /// # Errors
    ///
    /// Returns [`SelectorParseError`] if `query` is not a selector scah can
    /// evaluate.
    pub fn first(mut self, query: &'query str, save: Save) -> Result<Self, SelectorParseError> {
        self.push_child(query, save, SelectionKind::First)?;
        Ok(self)
    }

    fn push_child(
        &mut self,
        query: &'query str,
        save: Save,
        kind: SelectionKind,
    ) -> Result<(), SelectorParseError> {
        assert!(!self.selection.is_empty());

        let paths = Transition::compile_selector_list(query, SelectorScope::Nested)?;
        let parent = QuerySectionId(self.selection.len() - 1);
        self.push_section(query, save, kind, Some(parent), paths);
        Ok(())
    }

    /// Adds one section whose selector-list alternatives are `paths`, laid
    /// out back to back at the end of `states`.
    pub(super) fn push_section(
        &mut self,
        source: &'query str,
        save: Save,
        kind: SelectionKind,
        parent: Option<QuerySectionId>,
        paths: Vec<Vec<Transition<'query>>>,
    ) -> QuerySectionId {
        let section_start = TransitionId(self.states.len());
        let mut section_alternatives = Vec::with_capacity(paths.len());
        for path in paths {
            let path_start = TransitionId(self.states.len());
            self.states.extend(path);
            section_alternatives.push(path_start..TransitionId(self.states.len()));
        }
        let range = section_start..TransitionId(self.states.len());

        let section = QuerySectionId(self.selection.len());
        self.selection
            .push(QuerySection::new(source, save, kind, range, parent));
        self.alternatives.push(section_alternatives);
        section
    }

    /// Moves every section of `other` under `parent`, after the children
    /// `parent` already has.
    ///
    /// Those children are found from the section right after `parent`, so
    /// `parent`'s subtree must end at the last section, as it does inside
    /// [`Self::then`] or when sections are appended in pre-order.
    ///
    /// # Errors
    ///
    /// Returns [`SelectorParseError`] if a root selector of `other` is not one
    /// scah can evaluate under a parent, such as a compound `:scope` anchor.
    pub fn append(
        &mut self,
        parent: QuerySectionId,
        other: Self,
    ) -> Result<(), SelectorParseError> {
        let mut other = other.into_nested()?;

        let state_offset = self.states.len();
        let shift = |id: TransitionId| TransitionId(id.index() + state_offset);
        for range in other.alternatives.iter_mut().flatten() {
            *range = shift(range.start)..shift(range.end);
        }
        for section in &mut other.selection {
            section.range = shift(section.range.start)..shift(section.range.end);
        }

        graft_sections(&mut self.selection, parent, other.selection);
        self.states.append(&mut other.states);
        self.alternatives.append(&mut other.alternatives);
        Ok(())
    }

    /// Validate each root as nested, but keep the caller's compiled guards
    /// and predicates. Only a leading scope anchor can disappear when a
    /// document path becomes nested. Factory paths already omit that step.
    fn into_nested(self) -> Result<Self, SelectorParseError> {
        let mut nested = Self {
            states: Vec::with_capacity(self.states.len()),
            selection: Vec::with_capacity(self.selection.len()),
            alternatives: Vec::with_capacity(self.alternatives.len()),
        };
        // Sections lay out their alternatives back to back, in section order.
        let mut states = self.states.into_iter();
        for (section, ranges) in self.selection.into_iter().zip(self.alternatives) {
            let mut paths: Vec<Vec<_>> = ranges
                .into_iter()
                .map(|range| {
                    let len = range.end.index() - range.start.index();
                    states.by_ref().take(len).collect()
                })
                .collect();
            if section.parent.is_none() {
                let document =
                    Transition::compile_selector_list(section.source, SelectorScope::Document).ok();
                for (index, path) in paths.iter_mut().enumerate() {
                    // Factory paths have already removed the source anchor.
                    // Inspect compiled predicates only on document paths, so
                    // edits can both introduce and remove an anchor.
                    let already_normalized = document
                        .as_ref()
                        .and_then(|paths| paths.get(index))
                        .is_some_and(|source| path.len() < source.len());
                    if already_normalized {
                        continue;
                    }
                    let Some(first) = path.first() else { continue };
                    let has_scope = first
                        .predicate()
                        .structural
                        .as_slice()
                        .iter()
                        .any(|predicate| matches!(predicate, crate::StructuralPredicate::Scope));
                    let error = if has_scope && !first.is_bare_scope() {
                        Some(SelectorParseError::new(
                            "compound :scope anchors are not supported",
                            0,
                        ))
                    } else if first.is_scope_anchor() && path.len() == 1 {
                        Some(SelectorParseError::new(
                            "terminal :scope selectors are not supported",
                            0,
                        ))
                    } else if first.is_scope_anchor()
                        && path[1].guard == crate::Combinator::NextSibling
                    {
                        Some(SelectorParseError::unsupported(NESTED_NEXT_SIBLING, 0))
                    } else if first.is_scope_anchor()
                        && path[1].guard == crate::Combinator::SubsequentSibling
                    {
                        Some(SelectorParseError::unsupported(
                            NESTED_SUBSEQUENT_SIBLING,
                            0,
                        ))
                    } else {
                        None
                    };
                    if let Some(error) = error {
                        let located = match Transition::compile_selector_list(
                            section.source,
                            SelectorScope::Nested,
                        ) {
                            Err(source_error) if source_error.message() == error.message() => {
                                source_error
                            }
                            _ => error,
                        };
                        return Err(located);
                    }
                    if first.is_scope_anchor() {
                        path.remove(0);
                    }
                }
            }
            let id = nested.push_section(
                section.source,
                section.save,
                section.kind,
                section.parent,
                paths,
            );
            nested.selection[id.index()].next_sibling = section.next_sibling;
        }
        Ok(nested)
    }

    /// Branch into multiple child queries using a closure.
    ///
    /// The closure receives a [`QueryFactory`] that can create new
    /// sub-queries. Each sub-query is scoped to run only within elements
    /// matched by the current (most recently added) selector.
    ///
    /// This is the key mechanism for **structured querying**; extracting
    /// hierarchical data relationships in a single streaming pass.
    ///
    /// # Example
    ///
    /// ```rust
    /// use scah_query_ir::{Query, Save};
    ///
    /// let query = Query::all("article", Save::none())?
    ///     .then(|article| Ok([
    ///         article.first("h1", Save::only_text())?,
    ///         article.all("a[href]", Save::all())?,
    ///     ]))?
    ///     .build();
    /// # Ok::<(), scah_query_ir::SelectorParseError>(())
    /// ```
    pub fn then<F, I>(mut self, func: F) -> Result<Self, SelectorParseError>
    where
        F: FnOnce(QueryFactory) -> Result<I, SelectorParseError>,
        I: IntoIterator<Item = Self>,
    {
        let factory = QueryFactory {};
        let children = func(factory)?;

        let parent = QuerySectionId(self.selection.len() - 1);
        for child in children {
            self.append(parent, child)?;
        }
        Ok(self)
    }
}

/// The tree links shared by [`QuerySection`] and the lazy builder's
/// sections, so both builders graft children the same way.
pub(super) trait SectionLinks {
    fn parent_mut(&mut self) -> &mut Option<QuerySectionId>;
    fn next_sibling_mut(&mut self) -> &mut Option<QuerySectionId>;
}

impl SectionLinks for QuerySection<'_> {
    fn parent_mut(&mut self) -> &mut Option<QuerySectionId> {
        &mut self.parent
    }

    fn next_sibling_mut(&mut self) -> &mut Option<QuerySectionId> {
        &mut self.next_sibling
    }
}

/// Appends `children` to `sections`, renumbers their links, and chains
/// their roots under `parent` after its existing children.
pub(super) fn graft_sections<Section: SectionLinks>(
    sections: &mut Vec<Section>,
    parent: QuerySectionId,
    mut children: Vec<Section>,
) {
    // Sections are stored in pre-order and `parent`'s subtree ends at the
    // last section, so a parent with children has its first child next.
    let first_child = QuerySectionId(parent.index() + 1);
    let parent_has_children = first_child.index() != sections.len();
    let mut last_child = None;
    if parent_has_children {
        let mut child = first_child;
        while let Some(next_sibling) = *sections[child.index()].next_sibling_mut() {
            child = next_sibling;
        }
        last_child = Some(child);
    }

    let section_offset = sections.len();
    let shift = |id: QuerySectionId| QuerySectionId(id.index() + section_offset);
    sections.append(&mut children);
    for index in section_offset..sections.len() {
        let section = &mut sections[index];
        let next_sibling = section.next_sibling_mut();
        *next_sibling = next_sibling.map(shift);

        let parent_link = section.parent_mut();
        if let Some(grafted_parent) = *parent_link {
            *parent_link = Some(shift(grafted_parent));
            continue;
        }

        *parent_link = Some(parent);
        let grafted_root = QuerySectionId(index);
        if let Some(previous_child) = last_child {
            *sections[previous_child.index()].next_sibling_mut() = Some(grafted_root);
        }
        last_child = Some(grafted_root);
    }
}

impl<'query> QueryBuilder<'query> {
    /// Finalise the builder and produce a compiled [`Query`].
    ///
    /// This converts the internal vectors into boxed slices. After calling
    /// `build`, pass
    /// the resulting `Query` to [`parse`](https://docs.rs/scah/latest/scah/fn.parse.html).
    pub fn build(self) -> Query<'query> {
        Query::new(
            self.states.into_boxed_slice(),
            self.selection.into_boxed_slice(),
            self.alternatives
                .into_iter()
                .map(Vec::into_boxed_slice)
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        )
    }
}

/// A factory for creating child [`QueryBuilder`]s inside a
/// [`QueryBuilder::then`] closure.
///
/// You never construct this directly; it is provided as the argument to
/// the closure passed to `.then()`.
pub struct QueryFactory {}
impl<'query> QueryFactory {
    /// Create a child query that matches **all** occurrences of the selector.
    pub fn all(
        &self,
        query: &'query str,
        save: Save,
    ) -> Result<QueryBuilder<'query>, SelectorParseError> {
        Query::build_initial(query, save, SelectionKind::All, SelectorScope::Nested)
    }

    /// Create a child query that matches only the **first** occurrence.
    pub fn first(
        &self,
        query: &'query str,
        save: Save,
    ) -> Result<QueryBuilder<'query>, SelectorParseError> {
        Query::build_initial(query, save, SelectionKind::First, SelectorScope::Nested)
    }
}

#[cfg(test)]
mod tests {
    use crate::query::compiler::transition::NESTED_NEXT_SIBLING;
    use crate::{ClassSelections, Combinator, Query, QuerySectionId, Save, SelectionKind};

    #[test]
    fn test_builder_with_class_chaining() {
        let query = Query::all("a.blue.exit", Save::all()).unwrap().build();
        assert_eq!(
            query.states[0].predicate().classes,
            ClassSelections::from_static(&["blue", "exit"])
        );
    }

    #[test]
    fn factory_builds_scope_anchored_children_before_compatibility_checks() {
        let query = Query::all("main", Save::none())
            .unwrap()
            .then(|factory| Ok([factory.all(":scope > a", Save::none())?]))
            .unwrap()
            .build();

        assert_eq!(query.queries.len(), 2);
        assert_eq!(query.states.len(), 2);
    }

    #[test]
    fn test_invalid_selectors_fail_to_build() {
        let invalid = [
            "",
            "a > ",
            ".",
            "#",
            "+ p",
            "~ p",
            "a +",
            "a ~",
            "a + ~ b",
            "a ~ + b",
            "a ++ b",
            "a ~~ b",
            "a[]",
            "a[123=\"321\"]",
            r#"[data-x="unterminated]"#,
            "[=value]",
            "[data-x^]",
        ];

        for selector in invalid {
            assert!(Query::all(selector, Save::none()).is_err(), "{selector}");
        }
    }

    #[test]
    fn sibling_combinators_compile_with_expected_guards() {
        let cases = [
            (
                "h1 + p",
                &[Combinator::Descendant, Combinator::NextSibling][..],
            ),
            ("h1+p", &[Combinator::Descendant, Combinator::NextSibling]),
            (
                "h1   +   p",
                &[Combinator::Descendant, Combinator::NextSibling],
            ),
            (
                "h1 ~ p",
                &[Combinator::Descendant, Combinator::SubsequentSibling],
            ),
            (
                "h1~p",
                &[Combinator::Descendant, Combinator::SubsequentSibling],
            ),
            (
                "h1   ~   p",
                &[Combinator::Descendant, Combinator::SubsequentSibling],
            ),
            (
                "main > div ~ p > span",
                &[
                    Combinator::Descendant,
                    Combinator::Child,
                    Combinator::SubsequentSibling,
                    Combinator::Child,
                ],
            ),
        ];

        for (selector, expected) in cases {
            let query = Query::all(selector, Save::none()).unwrap().build();
            let guards: Vec<_> = query.states.iter().map(|t| t.guard.clone()).collect();
            assert_eq!(guards, expected, "{selector}");
        }
    }

    // Priority 2: escaped quotes must not panic. The parser now correctly
    // handles escaped quotes inside attribute values (via raw slicing).
    #[test]
    fn escaped_quote_in_attribute_selector_does_not_panic() {
        let result = Query::all(r#"[data-x="a\"b"]"#, Save::none());
        // Must not panic. Either ok (escape handled) or err (if unsupported).
        let _ = result;
    }

    #[test]
    fn repeated_ids_are_valid_selectors() {
        for selector in ["#a1#a1", "#a1#a2", "div:is(#a1#a1)", "div:not(#a1#a2)"] {
            assert!(
                Query::all(selector, Save::none()).is_ok(),
                "{selector} is valid CSS"
            );
        }
    }

    // Priority 4: combinator tokenization without spaces
    #[test]
    fn child_combinator_without_spaces_is_valid() {
        assert!(Query::all("main>section", Save::none()).is_ok());
    }

    #[test]
    fn complex_selector_with_child_combinator_is_valid() {
        assert!(Query::all("main > section", Save::none()).is_ok());
    }

    // Priority 5: vertical tab must not be accepted as CSS whitespace
    #[test]
    fn vertical_tab_in_selector_is_rejected() {
        for selector in ["main \u{000B}", "\u{000B}", "main\t\u{000B}"] {
            assert!(
                Query::all(selector, Save::none()).is_err(),
                "{selector:?} must not treat vertical tab as CSS whitespace"
            );
        }
    }

    #[test]
    fn test_then_with_all_and_first() {
        let query = Query::all("article", Save::none())
            .unwrap()
            .then(|article| {
                Ok([
                    article.all("a[href]", Save::all())?,
                    article.first("h1", Save::only_text())?,
                ])
            })
            .unwrap()
            .build();

        assert_eq!(query.queries.len(), 3);
        assert_eq!(query.queries[1].source, "a[href]");
        assert_eq!(query.queries[2].source, "h1");
    }

    #[test]
    fn test_then_propagates_invalid_selector_from_callback() {
        let error = Query::all("article", Save::none())
            .unwrap()
            .then(|article| {
                Ok([
                    article.all("a[href]", Save::all())?,
                    article.first("+ b", Save::only_text())?,
                ])
            })
            .unwrap_err();

        assert_eq!(error.message(), NESTED_NEXT_SIBLING);
    }

    #[test]
    fn test_then_builds_sibling_links_in_callback_order() {
        let query = Query::all("article", Save::none())
            .unwrap()
            .then(|article| {
                Ok([
                    article.all("a[href]", Save::all())?,
                    article.first("h1", Save::only_text())?,
                    article.all("p", Save::none())?,
                ])
            })
            .unwrap()
            .build();

        assert_eq!(query.queries.len(), 4);
        assert_eq!(query.queries[1].parent, Some(QuerySectionId(0)));
        assert_eq!(query.queries[2].parent, Some(QuerySectionId(0)));
        assert_eq!(query.queries[3].parent, Some(QuerySectionId(0)));
        assert_eq!(query.queries[1].next_sibling, Some(QuerySectionId(2)));
        assert_eq!(query.queries[2].next_sibling, Some(QuerySectionId(3)));
        assert_eq!(query.queries[3].next_sibling, None);
        assert_eq!(query.queries[1].kind, SelectionKind::All);
        assert_eq!(query.queries[2].kind, SelectionKind::First);
        assert_eq!(query.queries[3].kind, SelectionKind::All);
    }

    #[test]
    fn test_nested_then_supports_all_and_first() {
        let query = Query::all("article", Save::none())
            .unwrap()
            .then(|article| {
                Ok([article.all("section", Save::none())?.then(|section| {
                    Ok([
                        section.first("h2", Save::only_text())?,
                        section.all("a[href]", Save::all())?,
                    ])
                })?])
            })
            .unwrap()
            .build();

        assert_eq!(query.queries.len(), 4);
        assert_eq!(query.queries[1].source, "section");
        assert_eq!(query.queries[2].source, "h2");
        assert_eq!(query.queries[3].source, "a[href]");
        assert_eq!(query.queries[2].parent, Some(QuerySectionId(1)));
        assert_eq!(query.queries[3].parent, Some(QuerySectionId(1)));
        assert_eq!(query.queries[2].next_sibling, Some(QuerySectionId(3)));
    }

    #[test]
    fn test_then_returns_error_without_partial_append() {
        let builder = Query::all("article", Save::none())
            .unwrap()
            .then(|article| {
                let first = article.all("section", Save::none())?;
                let second = article.first("+ b", Save::all());
                match second {
                    Ok(second) => Ok([first, second]),
                    Err(err) => Err(err),
                }
            });

        assert!(builder.is_err());
        let error = builder.unwrap_err();
        assert_eq!(error.message(), NESTED_NEXT_SIBLING);
    }

    #[test]
    fn failed_append_leaves_the_builder_unchanged() {
        let mut builder = Query::all("main", Save::none())
            .unwrap()
            .all("section", Save::none())
            .unwrap();
        let before = builder.clone().build();

        let misplaced_scope = Query::all("a, > :scope.foo", Save::none()).unwrap();
        let error = builder
            .append(QuerySectionId(1), misplaced_scope)
            .unwrap_err();

        assert_eq!(error.message(), "compound :scope anchors are not supported");
        assert_eq!(error.position(), 3);
        assert_eq!(builder.build(), before);
    }

    #[test]
    fn append_removes_scope_anchor_introduced_by_predicate_edit() {
        let scope = Query::all(":scope", Save::none()).unwrap();
        let mut child = Query::all("section > a", Save::none()).unwrap();
        child.states[0].set_predicate(scope.states[0].predicate().clone());

        let mut parent = Query::all("main", Save::none()).unwrap();
        parent.append(QuerySectionId(0), child).unwrap();
        let query = parent.build();

        assert_eq!(query.states.len(), 2);
        assert_eq!(query.states[1].guard, Combinator::Child);
        assert_eq!(query.queries[1].source, "section > a");
    }

    #[test]
    fn append_rejects_terminal_scope_anchor_introduced_by_predicate_edit() {
        let scope = Query::all(":scope", Save::none()).unwrap();
        let mut child = Query::all("a", Save::none()).unwrap();
        child.states[0].set_predicate(scope.states[0].predicate().clone());

        let mut parent = Query::all("main", Save::none()).unwrap();
        let error = parent.append(QuerySectionId(0), child).unwrap_err();
        assert_eq!(
            error.message(),
            "terminal :scope selectors are not supported"
        );
        assert_eq!(parent.build().states.len(), 1);
    }

    #[test]
    fn append_accepts_source_scope_anchor_removed_by_predicate_edit() {
        let name = Query::all("a", Save::none()).unwrap();
        let mut child = Query::all(":scope", Save::none()).unwrap();
        child.states[0].set_predicate(name.states[0].predicate().clone());

        let mut parent = Query::all("main", Save::none()).unwrap();
        parent.append(QuerySectionId(0), child).unwrap();
        assert_eq!(parent.build().states.len(), 2);
    }

    #[test]
    fn append_rejects_compound_scope_anchor_introduced_by_predicate_edit() {
        let scope = Query::all(":scope.foo", Save::none()).unwrap();
        let mut child = Query::all("a", Save::none()).unwrap();
        child.states[0].set_predicate(scope.states[0].predicate().clone());

        let mut parent = Query::all("main", Save::none()).unwrap();
        let error = parent.append(QuerySectionId(0), child).unwrap_err();
        assert_eq!(error.message(), "compound :scope anchors are not supported");
        assert_eq!(parent.build().states.len(), 1);
    }

    const NESTING_ERROR: &str = "selector nesting exceeds the maximum depth";

    fn nested_is(depth: usize) -> String {
        format!("{}div{}", ":is(".repeat(depth), ")".repeat(depth))
    }

    #[test]
    fn runtime_construction_enforces_the_selector_nesting_budget() {
        let at_limit = nested_is(crate::MAX_SELECTOR_NESTING_DEPTH);
        for result in [
            Query::all(&at_limit, Save::none()).map(|_| ()),
            Query::all("main", Save::none())
                .and_then(|query| query.all(&at_limit, Save::none()))
                .map(|_| ()),
        ] {
            if let Err(error) = result {
                assert_ne!(error.message(), NESTING_ERROR);
            }
        }

        for depth in [crate::MAX_SELECTOR_NESTING_DEPTH + 1, 10_000] {
            let selector = nested_is(depth);
            let error = Query::all(&selector, Save::none()).err().unwrap();
            assert_eq!(error.message(), NESTING_ERROR, "depth {depth}");

            let error = Query::all("main", Save::none())
                .unwrap()
                .all(&selector, Save::none())
                .err()
                .unwrap();
            assert_eq!(error.message(), NESTING_ERROR, "nested depth {depth}");
        }
    }

    #[test]
    fn unsupported_attribute_alternatives_reject_the_whole_query() {
        // Discarding these alternatives would leave only `.x`, silently
        // narrowing the result set.
        for selector in [
            "div:is([d\u{e1}t\u{e1}], .x)",
            "div:where([d\u{e1}t\u{e1}], .x)",
            r"div:is([a\:b], .x)",
            "div:is([ns|a], .x)",
            "div:is([data-x=\\31\r\nx], .x)",
        ] {
            let error = Query::all(selector, Save::none())
                .err()
                .unwrap_or_else(|| panic!("{selector} should be rejected"));
            assert_ne!(error.message(), NESTING_ERROR, "{selector}");

            let nested = Query::all("main", Save::none())
                .unwrap()
                .all(selector, Save::none());
            assert!(nested.is_err(), "nested {selector} should be rejected");
        }
    }

    #[test]
    fn unmodeled_syntax_rejects_the_whole_query_as_unsupported() {
        for inner in [
            r":\6e ot(.missing)",
            ".foo/**/.bar",
            r"[data-x=a\,b]",
            r"[data-x=a\)b]",
            r"[data-x=a\]b]",
            r".a\)b",
        ] {
            for selector in [
                format!("div{inner}"),
                format!("div:is({inner})"),
                format!("div:where({inner}, .x)"),
                format!("div:not(:is({inner}))"),
                format!("div:not(:where(.x, {inner}))"),
                format!("div, a{inner}"),
            ] {
                let error = Query::all(&selector, Save::none())
                    .err()
                    .unwrap_or_else(|| panic!("{selector} should be rejected"));
                assert!(error.is_fatal(), "{selector}: {error}");

                let nested = Query::all("main", Save::none())
                    .unwrap()
                    .all(&selector, Save::none());
                assert!(nested.is_err(), "nested {selector} should be rejected");
            }
        }
    }

    #[test]
    fn quoted_commas_and_invalid_branches_still_build() {
        for selector in [
            r#"div:is([data-x="a,b"])"#,
            r#"div:where([data-x="a,b"], .x)"#,
            r#"div:not(:is([data-x="a,b"]))"#,
            r#"div:not(:where([data-x="a,b"]))"#,
            "div:is(.a, !!!)",
            "div:where(.a, !!!)",
            "div:not(:is(.a, !!!))",
            "div:not(:where(.a, !!!))",
        ] {
            Query::all(selector, Save::none())
                .unwrap_or_else(|error| panic!("{selector}: {error}"));
        }
    }
}
