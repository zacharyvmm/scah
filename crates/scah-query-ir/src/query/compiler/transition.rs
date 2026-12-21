use crate::query::compiler::SelectorParseError;
use crate::query::selector::{
    self, Combinator, CompoundPosition, ElementPredicate, LocalLogicalPredicate,
    MAX_SELECTOR_NESTING_DEPTH, StructuralPredicate, is_css_whitespace_char, next_step,
    require_modeled_syntax,
};
use scah_html::Reader;

#[inline]
pub const fn ascii_case_insensitive_hash(value: &str) -> u64 {
    let bytes = value.as_bytes();
    let mut index = 0;
    let mut hash = 0xcbf2_9ce4_8422_2325;
    while index < bytes.len() {
        let byte = bytes[index];
        let lower = if byte >= b'A' && byte <= b'Z' {
            byte + (b'a' - b'A')
        } else {
            byte
        };
        hash = (hash ^ lower as u64).wrapping_mul(0x0000_0100_0000_01b3);
        index += 1;
    }
    hash
}

/// Where a selector list is matched, which decides what `:scope` and a
/// leading sibling combinator mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SelectorScope {
    /// A root query, matched against the whole document.
    Document,
    /// A child query, matched only inside its parent's match, which is the
    /// `:scope` element.
    Nested,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum AttributeNames<'query> {
    Static(&'query [&'query str]),
    Owned(Box<[&'query str]>),
}

impl<'query> AttributeNames<'query> {
    pub const fn from_static(names: &'query [&'query str]) -> Self {
        Self::Static(names)
    }

    pub const fn as_slice(&self) -> &[&'query str] {
        match self {
            Self::Static(names) => names,
            Self::Owned(names) => names,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct PredicateMetadata<'query> {
    name: Option<&'query str>,
    name_hash: u64,
    needs_id: bool,
    needs_class: bool,
    local_name_only: bool,
    attribute_names: AttributeNames<'query>,
}

impl<'query> PredicateMetadata<'query> {
    pub fn compile(predicate: &ElementPredicate<'query>) -> Self {
        let name = predicate.name;
        let mut attribute_names = Vec::new();
        let mut needs_id = false;
        let mut needs_class = false;
        collect_metadata(
            predicate,
            &mut attribute_names,
            &mut needs_id,
            &mut needs_class,
        );
        needs_id |= predicate_needs_id(predicate);
        needs_class |= predicate_needs_class(predicate);

        Self {
            name,
            name_hash: name.map_or(0, ascii_case_insensitive_hash),
            needs_id,
            needs_class,
            local_name_only: predicate.id.is_none()
                && predicate.classes.as_slice().is_empty()
                && predicate.attributes.as_slice().is_empty()
                && predicate.logical.as_slice().is_empty()
                && predicate.structural.as_slice().is_empty(),
            attribute_names: AttributeNames::Owned(attribute_names.into_boxed_slice()),
        }
    }

    #[doc(hidden)]
    pub const fn new_const(
        name: Option<&'query str>,
        needs_id: bool,
        needs_class: bool,
        local_name_only: bool,
        attribute_names: AttributeNames<'query>,
    ) -> Self {
        Self {
            name,
            name_hash: match name {
                Some(name) => ascii_case_insensitive_hash(name),
                None => 0,
            },
            needs_id,
            needs_class,
            local_name_only,
            attribute_names,
        }
    }

    const fn matches_predicate(&self, predicate: &ElementPredicate<'query>) -> bool {
        let names_match = match (self.name, predicate.name) {
            (Some(metadata_name), Some(predicate_name)) => {
                const_ascii_case_insensitive_eq(metadata_name, predicate_name)
            }
            (None, None) => true,
            _ => false,
        };
        let predicate_name_hash = match predicate.name {
            Some(name) => ascii_case_insensitive_hash(name),
            None => 0,
        };
        if !names_match || self.name_hash != predicate_name_hash {
            return false;
        }

        let needs_id = predicate_needs_id(predicate);
        let needs_class = predicate_needs_class(predicate);
        if self.needs_id != needs_id || self.needs_class != needs_class {
            return false;
        }
        let local_name_only = predicate.id.is_none()
            && predicate.classes.as_slice().is_empty()
            && predicate.attributes.as_slice().is_empty()
            && predicate.logical.as_slice().is_empty()
            && predicate.structural.as_slice().is_empty();
        if self.local_name_only != local_name_only {
            return false;
        }

        let metadata_names = self.attribute_names.as_slice();
        let mut metadata_index = 0;
        metadata_matches_predicate(predicate, metadata_names, &mut metadata_index)
            && metadata_index == metadata_names.len()
    }

    #[inline]
    pub fn matches_name(&self, name: &str, name_hash: u64) -> bool {
        self.name.is_none_or(|expected| {
            expected.len() == name.len()
                && self.name_hash == name_hash
                && expected.eq_ignore_ascii_case(name)
        })
    }

    #[inline]
    pub fn needs_id(&self) -> bool {
        self.needs_id
    }

    #[inline]
    pub fn needs_class(&self) -> bool {
        self.needs_class
    }

    #[inline]
    pub fn local_name_only(&self) -> bool {
        self.local_name_only
    }

    #[inline]
    pub fn attribute_names(&self) -> &[&'query str] {
        self.attribute_names.as_slice()
    }
}

fn collect_metadata<'query>(
    predicate: &ElementPredicate<'query>,
    attribute_names: &mut Vec<&'query str>,
    needs_id: &mut bool,
    needs_class: &mut bool,
) {
    *needs_id |= predicate.id.is_some();
    *needs_class |= !predicate.classes.as_slice().is_empty();
    for attribute in predicate.attributes.as_slice() {
        if attribute.name.eq_ignore_ascii_case("id") {
            *needs_id = true;
        } else if attribute.name.eq_ignore_ascii_case("class") {
            *needs_class = true;
        } else if !attribute_names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(attribute.name))
        {
            attribute_names.push(attribute.name);
        }
    }
    for structural in predicate.structural.as_slice() {
        if let crate::query::selector::StructuralPredicate::NthChildOf(_, filter) = structural {
            for local in filter.as_slice() {
                collect_metadata(local, attribute_names, needs_id, needs_class);
            }
        }
    }
    for logical in predicate.logical.as_slice() {
        let lists = match logical {
            crate::query::selector::LocalLogicalPredicate::Not(list)
            | crate::query::selector::LocalLogicalPredicate::Any(list) => list.as_slice(),
        };
        for local in lists {
            collect_metadata(local, attribute_names, needs_id, needs_class);
        }
    }
}

