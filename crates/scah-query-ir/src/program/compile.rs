//! [`Program::compile`], as a sequence of passes over the program's tables.

use super::{
    AttributeMask, ChildLinks, LaneSource, NO_LANE, NO_NAME, Program, ProgramFeatures,
    SECTION_MASK_COUNT, STEP_MASK_COUNT, SectionIndex, SectionInfo, SectionMask, StepInfo,
    StepMask, StepPlan, bits, lowercase_packed, packed_name, structural_filters, visit_structural,
};
use crate::query::compiler::{
    PredicateMetadata, QuerySection, QuerySectionId, QuerySpec, SelectionKind, Transition,
    ascii_case_insensitive_hash,
};
use crate::query::selector::{Combinator, StructuralPredicate};
use scah_html::TagId;
use std::ops::Range;

impl<'q> Program<'q> {
    /// Compile every query of a parse into one program.
    ///
    /// Steps and sections are numbered in query order, so results keep the
    /// order of the `queries` slice.
    pub fn compile<Q: QuerySpec<'q>>(queries: &'q [Q]) -> Self {
        let mut tables = Tables::new(queries);
        for query in queries {
            tables.add_query(query);
        }
        tables.finish_features();
        tables.mark_read_steps();
        tables.link_sections();
        tables.mark_child_entries();
        let names = tables.add_type_names();
        tables.finish(names)
    }
}

/// Where each kind of mask starts in the mask arena.
#[derive(Debug, Clone, Copy)]
struct Layout {
    words: usize,
    section_masks_start: usize,
    name_masks_start: usize,
}

impl Layout {
    fn step_row(self, mask: StepMask) -> Range<usize> {
        let start = mask as usize * self.words;
        start..start + self.words
    }

    fn section_row(self, section: usize, mask: SectionMask) -> Range<usize> {
        let start =
            self.section_masks_start + (section * SECTION_MASK_COUNT + mask as usize) * self.words;
        start..start + self.words
    }

    fn name_row(self, entry: usize) -> Range<usize> {
        let start = self.name_masks_start + entry * self.words;
        start..start + self.words
    }
}

/// The program's tables while they are being built.
struct Tables<'q> {
    layout: Layout,
    transitions: Vec<&'q Transition<'q>>,
    step_sections: Vec<SectionIndex>,
    masks: Vec<u64>,
    sections: Vec<SectionInfo<'q>>,
    roots: Vec<SectionIndex>,
    /// Every section's children, then the root sections.
    links: Vec<SectionIndex>,
    roots_start: usize,
    claim_words: usize,
    features: ProgramFeatures,
}

