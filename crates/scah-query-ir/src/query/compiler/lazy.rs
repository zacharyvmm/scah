use super::transition::{SelectorScope, Transition};
use crate::{Query, QueryBuilder, QuerySectionId};

use super::SelectorParseError;
use super::builder::{Save, SectionLinks, SelectionKind, graft_sections};

#[derive(Debug, PartialEq, Clone)]
struct QueryString<S: AsRef<str>> {
    source: S,
    save: Save,
    kind: SelectionKind,

    parent: Option<QuerySectionId>,
    next_sibling: Option<QuerySectionId>,
}

pub struct LazyQuery {}

impl LazyQuery {
    pub fn all<S: AsRef<str>>(query: S, save: Save) -> LazyQueryBuilder<S> {
        LazyQueryBuilder {
            queries: vec![QueryString {
                source: query,
                save: save,
                kind: SelectionKind::All,

                parent: None,
                next_sibling: None,
            }],
        }
    }

    pub fn first<S: AsRef<str>>(query: S, save: Save) -> LazyQueryBuilder<S> {
        LazyQueryBuilder {
            queries: vec![QueryString {
                source: query,
                save: save,
                kind: SelectionKind::First,

                parent: None,
                next_sibling: None,
            }],
        }
    }
}

#[derive(Clone)]
pub struct LazyQueryBuilder<S: AsRef<str>> {
    queries: Vec<QueryString<S>>,
}

impl<S: AsRef<str>> LazyQueryBuilder<S> {
    pub fn all_mut(&mut self, query: S, save: Save) {
        let parent_index = QuerySectionId(self.queries.len() - 1);
        self.queries.push(QueryString {
            source: query,
            save: save,
            kind: SelectionKind::All,
            parent: Some(parent_index),
            next_sibling: None,
        });
    }
    pub fn first_mut(&mut self, query: S, save: Save) {
        let parent_index = QuerySectionId(self.queries.len() - 1);
        self.queries.push(QueryString {
            source: query,
            save: save,
            kind: SelectionKind::First,
            parent: Some(parent_index),
            next_sibling: None,
        });
    }

    pub fn all(mut self, query: S, save: Save) -> Self {
        self.all_mut(query, save);
        self
    }

    pub fn first(mut self, query: S, save: Save) -> Self {
        self.first_mut(query, save);
        self
    }

    /// Moves every section of `other` under `parent`, with the same
    /// pre-order requirement as [`QueryBuilder::append`].
    pub fn append(&mut self, parent: QuerySectionId, other: Self) {
        graft_sections(&mut self.queries, parent, other.queries);
    }

    pub fn then_mut<F, I>(&mut self, func: F)
    where
        F: FnOnce(LazyQueryFactory) -> I,
        I: IntoIterator<Item = Self>,
    {
        let factory = LazyQueryFactory {};
        let children = func(factory);

        let parent = QuerySectionId(self.queries.len() - 1);
        for child in children {
            self.append(parent, child);
        }
    }

    pub fn then<F, I>(mut self, func: F) -> Self
    where
        F: FnOnce(LazyQueryFactory) -> I,
        I: IntoIterator<Item = Self>,
    {
        self.then_mut(func);
        self
    }

    pub fn len(&self) -> usize {
        self.queries.len()
    }