const fn predicate_needs_id(predicate: &ElementPredicate<'_>) -> bool {
    if predicate.id.is_some() || has_attribute_named(predicate.attributes.as_slice(), "id") {
        return true;
    }
    let structural = predicate.structural.as_slice();
    let mut structural_index = 0;
    while structural_index < structural.len() {
        if let crate::query::selector::StructuralPredicate::NthChildOf(_, filter) =
            &structural[structural_index]
        {
            let filters = filter.as_slice();
            let mut filter_index = 0;
            while filter_index < filters.len() {
                if predicate_needs_id(&filters[filter_index]) {
                    return true;
                }
                filter_index += 1;
            }
        }
        structural_index += 1;
    }
    let logical = predicate.logical.as_slice();
    let mut index = 0;
    while index < logical.len() {
        let lists = match &logical[index] {
            crate::query::selector::LocalLogicalPredicate::Not(list)
            | crate::query::selector::LocalLogicalPredicate::Any(list) => list.as_slice(),
        };
        let mut local = 0;
        while local < lists.len() {
            if predicate_needs_id(&lists[local]) {
                return true;
            }
            local += 1;
        }
        index += 1;
    }
    false
}

const fn predicate_needs_class(predicate: &ElementPredicate<'_>) -> bool {
    if !predicate.classes.as_slice().is_empty()
        || has_attribute_named(predicate.attributes.as_slice(), "class")
    {
        return true;
    }
    let structural = predicate.structural.as_slice();
    let mut structural_index = 0;
    while structural_index < structural.len() {
        if let crate::query::selector::StructuralPredicate::NthChildOf(_, filter) =
            &structural[structural_index]
        {
            let filters = filter.as_slice();
            let mut filter_index = 0;
            while filter_index < filters.len() {
                if predicate_needs_class(&filters[filter_index]) {
                    return true;
                }
                filter_index += 1;
            }
        }
        structural_index += 1;
    }
    let logical = predicate.logical.as_slice();
    let mut index = 0;
    while index < logical.len() {
        let lists = match &logical[index] {
            crate::query::selector::LocalLogicalPredicate::Not(list)
            | crate::query::selector::LocalLogicalPredicate::Any(list) => list.as_slice(),
        };
        let mut local = 0;
        while local < lists.len() {
            if predicate_needs_class(&lists[local]) {
                return true;
            }
            local += 1;
        }
        index += 1;
    }
    false
}

