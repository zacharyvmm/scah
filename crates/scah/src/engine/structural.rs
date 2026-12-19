//! Structural context for `:nth-child()` and related pseudo-classes.

use crate::XHtmlElement;
use scah_html::AttributeMask;
use scah_query_ir::{LocalSelectorList, Program, StructuralMatchContext};
use smallvec::SmallVec;

/// How many children of one element have the tag `name`.
struct TypeCount<'html> {
    name: &'html str,
    count: u32,
}

type TypeCounts<'html> = SmallVec<[TypeCount<'html>; 4]>;

/// The children matching the selector list of an `:nth-child(An+B of S)`,
/// counted per open element.
struct OrdinalFilter<'query> {
    selectors: &'query LocalSelectorList<'query>,
    counts: Vec<u32>,
}

impl<'query> OrdinalFilter<'query> {
    /// Count `element` among its parent's children if it matches, and
    /// return its 1-based index among them.
    fn next_index(&mut self, element: &XHtmlElement<'_>) -> Option<u32> {
        let matches = self
            .selectors
            .as_slice()
            .iter()
            .any(|predicate| predicate.matches_local_element_unchecked(element));
        if !matches {
            return None;
        }
        let parent_count = self.counts.last_mut().expect("filter parent count");
        *parent_count = parent_count.saturating_add(1);
        Some(*parent_count)
    }
}

/// Whether an opened element gets counters for its own children.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Children {
    Counted,
    /// A void element, which has no children.
    Childless,
}

/// Sibling counters for structural pseudo-classes (`:nth-child`,
/// `:nth-of-type`, `:first-child`, ...), kept per open element.
pub(crate) struct StructuralState<'html, 'query> {
    child_counts: Option<Vec<u32>>,
    type_counts: Option<Vec<TypeCounts<'html>>>,
    tracked_type_names: Option<Vec<&'query str>>,
    filters: Vec<OrdinalFilter<'query>>,
    /// Attributes the `of S` filters read.
    pub(crate) attribute_interest: AttributeMask,
    root_seen: bool,
}

impl<'html, 'query> StructuralState<'html, 'query> {
    pub(crate) fn new(program: &Program<'query>) -> Self {
        let features = program.features();
        let filters: Vec<_> = program
            .structural_filters()
            .into_iter()
            // Filter lists are evaluated without a structural context. The
            // selector parser rejects structural pseudo-classes inside `of S`,
            // but hand-built predicates can still contain them. Leaving such a
            // filter uncounted makes its ordinal fail closed instead of
            // counting siblings that do not match.
            .filter(|filter| {
                !filter
                    .as_slice()
                    .iter()
                    .any(|predicate| predicate.requires_structural())
            })
            .collect();
        Self {
            // Keep a virtual document parent so fragment roots participate in
            // ordinal selectors consistently.
            child_counts: features.needs_child_ordinals.then(|| vec![0]),
            type_counts: features.needs_type_ordinals.then(|| vec![SmallVec::new()]),
            tracked_type_names: features
                .needs_type_ordinals
                .then(|| program.type_ordinal_names())
                .flatten(),
            filters: filters
                .into_iter()
                .map(|selectors| OrdinalFilter {
                    selectors,
                    counts: vec![0],
                })
                .collect(),
            attribute_interest: program.filter_interest(),
            root_seen: false,
        }
    }

    /// Count the element being opened among its siblings.
    pub(crate) fn open(
        &mut self,
        element: &XHtmlElement<'html>,
        children: Children,
    ) -> StructuralMatchContext<'query> {
        let is_document_root = !self.root_seen;
        self.root_seen = true;
        let child_index = self.next_child_index();
        let type_index = self.next_type_index(element.name);
        let mut filtered_child_indices = SmallVec::new();
        for filter in &mut self.filters {
            if let Some(index) = filter.next_index(element) {
                filtered_child_indices.push((filter.selectors, index));
            }
        }
        if children == Children::Counted {
            self.open_child_counters();
        }
        StructuralMatchContext {
            child_index,
            type_index,
            filtered_child_indices,
            is_document_root,
            is_scope_root: is_document_root,
        }
    }

    fn next_child_index(&mut self) -> u32 {
        let Some(levels) = &mut self.child_counts else {
            return 0;
        };
        let Some(count) = levels.last_mut() else {
            return 1;
        };
        *count = count.saturating_add(1);
        *count
    }

    fn next_type_index(&mut self, name: &'html str) -> u32 {
        let tracks_type = self.tracked_type_names.as_ref().is_none_or(|names| {
            names
                .iter()
                .any(|tracked| tracked.eq_ignore_ascii_case(name))
        });
        let Some(levels) = &mut self.type_counts else {
            return 0;
        };
        if !tracks_type {
            return 0;
        }
        let Some(siblings) = levels.last_mut() else {
            return 1;
        };
        let same_type = siblings
            .iter_mut()
            .find(|sibling| sibling.name.eq_ignore_ascii_case(name));
        match same_type {
            Some(sibling) => {
                sibling.count = sibling.count.saturating_add(1);
                sibling.count
            }
            None => {
                siblings.push(TypeCount { name, count: 1 });
                1
            }
        }
    }

    fn open_child_counters(&mut self) {
        if let Some(levels) = &mut self.child_counts {
            levels.push(0);
        }
        if let Some(levels) = &mut self.type_counts {
            levels.push(SmallVec::new());
        }
        for filter in &mut self.filters {
            filter.counts.push(0);
        }
    }

    pub(crate) fn close(&mut self) {
        if let Some(levels) = &mut self.child_counts {
            levels.pop();
        }
        if let Some(levels) = &mut self.type_counts {
            levels.pop();
        }
        for filter in &mut self.filters {
            filter.counts.pop();
        }
    }
}