    /// Parses every selector and builds a [`Query`] whose sources borrow
    /// from the returned tape, a copy of all the selector strings.
    ///
    /// # Safety
    ///
    /// The query's `'a` is not tied to the tape. The caller picks `'a` and
    /// must keep the returned `Arc` alive, and its bytes unmutated, for as
    /// long as the query is used.
    ///
    /// # Errors
    ///
    /// Returns [`SelectorParseError`] for the first selector scah cannot
    /// evaluate.
    pub unsafe fn try_to_query<'a>(
        self,
    ) -> Result<(std::sync::Arc<Vec<u8>>, Query<'a>), SelectorParseError> {
        let mut string_tape = Vec::new();
        let mut source_ranges = Vec::with_capacity(self.queries.len());
        for query in &self.queries {
            let start = string_tape.len();
            string_tape.extend_from_slice(query.source.as_ref().as_bytes());
            source_ranges.push(start..string_tape.len());
        }
        let string_tape = std::sync::Arc::new(string_tape);

        let mut builder = QueryBuilder {
            states: Vec::with_capacity(self.queries.len() * 2),
            selection: Vec::with_capacity(self.queries.len()),
            alternatives: Vec::with_capacity(self.queries.len()),
        };

        for (query, range) in self.queries.into_iter().zip(source_ranges) {
            // SAFETY: `string_tape` is frozen behind `Arc` before any slice is
            // created, so its heap buffer is never reallocated or mutated
            // during compilation. Each `range` comes from appending one `&str`,
            // so `range` is in bounds and valid UTF-8. The caller keeps the
            // returned `Arc` alive and its bytes unmutated for `'a` (see
            // `# Safety`).
            let source: &'a str = unsafe {
                let raw_slice =
                    std::slice::from_raw_parts(string_tape.as_ptr().add(range.start), range.len());
                str::from_utf8_unchecked(raw_slice)
            };

            let scope = match query.parent {
                Some(_) => SelectorScope::Nested,
                None => SelectorScope::Document,
            };
            let paths = Transition::compile_selector_list(source, scope)?;
            let section = builder.push_section(source, query.save, query.kind, query.parent, paths);
            builder.selection[section.index()].next_sibling = query.next_sibling;
        }

        Ok((string_tape, builder.build()))
    }
}

impl<S: AsRef<str>> SectionLinks for QueryString<S> {
    fn parent_mut(&mut self) -> &mut Option<QuerySectionId> {
        &mut self.parent
    }

    fn next_sibling_mut(&mut self) -> &mut Option<QuerySectionId> {
        &mut self.next_sibling
    }
}

pub struct LazyQueryFactory {}
impl LazyQueryFactory {
    pub fn all<S: AsRef<str>>(&self, query: S, save: Save) -> LazyQueryBuilder<S> {
        LazyQuery::all(query, save)
    }