const fn metadata_matches_predicate(
    predicate: &ElementPredicate<'_>,
    metadata_names: &[&str],
    metadata_index: &mut usize,
) -> bool {
    if !metadata_matches_attributes(
        predicate.attributes.as_slice(),
        metadata_names,
        metadata_index,
    ) {
        return false;
    }
    let structural = predicate.structural.as_slice();
    let mut structural_index = 0;
    while structural_index < structural.len() {
        if let crate::query::selector::StructuralPredicate::NthChildOf(_, filter) =
            &structural[structural_index]
        {
            let filters = filter.as_slice();
            let mut filter_index = 0;
            while filter_index < filters.len() {
                if !metadata_matches_predicate(
                    &filters[filter_index],
                    metadata_names,
                    metadata_index,
                ) {
                    return false;
                }
                filter_index += 1;
            }
        }
        structural_index += 1;
    }
    let logical = predicate.logical.as_slice();
    let mut index = 0;
    while index < logical.len() {
        let lists = match &logical[index] {
            crate::query::selector::LocalLogicalPredicate::Not(list)
            | crate::query::selector::LocalLogicalPredicate::Any(list) => list.as_slice(),
        };
        let mut local = 0;
        while local < lists.len() {
            if !metadata_matches_predicate(&lists[local], metadata_names, metadata_index) {
                return false;
            }
            local += 1;
        }
        index += 1;
    }
    true
}

const fn metadata_matches_attributes(
    attributes: &[crate::query::selector::AttributeSelection<'_>],
    metadata_names: &[&str],
    metadata_index: &mut usize,
) -> bool {
    let mut attribute_index = 0;
    while attribute_index < attributes.len() {
        let attribute_name = attributes[attribute_index].name;
        if !is_metadata_attribute(attribute_name) {
            if *metadata_index < metadata_names.len()
                && const_ascii_case_insensitive_eq(metadata_names[*metadata_index], attribute_name)
            {
                *metadata_index += 1;
            } else {
                let mut previous_index = 0;
                let mut found = false;
                while previous_index < *metadata_index {
                    if const_ascii_case_insensitive_eq(
                        metadata_names[previous_index],
                        attribute_name,
                    ) {
                        found = true;
                        break;
                    }
                    previous_index += 1;
                }
                if !found {
                    return false;
                }
            }
        }
        attribute_index += 1;
    }
    true
}

#[derive(PartialEq, Debug, Clone)]
pub struct Transition<'query> {
    pub guard: Combinator,
    predicate: ElementPredicate<'query>,
    metadata: PredicateMetadata<'query>,
}

/// Rejects predicate graphs the selector parser never produces because the
/// streaming engine cannot evaluate them.
fn validate_predicate(
    predicate: &ElementPredicate<'_>,
    nesting: usize,
) -> Result<(), SelectorParseError> {
    if nesting > MAX_SELECTOR_NESTING_DEPTH {
        return Err(SelectorParseError::nesting_limit(0));
    }
    for structural in predicate.structural.as_slice() {
        if let StructuralPredicate::NthChildOf(_, filter) = structural {
            for alternative in filter.as_slice() {
                // Filters are evaluated at the opening tag, before any
                // structural context for the filtered sibling exists.
                if alternative.requires_structural() {
                    return Err(SelectorParseError::unsupported(
                        "structural pseudo-classes are not supported inside local selector lists",
                        0,
                    ));
                }
                validate_predicate(alternative, nesting + 1)?;
            }
        }
    }
    for logical in predicate.logical.as_slice() {
        let (LocalLogicalPredicate::Not(list) | LocalLogicalPredicate::Any(list)) = logical;
        for alternative in list.as_slice() {
            validate_predicate(alternative, nesting + 1)?;
        }
    }
    Ok(())
}