impl<'q> Tables<'q> {
    fn new<Q: QuerySpec<'q>>(queries: &'q [Q]) -> Self {
        let step_count: usize = queries.iter().map(|query| query.states().len()).sum();
        let section_count: usize = queries.iter().map(|query| query.queries().len()).sum();
        let words = bits::words_for(step_count);
        let section_masks_start = STEP_MASK_COUNT * words;
        let name_masks_start = section_masks_start + SECTION_MASK_COUNT * words * section_count;
        Self {
            layout: Layout {
                words,
                section_masks_start,
                name_masks_start,
            },
            transitions: Vec::with_capacity(step_count),
            step_sections: Vec::with_capacity(step_count),
            masks: vec![0; name_masks_start],
            sections: Vec::with_capacity(section_count),
            roots: Vec::new(),
            links: Vec::new(),
            roots_start: 0,
            claim_words: 1,
            features: ProgramFeatures::default(),
        }
    }

    fn set_step(&mut self, mask: StepMask, step: usize) {
        bits::set(&mut self.masks[self.layout.step_row(mask)], step);
    }

    fn set_section(&mut self, section: usize, mask: SectionMask, step: usize) {
        bits::set(
            &mut self.masks[self.layout.section_row(section, mask)],
            step,
        );
    }

    /// Number the steps and sections of `query`, and mark each step in the
    /// masks that follow from its own selector: how it is entered, whether it
    /// saves, and whether it needs more than a name check.
    fn add_query<Q: QuerySpec<'q>>(&mut self, query: &'q Q) {
        let step_offset = self.transitions.len();
        let section_offset = self.sections.len();
        self.transitions.extend(query.states());
        self.step_sections
            .resize(self.transitions.len(), SectionIndex(0));
        for (local, spec) in query.queries().iter().enumerate() {
            let section = section_offset + local;
            let parent = spec
                .parent
                .map(|parent| SectionIndex((section_offset + parent.index()) as u32));
            let nested = parent.is_some();
            self.add_section(section, spec, parent);
            let alternatives = query.selection_ranges(QuerySectionId(local));
            self.features.has_selector_lists |= alternatives.len() > 1;
            for alternative in alternatives {
                let steps =
                    step_offset + alternative.start.index()..step_offset + alternative.end.index();
                for step in steps.clone() {
                    self.add_step(step, section, nested, steps.clone(), spec);
                }
            }
        }
    }

    /// Features that depend on every section.
    fn finish_features(&mut self) {
        let mut roots = self
            .sections
            .iter()
            .filter(|info| info.parent.is_none())
            .peekable();
        let has_roots = roots.peek().is_some();
        let every_root_first = roots.all(|root| root.spec.kind == SelectionKind::First);
        self.features.all_roots_first = has_roots && every_root_first;
        self.features.parses_attributes |= self.features.stores_attributes;
    }

    fn add_section(
        &mut self,
        section: usize,
        spec: &'q QuerySection<'q>,
        parent: Option<SectionIndex>,
    ) {
        self.sections.push(SectionInfo {
            spec,
            parent,
            children: ChildLinks::default(),
        });
        if parent.is_none() {
            self.roots.push(SectionIndex(section as u32));
        } else {
            self.features.has_scoped_sections = true;
        }
        self.features.text.raw_text |= spec.save.raw_text;
        self.features.text.text |= spec.save.text;
        self.features.stores_attributes |= spec.save.attributes;
    }

    /// Mark `step`, one step of the alternative `alternative` of `section`.
    fn add_step(
        &mut self,
        step: usize,
        section: usize,
        nested: bool,
        alternative: Range<usize>,
        spec: &QuerySection<'q>,
    ) {
        self.step_sections[step] = SectionIndex(section as u32);
        self.set_section(section, SectionMask::Steps, step);
        let transition = self.transitions[step];
        let is_entry_step = step == alternative.start;
        let is_save_step = step + 1 == alternative.end;
        if is_entry_step {
            match (nested, &transition.guard) {
                (false, Combinator::Descendant) => {
                    self.set_step(StepMask::RootEntryDescendant, step);
                }
                (false, Combinator::Child) => self.set_step(StepMask::RootEntryChild, step),
                (true, Combinator::Descendant) => {
                    self.set_section(section, SectionMask::EntryDescendant, step);
                }
                (true, Combinator::Child) => {
                    self.set_section(section, SectionMask::EntryChild, step);
                }
                // A first step relative to the document or a scope element
                // has no earlier sibling, and `|` is not modeled: such steps
                // never match.
                _ => {}
            }
        } else {
            match &transition.guard {
                Combinator::Descendant => self.set_step(StepMask::DescendantIn, step),
                Combinator::Child => self.set_step(StepMask::ChildIn, step),
                Combinator::NextSibling => {
                    self.features.has_siblings = true;
                    self.set_step(StepMask::AdjacentIn, step);
                }
                Combinator::SubsequentSibling => {
                    self.features.has_siblings = true;
                    self.set_step(StepMask::SiblingIn, step);
                }
                Combinator::Namespace => {}
            }
        }
        if nested {
            self.set_step(StepMask::Scoped, step);
        }
        if is_save_step {
            self.set_step(StepMask::Save, step);
            self.set_section(section, SectionMask::Save, step);
            if spec.save.attributes {
                self.set_step(StepMask::SaveAttributes, step);
            }
        }

        let predicate = transition.predicate();
        if !transition.metadata().local_name_only() {
            self.set_step(StepMask::Filter, step);
        }
        if predicate.name.is_none() {
            self.set_step(StepMask::Universal, step);
        }
        self.features.parses_attributes |= predicate.requires_attributes();
        self.features.has_structural |= predicate.requires_structural();
        let features = &mut self.features;
        visit_structural(predicate, &mut |structural| match structural {
            StructuralPredicate::FirstChild | StructuralPredicate::NthChild(_) => {
                features.needs_child_ordinals = true;
            }
            StructuralPredicate::FirstOfType | StructuralPredicate::NthOfType(_) => {
                features.needs_type_ordinals = true;
            }
            StructuralPredicate::NthChildOf(_, _) => {
                features.needs_filtered_ordinals = true;
            }
            StructuralPredicate::Root | StructuralPredicate::Scope => {}
        });
    }

    /// Mark the steps a later step reads, from the incoming-combinator masks:
    /// a step followed by `>`, `+` or `~` is read by a child or sibling, and
    /// one followed by ` ` by descendants.
    fn mark_read_steps(&mut self) {
        let layout = self.layout;
        let masks = &mut self.masks;
        for word in 0..layout.words {
            let read_by = |masks: &[u64], mask: StepMask| {
                bits::shifted_down_word(&masks[layout.step_row(mask)], word)
            };
            let child_read = read_by(masks, StepMask::ChildIn)
                | read_by(masks, StepMask::AdjacentIn)
                | read_by(masks, StepMask::SiblingIn);
            let descendant_read = read_by(masks, StepMask::DescendantIn);
            masks[layout.step_row(StepMask::ChildRead)][word] = child_read;
            masks[layout.step_row(StepMask::DescendantRead)][word] = descendant_read;
            masks[layout.step_row(StepMask::RedundantIfInherited)][word] = descendant_read
                & !child_read
                & !masks[layout.step_row(StepMask::Save)][word]
                & !masks[layout.step_row(StepMask::Scoped)][word];
        }
    }

    /// List each section's children, then the root sections, in one list.
    fn link_sections(&mut self) {
        self.links.reserve(self.sections.len() + self.roots.len());
        for index in 0..self.sections.len() {
            let start = self.links.len() as u32;
            let parent = Some(SectionIndex(index as u32));
            for (child, section) in self.sections.iter().enumerate() {
                if section.parent == parent {
                    self.links.push(SectionIndex(child as u32));
                }
            }
            let end = self.links.len() as u32;
            let children = ChildLinks { start, end };
            self.sections[index].children = children;
            let child_count = children.range().len();
            self.claim_words = self.claim_words.max(bits::words_for(child_count));
        }
        self.roots_start = self.links.len();
        self.links.append(&mut self.roots);
    }

    /// What each section's open scopes enable: its children's entry steps.
    fn mark_child_entries(&mut self) {
        let layout = self.layout;
        for (section, info) in self.sections.iter().enumerate() {
            for &child in &self.links[info.children.range()] {
                for (entry, union) in [
                    (
                        SectionMask::EntryDescendant,
                        SectionMask::ChildEntryDescendant,
                    ),
                    (SectionMask::EntryChild, SectionMask::ChildEntryChild),
                ] {
                    let source = layout.section_row(child.index(), entry);
                    let target = layout.section_row(section, union);
                    for word in 0..layout.words {
                        self.masks[target.start + word] |= self.masks[source.start + word];
                    }
                }
            }
        }
    }

    /// Collect the type names of the steps, growing the mask arena by one
    /// name mask per distinct name.
    fn add_type_names(&mut self) -> TypeNames<'q> {
        let layout = self.layout;
        let mut strings: Vec<&'q str> = Vec::new();
        for (step, transition) in self.transitions.iter().enumerate() {
            let Some(name) = transition.predicate().name else {
                continue;
            };
            let entry = match strings
                .iter()
                .position(|existing| existing.eq_ignore_ascii_case(name))
            {
                Some(entry) => entry,
                None => {
                    strings.push(name);
                    self.masks.resize(self.masks.len() + layout.words, 0);
                    strings.len() - 1
                }
            };
            bits::set(&mut self.masks[layout.name_row(entry)], step);
        }

        let mut keys = Vec::new();
        let mut hashed = Vec::new();
        for (entry, name) in strings.iter().enumerate() {
            match packed_name(name.as_bytes()) {
                Some(key) => keys.push((lowercase_packed(key), entry as u32)),
                None => hashed.push((ascii_case_insensitive_hash(name), entry as u32)),
            }
        }
        keys.sort_unstable();
        hashed.sort_unstable();
        let hashes_start = keys.len();
        keys.extend(hashed);
        let lengths = strings
            .iter()
            .fold(0, |lengths, name| lengths | (1 << name.len().min(63)));
        let mut tags = [NO_NAME; TagId::COUNT];
        for (entry, name) in strings.iter().enumerate() {
            let tag = TagId::of(name);
            if tag.is_known() {
                tags[tag.index()] = entry as u32;
            }
        }
        TypeNames {
            strings,
            keys,
            hashes_start,
            lengths,
            tags,
        }
    }

    /// Plan each step and assemble the program. Attribute names are added
    /// after the type names, as the steps and then the filters ask for them.
    fn finish(self, names: TypeNames<'q>) -> Program<'q> {
        let TypeNames {
            mut strings,
            keys,
            hashes_start,
            lengths,
            tags,
        } = names;
        let layout = self.layout;
        let attributes_start = strings.len();
        let mut lane_count = 0;
        let mut steps = Vec::with_capacity(self.transitions.len());
        for (step, &transition) in self.transitions.iter().enumerate() {
            let mut interest =
                attribute_mask(transition.metadata(), &mut strings, attributes_start);
            if bits::contains(&self.masks[layout.step_row(StepMask::SaveAttributes)], step) {
                interest.flags |= AttributeMask::ALL;
            }
            let lane = if self.is_scoped(step) {
                let lane = lane_count as u32;
                lane_count += 1;
                lane
            } else {
                NO_LANE
            };
            let lane_source = self.lane_source(step);
            steps.push(StepInfo {
                transition,
                plan: self.plan(step, lane, lane_source),
                interest,
            });
        }

        let mut filter_interest = AttributeMask::default();
        for filter in structural_filters(&self.transitions) {
            for predicate in filter.as_slice() {
                let metadata = PredicateMetadata::compile(predicate);
                let interest = attribute_mask(&metadata, &mut strings, attributes_start);
                filter_interest = filter_interest.union(interest);
            }
        }

        Program {
            words: layout.words,
            steps: steps.into_boxed_slice(),
            sections: self.sections.into_boxed_slice(),
            links: self.links.into_boxed_slice(),
            roots_start: self.roots_start,
            masks: self.masks.into_boxed_slice(),
            section_masks_start: layout.section_masks_start,
            name_masks_start: layout.name_masks_start,
            strings: strings.into_boxed_slice(),
            attributes_start,
            name_keys: keys.into_boxed_slice(),
            hashes_start,
            name_lengths: lengths,
            tag_names: tags,
            filter_interest,
            lane_count,
            claim_words: self.claim_words,
            features: self.features,
        }
    }

    /// Whether `step` belongs to a nested section, and so has a lane.
    fn is_scoped(&self, step: usize) -> bool {
        let section = self.step_sections[step];
        self.sections[section.index()].parent.is_some()
    }

    /// Where the lane of `step` comes from; root-section steps have none.
    fn lane_source(&self, step: usize) -> LaneSource {
        if !self.is_scoped(step) {
            return LaneSource::Never;
        }
        let section = self.step_sections[step];
        let layout = self.layout;
        let in_step_mask =
            |mask: StepMask| bits::contains(&self.masks[layout.step_row(mask)], step);
        let in_section_mask = |mask: SectionMask| {
            bits::contains(&self.masks[layout.section_row(section.index(), mask)], step)
        };
        if in_section_mask(SectionMask::EntryDescendant) {
            LaneSource::EntryDescendant
        } else if in_section_mask(SectionMask::EntryChild) {
            LaneSource::EntryChild
        } else if in_step_mask(StepMask::DescendantIn) {
            LaneSource::Descendant
        } else if in_step_mask(StepMask::ChildIn) {
            LaneSource::Child
        } else if in_step_mask(StepMask::AdjacentIn) {
            LaneSource::Adjacent
        } else if in_step_mask(StepMask::SiblingIn) {
            LaneSource::Sibling
        } else {
            LaneSource::Never
        }
    }

    fn children(&self, section: SectionIndex) -> &[SectionIndex] {
        &self.links[self.sections[section.index()].children.range()]
    }

    fn plan(&self, step: usize, lane: u32, lane_source: LaneSource) -> StepPlan {
        let section = self.step_sections[step];
        let info = &self.sections[section.index()];
        let child = info.parent.map_or(0, |parent| {
            self.children(parent)
                .iter()
                .position(|&child| child == section)
                .expect("nested section is a child of its parent") as u32
        });
        StepPlan {
            section,
            lane,
            lane_source,
            child,
            root: info.parent.is_none(),
            first: info.spec.kind == SelectionKind::First,
            has_children: !info.children.is_empty(),
        }
    }
}

