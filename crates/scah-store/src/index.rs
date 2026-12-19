use std::ops::Range;

use crate::{ElementId, Section, Store, capacity_bytes};

/// A query section as the store sees it: enough to resolve lookups.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StoreSection<'query> {
    pub(crate) selector: &'query str,
    /// The section this one is nested in, if any.
    pub(crate) parent: Option<u32>,
    /// Position among its parent's nested sections, or among the root
    /// sections: the result slot it fills in each parent group.
    pub(crate) slot: u32,
    /// This section's nested sections, as a range of `Store::children`.
    pub(crate) children: Range<u32>,
}

impl StoreSection<'_> {
    /// [`StoreSection::children`], to index `Store::children` with.
    #[inline]
    pub(crate) fn child_indexes(&self) -> Range<usize> {
        self.children.start as usize..self.children.end as usize
    }
}

/// A save of `row` under the parent group `group`: 0 for the document,
/// `r + 1` for row `r`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Edge {
    pub(crate) group: u32,
    pub(crate) row: u32,
}

/// Each parent's results, built by
/// [`StoreBuilder::finish`](crate::StoreBuilder::finish) from the edges a
/// parse records.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct ResultIndex {
    /// Every save, in document order. Not recorded when every section is a
    /// root: then every row is a document result.
    pub(crate) edges: Vec<Edge>,
    /// Group `g` owns one result slot per section it can hold results of
    /// (the roots for the document, the row section's nested sections
    /// otherwise), starting at slot `slot_starts[g]`.
    pub(crate) slot_starts: Vec<u32>,
    /// Results of slot `s` are `results[slot_offsets[s]..slot_offsets[s + 1]]`,
    /// in document order.
    pub(crate) slot_offsets: Vec<u32>,
    pub(crate) results: Vec<ElementId>,
}

impl ResultIndex {
    pub(crate) fn clear(&mut self) {
        self.edges.clear();
        self.slot_starts.clear();
        self.slot_offsets.clear();
        self.results.clear();
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        capacity_bytes(&self.edges)
            + capacity_bytes(&self.slot_starts)
            + capacity_bytes(&self.slot_offsets)
            + capacity_bytes(&self.results)
    }
}

impl<'html, 'query: 'html> Store<'html, 'query> {
    /// Record the tree of `sections`: each section's slot among its
    /// siblings, its nested sections, and the root sections, all in the
    /// order they have in `sections`.
    ///
    /// # Panics
    ///
    /// If a section's parent is not an index of `sections`.
    pub(crate) fn set_section_tree(&mut self, sections: &[Section<'query>]) {
        let count = sections.len();
        // The nested sections of section `s` are
        // `children[starts[s]..starts[s + 1]]`.
        let mut starts = vec![0; count + 1];
        for section in sections {
            if let Some(parent) = section.parent {
                starts[parent as usize + 1] += 1;
            }
        }
        Store::prefix_sum(&mut starts);
        let mut next = starts.clone();
        let mut children = vec![0; starts[count] as usize];
        let mut roots = Vec::new();
        let mut table = Vec::with_capacity(count);
        for (index, section) in sections.iter().enumerate() {
            // A section's result slot is its position among its siblings.
            let slot = match section.parent {
                Some(parent) => {
                    let parent = parent as usize;
                    children[next[parent] as usize] = index as u32;
                    next[parent] += 1;
                    next[parent] - 1 - starts[parent]
                }
                None => {
                    roots.push(index as u32);
                    roots.len() as u32 - 1
                }
            };
            table.push(StoreSection {
                selector: section.selector,
                parent: section.parent,
                slot,
                children: starts[index]..starts[index + 1],
            });
        }
        self.sections = table.into();
        self.roots = roots.into();
        self.children = children.into();
        self.record_edges = sections.iter().any(|section| section.parent.is_some());
    }

    /// Nested sections of the section that saved `row`.
    #[inline]
    pub(crate) fn child_sections(&self, row: ElementId) -> &[u32] {
        let section = &self.sections[self.columns.rows[row.index()].section as usize];
        &self.children[section.child_indexes()]
    }

    /// Results of `slot`, which may be empty, or `None` when there is no
    /// such slot.
    #[inline]
    pub(crate) fn slot_results(&self, slot: usize) -> Option<&[ElementId]> {
        let start = *self.index.slot_offsets.get(slot)? as usize;
        let end = *self.index.slot_offsets.get(slot + 1)? as usize;
        self.index.results.get(start..end)
    }

    /// Build the result index: assign every group its slots, then place
    /// each saved edge in its slot, keeping document order (one stable
    /// counting sort).
    pub(crate) fn build_index(&mut self) {
        self.index.slot_starts.reserve(self.len() + 2);
        self.index.slot_starts.extend([0, self.roots.len() as u32]);
        if self.record_edges {
            let mut next = self.roots.len() as u32;
            for row in &self.columns.rows {
                let nested = &self.sections[row.section as usize].children;
                next += nested.end - nested.start;
                self.index.slot_starts.push(next);
            }
        }
        let slots = *self.index.slot_starts.last().unwrap_or(&0) as usize;
        self.index.slot_offsets.resize(slots + 1, 0);

        if !self.record_edges {
            // Every row is a document result in its section's root slot.
            let rows = self.len() as u32;
            if self.roots.len() == 1 {
                self.index.slot_offsets[1] = rows;
                self.index.results.extend((0..rows).map(ElementId));
                return;
            }
            let slot_of =
                |row: u32| self.sections[self.columns.rows[row as usize].section as usize].slot;
            for row in 0..rows {
                self.index.slot_offsets[slot_of(row) as usize + 1] += 1;
            }
            Self::prefix_sum(&mut self.index.slot_offsets);
            if (1..rows).all(|row| slot_of(row - 1) <= slot_of(row)) {
                self.index.results.extend((0..rows).map(ElementId));
                return;
            }
            let mut next = self.index.slot_offsets.clone();
            self.index.results.resize(rows as usize, ElementId(0));
            for row in 0..rows {
                let slot = &mut next[slot_of(row) as usize];
                self.index.results[*slot as usize] = ElementId(row);
                *slot += 1;
            }
            return;
        }

        let edges = std::mem::take(&mut self.index.edges);
        let slot_of = |edge: &Edge| {
            let section = self.columns.rows[edge.row as usize].section as usize;
            self.index.slot_starts[edge.group as usize] + self.sections[section].slot
        };
        let mut sorted = true;
        let mut previous = 0;
        for edge in &edges {
            let slot = slot_of(edge);
            sorted &= previous <= slot;
            previous = slot;
            self.index.slot_offsets[slot as usize + 1] += 1;
        }
        Self::prefix_sum(&mut self.index.slot_offsets);
        if sorted {
            let rows = edges.iter().map(|edge| ElementId(edge.row));
            self.index.results.extend(rows);
            return;
        }
        let mut next = self.index.slot_offsets.clone();
        self.index.results.resize(edges.len(), ElementId(0));
        for edge in &edges {
            let slot = &mut next[slot_of(edge) as usize];
            self.index.results[*slot as usize] = ElementId(edge.row);
            *slot += 1;
        }
    }

    fn prefix_sum(counts: &mut [u32]) {
        for index in 1..counts.len() {
            counts[index] += counts[index - 1];
        }
    }
}