impl<'query> Transition<'query> {
    /// Constructs a transition without validating it.
    ///
    /// Prefer [`Transition::try_new`]. A predicate the selector parser would
    /// reject, such as a structural pseudo-class inside a
    /// `:nth-child(An+B of S)` filter, never matches while streaming, and a
    /// [`Combinator::Namespace`] guard panics during evaluation.
    pub fn new(guard: Combinator, predicate: ElementPredicate<'query>) -> Self {
        let metadata = PredicateMetadata::compile(&predicate);
        Self {
            guard,
            predicate,
            metadata,
        }
    }

    /// Constructs a transition for a generated static query.
    ///
    /// # Panics
    ///
    /// Panics when `metadata` does not describe `predicate`.
    #[doc(hidden)]
    pub const fn new_const(
        guard: Combinator,
        predicate: ElementPredicate<'query>,
        metadata: PredicateMetadata<'query>,
    ) -> Self {
        assert!(
            metadata.matches_predicate(&predicate),
            "predicate metadata does not match predicate"
        );
        Self {
            guard,
            predicate,
            metadata,
        }
    }

    #[inline]
    pub const fn predicate(&self) -> &ElementPredicate<'query> {
        &self.predicate
    }

    #[inline]
    pub const fn metadata(&self) -> &PredicateMetadata<'query> {
        &self.metadata
    }

    /// Constructs a transition, rejecting guards and predicates that the
    /// streaming engine cannot evaluate.
    pub fn try_new(
        guard: Combinator,
        predicate: ElementPredicate<'query>,
    ) -> Result<Self, SelectorParseError> {
        if guard == Combinator::Namespace {
            return Err(SelectorParseError::new("unsupported combinator '|'", 0));
        }
        validate_predicate(&predicate, 0)?;
        Ok(Self::new(guard, predicate))
    }

    /// Replaces the predicate after checking that the streaming engine can
    /// evaluate it, and atomically refreshes its compiled metadata.
    ///
    /// On error the transition is left unchanged.
    pub fn try_set_predicate(
        &mut self,
        predicate: ElementPredicate<'query>,
    ) -> Result<(), SelectorParseError> {
        validate_predicate(&predicate, 0)?;
        self.set_predicate(predicate);
        Ok(())
    }

    /// Replaces the predicate without validating it and atomically refreshes
    /// its compiled metadata.
    ///
    /// Prefer [`Transition::try_set_predicate`]. A predicate the selector
    /// parser would reject, such as a structural pseudo-class inside a
    /// `:nth-child(An+B of S)` filter, fails closed and never matches.
    pub fn set_predicate(&mut self, predicate: ElementPredicate<'query>) {
        let metadata = PredicateMetadata::compile(&predicate);
        self.predicate = predicate;
        self.metadata = metadata;
    }

    pub fn generate_transitions_from_string(
        query: &'query str,
    ) -> Result<Vec<Self>, SelectorParseError> {
        let paths = Self::generate_transition_paths_from_string(query)?;
        if paths.len() != 1 {
            return Err(SelectorParseError::new(
                "selector list requires a query builder",
                0,
            ));
        }
        Ok(paths.into_iter().next().unwrap())
    }

    /// Parses a document-level selector list into one path per alternative.
    pub fn generate_transition_paths_from_string(
        query: &'query str,
    ) -> Result<Vec<Vec<Self>>, SelectorParseError> {
        Self::compile_selector_list(query, SelectorScope::Document)
    }

    pub(crate) fn compile_selector_list(
        query: &'query str,
        scope: SelectorScope,
    ) -> Result<Vec<Vec<Self>>, SelectorParseError> {
        if let Some(position) = query.bytes().position(|byte| byte == 0x0b) {
            return Err(SelectorParseError::new("illegal selector token", position));
        }
        let alternatives = selector::split_selector_list(query);
        let mut paths = Vec::with_capacity(alternatives.len());
        // Each alternative is parsed on its own, so its errors are positioned
        // relative to it until they are offset back into `query`.
        for alternative in alternatives {
            if alternative.text.is_empty() {
                return Err(SelectorParseError::new(
                    "selector list has an empty alternative",
                    alternative.offset,
                ));
            }
            let path = Self::compile_selector(alternative.text, scope);
            paths.push(
                require_modeled_syntax(alternative.text, path)
                    .map_err(|error| error.offset_by(alternative.offset))?,
            );
        }
        Ok(paths)
    }

    fn compile_selector(
        query: &'query str,
        scope: SelectorScope,
    ) -> Result<Vec<Self>, SelectorParseError> {
        let is_nested = scope == SelectorScope::Nested;
        if is_nested {
            reject_sibling_of_scope(query, 0)?;
        }
        let reader = &mut Reader::new(query);
        let mut states = Vec::new();
        let mut first_end = 0;
        let mut position = CompoundPosition::First;
        while let Some(step) = next_step(reader, position)? {
            states.push(Self::new(step.combinator, step.predicate));
            if position == CompoundPosition::First {
                first_end = reader.get_position();
            }
            position = CompoundPosition::Later;
        }

        if !reader.eof() {
            return Err(SelectorParseError::new(
                "illegal selector token",
                reader.get_position(),
            ));
        }

        if states.is_empty() {
            return Err(SelectorParseError::new("empty selector", 0));
        }

        // `:scope` is a zero-width anchor for nested sections. Once a path
        // continues past it, the existing cursor parent already is the scope;
        // retaining a synthetic element transition would incorrectly require
        // the scope to appear again in the stream.
        let first_structural = states[0].predicate.structural.as_slice();
        let pure_scope_anchor = first_structural.len() == 1
            && matches!(first_structural[0], crate::StructuralPredicate::Scope)
            && states[0].predicate.name.is_none()
            && states[0].predicate.id.is_none()
            && states[0].predicate.classes.as_slice().is_empty()
            && states[0].predicate.attributes.as_slice().is_empty()
            && states[0].predicate.logical.as_slice().is_empty();
        let has_scope = first_structural
            .iter()
            .any(|predicate| matches!(predicate, crate::StructuralPredicate::Scope));
        // Only an implicit leading anchor (`:scope > a`) stands for the scope
        // element itself. `> :scope > a` requires a scope *child*, so it keeps
        // its transition, matching `QueryBuilder::scope_root`.
        let is_root_anchor = states[0].guard == Combinator::Descendant;
        if is_nested && has_scope && is_root_anchor {
            if !pure_scope_anchor {
                return Err(SelectorParseError::new(
                    "compound :scope anchors are not supported",
                    0,
                ));
            }
            if states.len() == 1 {
                return Err(SelectorParseError::new(
                    "terminal :scope selectors are not supported",
                    0,
                ));
            }
            reject_sibling_of_scope(query, first_end)?;
            states.remove(0);
        } else if (is_nested || states.len() > 1) && has_scope && !pure_scope_anchor {
            return Err(SelectorParseError::new(
                "compound :scope anchors are not supported",
                0,
            ));
        }

        Ok(states)
    }
}