/// Type-selector names, and how to find a tag's entry among them.
struct TypeNames<'q> {
    /// Distinct names, compared ASCII case-insensitively.
    strings: Vec<&'q str>,
    /// Packed keys of short names, sorted, then hashes of long ones; each
    /// with its index into `strings`.
    keys: Vec<(u64, u32)>,
    hashes_start: usize,
    /// Bit `n` is set when some name is `n` bytes long.
    lengths: u64,
    /// Entry of each known tag, or [`NO_NAME`].
    tags: [u32; TagId::COUNT],
}

/// Map predicate metadata onto the attribute names at `strings[start..]`,
/// adding names as needed.
fn attribute_mask<'q>(
    metadata: &PredicateMetadata<'q>,
    strings: &mut Vec<&'q str>,
    start: usize,
) -> AttributeMask {
    let mut mask = AttributeMask::default();
    if metadata.needs_id() {
        mask.flags |= AttributeMask::ID;
    }
    if metadata.needs_class() {
        mask.flags |= AttributeMask::CLASS;
    }
    for &name in metadata.attribute_names() {
        let index = match strings[start..]
            .iter()
            .position(|known| known.eq_ignore_ascii_case(name))
        {
            Some(index) => index,
            None => {
                strings.push(name);
                strings.len() - start - 1
            }
        };
        let fits_in_keys = index < 64;
        if fits_in_keys {
            mask.keys |= 1 << index;
        } else {
            mask.flags |= AttributeMask::ALL;
        }
    }
    mask
}