    pub fn first<S: AsRef<str>>(&self, query: S, save: Save) -> LazyQueryBuilder<S> {
        LazyQuery::first(query, save)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::Transition;
    use super::*;
    use crate::AttributeSelections;
    use crate::query::selector::{ClassSelections, Combinator, ElementPredicate};
    use crate::{Query, QuerySection, QuerySectionId, Save, SelectionKind, TransitionId};

    #[test]
    fn test_lazy_query_selector() {
        let q = LazyQuery::all("div", Save::all())
            .first("a", Save::all())
            .all("a", Save::none());

        assert_eq!(
            q.queries,
            vec![
                QueryString {
                    source: "div",
                    save: Save::all(),
                    kind: SelectionKind::All,
                    parent: None,
                    next_sibling: None,
                },
                QueryString {
                    source: "a",
                    save: Save::all(),
                    kind: SelectionKind::First,
                    parent: Some(QuerySectionId(0)),
                    next_sibling: None,
                },
                QueryString {
                    source: "a",
                    save: Save::none(),
                    kind: SelectionKind::All,
                    parent: Some(QuerySectionId(1)),
                    next_sibling: None,
                }
            ]
        );
    }

    #[test]
    fn test_lazy_query_selector_string() {
        let q = LazyQuery::all(String::from("div"), Save::all())
            .first(String::from("a"), Save::all())
            .all(String::from("a"), Save::none());

        assert_eq!(
            q.queries,
            vec![
                QueryString {
                    source: String::from("div"),
                    save: Save::all(),
                    kind: SelectionKind::All,
                    parent: None,
                    next_sibling: None,
                },
                QueryString {
                    source: String::from("a"),
                    save: Save::all(),
                    kind: SelectionKind::First,
                    parent: Some(QuerySectionId(0)),
                    next_sibling: None,
                },
                QueryString {
                    source: String::from("a"),
                    save: Save::none(),
                    kind: SelectionKind::All,
                    parent: Some(QuerySectionId(1)),
                    next_sibling: None,
                }
            ]
        );
    }

    #[test]
    fn test_lazy_query_selector_then() {
        let q = LazyQuery::all("div", Save::all())
            .first("a", Save::all())
            .all("a", Save::none())
            .then(|a| {
                [
                    a.all("span", Save::all()),
                    a.first("section", Save::all()).all("figure", Save::none()),
                ]
            });

        assert_eq!(
            q.queries,
            vec![
                QueryString {
                    source: "div",
                    save: Save::all(),
                    kind: SelectionKind::All,
                    parent: None,
                    next_sibling: None,
                },
                QueryString {
                    source: "a",
                    save: Save::all(),
                    kind: SelectionKind::First,
                    parent: Some(QuerySectionId(0)),
                    next_sibling: None,
                },
                QueryString {
                    source: "a",
                    save: Save::none(),
                    kind: SelectionKind::All,
                    parent: Some(QuerySectionId(1)),
                    next_sibling: None,
                },
                QueryString {
                    source: "span",
                    save: Save::all(),
                    kind: SelectionKind::All,
                    parent: Some(QuerySectionId(2)),
                    next_sibling: Some(QuerySectionId(4)),
                },
                QueryString {
                    source: "section",
                    save: Save::all(),
                    kind: SelectionKind::First,
                    parent: Some(QuerySectionId(2)),
                    next_sibling: None,
                },
                QueryString {
                    source: "figure",
                    save: Save::none(),
                    kind: SelectionKind::All,
                    parent: Some(QuerySectionId(4)),
                    next_sibling: None,
                },
            ]
        );
    }

    #[test]
    fn test_unsafe_slicing() {
        let q = LazyQuery::all(String::from("div"), Save::all())
            .first(String::from("a"), Save::all())
            .all(String::from("a"), Save::none());

        let (tape, query) = unsafe { q.try_to_query() }.unwrap();

        assert_eq!(*tape, b"divaa");
        // std::mem::drop(tape);

        let range = tape.as_ptr_range();
        assert!(range.contains(&query.queries[0].source.as_ptr()));
        assert!(range.contains(&query.queries[1].source.as_ptr()));
        assert!(range.contains(&query.queries[2].source.as_ptr()));

        assert_eq!(
            query,
            Query::new(
                vec![
                    Transition::new(
                        Combinator::Descendant,
                        ElementPredicate {
                            name: Some("div"),
                            id: None,
                            classes: ClassSelections::from_static(&[]),
                            attributes: AttributeSelections::from_static(&[]),
                            logical: crate::LogicalPredicates::from_static(&[]),
                            structural: crate::StructuralPredicates::from_static(&[]),
                        }
                    ),
                    Transition::new(
                        Combinator::Descendant,
                        ElementPredicate {
                            name: Some("a"),
                            id: None,
                            classes: ClassSelections::from_static(&[]),
                            attributes: AttributeSelections::from_static(&[]),
                            logical: crate::LogicalPredicates::from_static(&[]),
                            structural: crate::StructuralPredicates::from_static(&[]),
                        }
                    ),
                    Transition::new(
                        Combinator::Descendant,
                        ElementPredicate {
                            name: Some("a"),
                            id: None,
                            classes: ClassSelections::from_static(&[]),
                            attributes: AttributeSelections::from_static(&[]),
                            logical: crate::LogicalPredicates::from_static(&[]),
                            structural: crate::StructuralPredicates::from_static(&[]),
                        }
                    ),
                ]
                .into_boxed_slice(),
                vec![
                    QuerySection::new(
                        "div",
                        Save::all(),
                        SelectionKind::All,
                        TransitionId(0)..TransitionId(1),
                        None,
                    ),
                    QuerySection::new(
                        "a",
                        Save::all(),
                        SelectionKind::First,
                        TransitionId(1)..TransitionId(2),
                        Some(QuerySectionId(0)),
                    ),
                    QuerySection::new(
                        "a",
                        Save::none(),
                        SelectionKind::All,
                        TransitionId(2)..TransitionId(3),
                        Some(QuerySectionId(1)),
                    ),
                ]
                .into_boxed_slice(),
                vec![
                    vec![TransitionId(0)..TransitionId(1)].into_boxed_slice(),
                    vec![TransitionId(1)..TransitionId(2)].into_boxed_slice(),
                    vec![TransitionId(2)..TransitionId(3)].into_boxed_slice(),
                ]
                .into_boxed_slice(),
            )
        );
    }

    #[test]
    fn lazy_query_accepts_selector_lists_with_engine_support() {
        let result = unsafe { LazyQuery::all("div, span", Save::none()).try_to_query() };

        assert!(result.is_ok());
    }

    #[test]
    fn lazy_query_accepts_structural_selectors_with_engine_support() {
        let result = unsafe { LazyQuery::all("li:nth-child(2)", Save::none()).try_to_query() };

        assert!(result.is_ok());
    }

    const NESTING_ERROR: &str = "selector nesting exceeds the maximum depth";

    fn nested_is(depth: usize) -> String {
        format!("{}div{}", ":is(".repeat(depth), ")".repeat(depth))
    }

    #[test]
    fn lazy_construction_enforces_the_selector_nesting_budget() {
        let at_limit = nested_is(crate::MAX_SELECTOR_NESTING_DEPTH);
        if let Err(error) =
            unsafe { LazyQuery::all(at_limit.as_str(), Save::none()).try_to_query() }
        {
            assert_ne!(error.message(), NESTING_ERROR);
        }

        for depth in [crate::MAX_SELECTOR_NESTING_DEPTH + 1, 10_000] {
            let selector = nested_is(depth);
            let error = unsafe { LazyQuery::all(selector.as_str(), Save::none()).try_to_query() }
                .err()
                .unwrap();
            assert_eq!(error.message(), NESTING_ERROR, "depth {depth}");

            let error = unsafe {
                LazyQuery::all("main", Save::none())
                    .all(selector.as_str(), Save::none())
                    .try_to_query()
            }
            .err()
            .unwrap();
            assert_eq!(error.message(), NESTING_ERROR, "nested depth {depth}");
        }
    }

    #[test]
    fn try_to_query_reads_each_source_once() {
        use std::cell::Cell;
        use std::rc::Rc;

        struct ShiftingSource {
            first: &'static str,
            second: &'static str,
            calls: Rc<Cell<usize>>,
        }

        impl AsRef<str> for ShiftingSource {
            fn as_ref(&self) -> &str {
                let call = self.calls.get();
                self.calls.set(call + 1);
                if call == 0 { self.first } else { self.second }
            }
        }

        let first_calls = Rc::new(Cell::new(0));
        let second_calls = Rc::new(Cell::new(0));
        let long = "div.a.b.c.d.e.f.g.h.i.j.k.l.m.n.o.p";
        let q = LazyQuery::all(
            ShiftingSource {
                first: "div",
                second: long,
                calls: Rc::clone(&first_calls),
            },
            Save::none(),
        )
        .all(
            ShiftingSource {
                first: "span",
                second: long,
                calls: Rc::clone(&second_calls),
            },
            Save::none(),
        );

        let (tape, query) = unsafe { q.try_to_query() }.unwrap();

        assert_eq!(first_calls.get(), 1);
        assert_eq!(second_calls.get(), 1);
        assert_eq!(*tape, b"divspan");
        assert_eq!(query.queries[0].source, "div");
        assert_eq!(query.queries[1].source, "span");
        let range = tape.as_ptr_range();
        assert!(range.contains(&query.queries[0].source.as_ptr()));
        assert!(range.contains(&query.queries[1].source.as_ptr()));
    }
}