pub(crate) const NESTED_NEXT_SIBLING: &str = "combinator '+' would select a sibling of the parent match, but nested queries only match inside their parent match";
pub(crate) const NESTED_SUBSEQUENT_SIBLING: &str = "combinator '~' would select a sibling of the parent match, but nested queries only match inside their parent match";

/// Rejects a sibling combinator at `position` (after optional whitespace),
/// where it would apply to the scope: `+ p` and `:scope ~ p` in a nested
/// query. A nested query only matches descendants of its parent match, so
/// these could never match anything.
fn reject_sibling_of_scope(query: &str, position: usize) -> Result<(), SelectorParseError> {
    let rest = &query[position..];
    let position = position + rest.len() - rest.trim_start_matches(is_css_whitespace_char).len();
    let message = match query.as_bytes().get(position) {
        Some(b'+') => NESTED_NEXT_SIBLING,
        Some(b'~') => NESTED_SUBSEQUENT_SIBLING,
        _ => return Ok(()),
    };
    Err(SelectorParseError::unsupported(message, position))
}

const fn const_ascii_case_insensitive_eq(left: &str, right: &str) -> bool {
    let left_bytes = left.as_bytes();
    let right_bytes = right.as_bytes();
    if left_bytes.len() != right_bytes.len() {
        return false;
    }

    let mut index = 0;
    while index < left_bytes.len() {
        let left_byte = left_bytes[index];
        let right_byte = right_bytes[index];
        let left_lower = if left_byte.is_ascii_uppercase() {
            left_byte + (b'a' - b'A')
        } else {
            left_byte
        };
        let right_lower = if right_byte.is_ascii_uppercase() {
            right_byte + (b'a' - b'A')
        } else {
            right_byte
        };
        if left_lower != right_lower {
            return false;
        }
        index += 1;
    }

    true
}

const fn has_attribute_named(
    attributes: &[crate::query::selector::AttributeSelection<'_>],
    expected: &str,
) -> bool {
    let mut index = 0;
    while index < attributes.len() {
        if const_ascii_case_insensitive_eq(attributes[index].name, expected) {
            return true;
        }
        index += 1;
    }
    false
}

const fn is_metadata_attribute(name: &str) -> bool {
    const_ascii_case_insensitive_eq(name, "id") || const_ascii_case_insensitive_eq(name, "class")
}

#[cfg(test)]
mod tests {
    use crate::query::selector::{
        AttributeSelection, AttributeSelectionKind, AttributeSelections, ClassSelections,
    };

    use super::*;

    #[test]
    fn predicate_metadata_compiles_unique_attribute_interests() {
        let transition = Transition::new(
            Combinator::Descendant,
            ElementPredicate {
                name: Some("ARTICLE"),
                id: Some("hero"),
                classes: ClassSelections::from_static(&["featured"]),
                attributes: AttributeSelections::from(vec![
                    AttributeSelection {
                        name: "href",
                        value: None,
                        kind: AttributeSelectionKind::Presence,
                        case_sensitivity: crate::query::selector::AttributeCaseSensitivity::Default,
                    },
                    AttributeSelection {
                        name: "HREF",
                        value: None,
                        kind: AttributeSelectionKind::Presence,
                        case_sensitivity: crate::query::selector::AttributeCaseSensitivity::Default,
                    },
                    AttributeSelection {
                        name: "class",
                        value: None,
                        kind: AttributeSelectionKind::Presence,
                        case_sensitivity: crate::query::selector::AttributeCaseSensitivity::Default,
                    },
                ]),
                logical: crate::LogicalPredicates::from_static(&[]),
                structural: crate::StructuralPredicates::from_static(&[]),
            },
        );

        assert!(
            transition
                .metadata()
                .matches_name("article", ascii_case_insensitive_hash("article"))
        );
        assert!(transition.metadata().needs_id());
        assert!(transition.metadata().needs_class());
        assert_eq!(transition.metadata().attribute_names(), &["href"]);
    }

    #[test]
    fn replacing_predicate_refreshes_metadata() {
        let mut transition = Transition::new(
            Combinator::Descendant,
            ElementPredicate {
                name: Some("a"),
                id: None,
                classes: ClassSelections::from_static(&[]),
                attributes: AttributeSelections::from_static(&[]),
                logical: crate::LogicalPredicates::from_static(&[]),
                structural: crate::StructuralPredicates::from_static(&[]),
            },
        );

        transition.set_predicate(ElementPredicate {
            name: Some("div"),
            id: Some("hero"),
            classes: ClassSelections::from_static(&[]),
            attributes: AttributeSelections::from_static(&[]),
            logical: crate::LogicalPredicates::from_static(&[]),
            structural: crate::StructuralPredicates::from_static(&[]),
        });

        assert_eq!(transition.predicate().name, Some("div"));
        assert!(
            transition
                .metadata()
                .matches_name("div", ascii_case_insensitive_hash("div"))
        );
        assert!(
            !transition
                .metadata()
                .matches_name("a", ascii_case_insensitive_hash("a"))
        );
        assert!(transition.metadata().needs_id());
    }

    fn li(structural: Vec<StructuralPredicate<'static>>) -> ElementPredicate<'static> {
        ElementPredicate {
            name: Some("li"),
            id: None,
            classes: ClassSelections::from_static(&[]),
            attributes: AttributeSelections::from_static(&[]),
            logical: crate::LogicalPredicates::from_static(&[]),
            structural: crate::StructuralPredicates::from(structural),
        }
    }

    fn any(alternatives: Vec<ElementPredicate<'static>>) -> ElementPredicate<'static> {
        ElementPredicate {
            logical: crate::LogicalPredicates::from(vec![LocalLogicalPredicate::Any(
                crate::LocalSelectorList::Owned(alternatives.into_boxed_slice()),
            )]),
            ..li(Vec::new())
        }
    }

    fn nth_child_of(filter: ElementPredicate<'static>) -> StructuralPredicate<'static> {
        StructuralPredicate::NthChildOf(
            crate::AnPlusB { a: 0, b: 2 },
            crate::LocalSelectorList::Owned(vec![filter].into_boxed_slice()),
        )
    }

    #[test]
    fn checked_predicate_replacement_rejects_unevaluable_filters() {
        const STRUCTURAL_FILTER: &str =
            "structural pseudo-classes are not supported inside local selector lists";
        let mut transition = Transition::try_new(Combinator::Descendant, li(Vec::new())).unwrap();

        // `li:nth-child(2 of li:first-child)`, directly and nested under
        // logical predicates.
        let top_level = li(vec![nth_child_of(li(vec![
            StructuralPredicate::FirstChild,
        ]))]);
        let nested = any(vec![top_level.clone()]);
        let in_filter_logical = li(vec![nth_child_of(any(vec![li(vec![
            StructuralPredicate::Root,
        ])]))]);
        for predicate in [top_level, nested, in_filter_logical] {
            let error = transition
                .try_set_predicate(predicate.clone())
                .expect_err("structural filter should be rejected");
            assert_eq!(error.message(), STRUCTURAL_FILTER);
            assert!(error.is_fatal());
            assert_eq!(transition.predicate(), &li(Vec::new()));

            let error = Transition::try_new(Combinator::Child, predicate).unwrap_err();
            assert_eq!(error.message(), STRUCTURAL_FILTER);
        }

        // Shapes the engine evaluates are accepted.
        for predicate in [
            li(vec![nth_child_of(li(Vec::new()))]),
            any(vec![li(vec![StructuralPredicate::FirstChild])]),
            any(vec![li(vec![nth_child_of(li(Vec::new()))])]),
        ] {
            transition.try_set_predicate(predicate.clone()).unwrap();
            assert_eq!(transition.predicate(), &predicate);
        }
    }

    #[test]
    fn checked_construction_rejects_namespace_guards_and_deep_nesting() {
        let error = Transition::try_new(Combinator::Namespace, li(Vec::new())).unwrap_err();
        assert_eq!(error.message(), "unsupported combinator '|'");

        let mut predicate = li(Vec::new());
        for _ in 0..MAX_SELECTOR_NESTING_DEPTH {
            predicate = any(vec![predicate]);
        }
        Transition::try_new(Combinator::Descendant, predicate.clone()).unwrap();

        let error = Transition::try_new(Combinator::Descendant, any(vec![predicate])).unwrap_err();
        assert_eq!(
            error.message(),
            "selector nesting exceeds the maximum depth"
        );
    }

    #[test]
    #[should_panic(expected = "predicate metadata does not match predicate")]
    fn const_constructor_rejects_inconsistent_metadata() {
        let predicate = ElementPredicate {
            name: Some("a"),
            id: None,
            classes: ClassSelections::from_static(&[]),
            attributes: AttributeSelections::from_static(&[AttributeSelection {
                name: "href",
                value: None,
                kind: AttributeSelectionKind::Presence,
                case_sensitivity: crate::query::selector::AttributeCaseSensitivity::Default,
            }]),
            logical: crate::LogicalPredicates::from_static(&[]),
            structural: crate::StructuralPredicates::from_static(&[]),
        };
        let metadata = PredicateMetadata::new_const(
            Some("a"),
            false,
            false,
            true,
            AttributeNames::from_static(&[]),
        );

        let _ = Transition::new_const(Combinator::Descendant, predicate, metadata);
    }

    #[test]
    fn sibling_selectors_compile_to_expected_guards() {
        let states = Transition::generate_transitions_from_string("main > div ~ p > span").unwrap();
        let guards: Vec<_> = states.iter().map(|s| s.guard.clone()).collect();
        assert_eq!(
            guards,
            [
                Combinator::Descendant,
                Combinator::Child,
                Combinator::SubsequentSibling,
                Combinator::Child,
            ]
        );
    }

    #[test]
    fn universal_selector_is_not_removed_as_a_scope_anchor() {
        let states = Transition::generate_transitions_from_string("* > a").unwrap();

        assert_eq!(states.len(), 2);
        assert!(states[0].predicate().structural.as_slice().is_empty());
        assert_eq!(states[1].predicate().name, Some("a"));
    }

    #[test]
    fn top_level_scope_anchor_is_retained() {
        let states = Transition::generate_transitions_from_string(":scope > a").unwrap();

        assert_eq!(states.len(), 2);
        assert!(matches!(
            states[0].predicate().structural.as_slice(),
            [crate::StructuralPredicate::Scope]
        ));
        assert_eq!(states[1].predicate().name, Some("a"));

        let paths = Transition::compile_selector_list(":scope > a", SelectorScope::Nested).unwrap();
        assert_eq!(paths[0].len(), 1);
        assert_eq!(paths[0][0].predicate().name, Some("a"));

        let error = Transition::generate_transitions_from_string(":scope.foo > a").unwrap_err();
        assert_eq!(error.message(), "compound :scope anchors are not supported");
    }

    #[test]
    fn explicit_child_scope_is_not_normalized_as_the_parent_anchor() {
        let paths =
            Transition::compile_selector_list("> :scope > a", SelectorScope::Nested).unwrap();
        assert_eq!(paths[0].len(), 2);
        assert_eq!(paths[0][0].guard, Combinator::Child);
        assert!(matches!(
            paths[0][0].predicate().structural.as_slice(),
            [crate::StructuralPredicate::Scope]
        ));

        let error =
            Transition::compile_selector_list("> :scope.foo", SelectorScope::Nested).unwrap_err();
        assert_eq!(error.message(), "compound :scope anchors are not supported");
    }

    #[test]
    fn selector_lists_only_trim_css_whitespace() {
        for selector in ["\u{00a0}div", "div\u{00a0}", "a, \u{2003}div"] {
            assert!(
                Transition::generate_transition_paths_from_string(selector).is_err(),
                "{selector:?}"
            );
        }

        let paths = Transition::generate_transition_paths_from_string("\t\ndiv ,\x0C a\r").unwrap();
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0][0].predicate().name, Some("div"));
        assert_eq!(paths[1][0].predicate().name, Some("a"));
    }

    #[test]
    fn nested_scope_requires_a_following_relative_selector() {
        for selector in [":scope", ":scope, a"] {
            let error =
                Transition::compile_selector_list(selector, SelectorScope::Nested).unwrap_err();
            assert_eq!(
                error.message(),
                "terminal :scope selectors are not supported"
            );
        }

        let error =
            Transition::compile_selector_list(":scope.foo", SelectorScope::Nested).unwrap_err();
        assert_eq!(error.message(), "compound :scope anchors are not supported");

        for selector in [":scope > a", ":scope a"] {
            let paths = Transition::compile_selector_list(selector, SelectorScope::Nested).unwrap();
            assert_eq!(paths[0].len(), 1);
            assert_eq!(paths[0][0].predicate().name, Some("a"));
        }
    }

    #[test]
    fn repeated_nested_attributes_match_compiled_metadata() {
        let transition =
            Transition::generate_transitions_from_string("div:is([data-x=a], [data-x=b])")
                .unwrap()
                .pop()
                .unwrap();

        assert_eq!(transition.metadata().attribute_names(), &["data-x"]);
        assert!(
            transition
                .metadata()
                .matches_predicate(transition.predicate())
        );
    }

    #[test]
    fn filtered_ordinal_metadata_includes_filter_attributes() {
        let transition = Transition::generate_transitions_from_string(
            "li:nth-child(2 of .hit, #hero, [data-card])",
        )
        .unwrap()
        .pop()
        .unwrap();

        assert!(transition.metadata().needs_id());
        assert!(transition.metadata().needs_class());
        assert_eq!(transition.metadata().attribute_names(), &["data-card"]);
    }

    #[test]
    fn namespace_gate_spares_attribute_operators_and_strings_in_filters() {
        for selector in [
            "li:nth-child(1 of .a)",
            "li:nth-child(1 of*)",
            "li:nth-child(1 of [lang|=en])",
            r#"li:nth-child(1 of [data-x="a|b"])"#,
            "li[lang|=en]",
            r#"li:is([data-x="a|b"])"#,
        ] {
            Transition::generate_transition_paths_from_string(selector)
                .unwrap_or_else(|error| panic!("{selector}: {error}"));
        }
        for selector in [
            "li:nth-child(1 of|div)",
            "li:nth-child(1 of *|div)",
            "li:not(:is(:nth-child(1 of|div)))",
        ] {
            let error =
                Transition::generate_transition_paths_from_string(selector).expect_err(selector);
            assert!(error.is_fatal(), "{selector}: {error}");
        }
    }
}
