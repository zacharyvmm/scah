use super::SectionSpec;
use polars_arrow::array::{
    Array, LIST_VALUES_NAME, ListArray, MutableBinaryViewArray, StructArray,
};
use polars_arrow::bitmap::MutableBitmap;
use polars_arrow::datatypes::{ArrowDataType, Field as ArrowField};
use polars_arrow::offset::Offsets;
use polars_core::prelude::*;
use scah_core::{ElementRef, Elements};

/// A section and its child sections, in nesting order.
pub(super) struct Layout<'k> {
    spec: &'k SectionSpec,
    children: Vec<Layout<'k>>,
}

impl<'k> Layout<'k> {
    /// The section tree, checking that every parent comes before its
    /// children.
    pub(super) fn new(sections: &'k [SectionSpec]) -> PolarsResult<Self> {
        let Some(root) = sections.first() else {
            polars_bail!(InvalidOperation: "scah.polars.parse needs a query with at least one section");
        };
        polars_ensure!(
            root.parent.is_none(),
            InvalidOperation: "the first query section must be the root"
        );
        for (index, section) in sections.iter().enumerate().skip(1) {
            polars_ensure!(
                section.parent.is_some_and(|parent| parent < index),
                InvalidOperation: "query section {index} must be nested under an earlier section"
            );
        }
        Ok(Self::subtree(sections, 0))
    }

    fn subtree(sections: &'k [SectionSpec], index: usize) -> Self {
        let children = (index + 1..sections.len())
            .filter(|&child| sections[child].parent == Some(index))
            .map(|child| Self::subtree(sections, child))
            .collect();
        Self {
            spec: &sections[index],
            children,
        }
    }

    /// The polars type of this section's values.
    pub(super) fn dtype(&self, attributes: Option<&[String]>) -> PolarsResult<DataType> {
        let row = DataType::Struct(self.row_fields(attributes)?);
        Ok(if self.spec.first {
            row
        } else {
            DataType::List(Box::new(row))
        })
    }

    /// The fields of a match's struct, in the order [`Rows::finish`] builds
    /// them.
    fn row_fields(&self, attributes: Option<&[String]>) -> PolarsResult<Vec<Field>> {
        let spec = self.spec;
        let mut fields = vec![Field::new("tag".into(), DataType::String)];
        for (saved, name) in [
            (spec.inner_html, "inner_html"),
            (spec.raw_text, "raw_text"),
            (spec.text, "text"),
        ] {
            if saved {
                fields.push(Field::new(name.into(), DataType::String));
            }
        }
        if spec.attributes {
            match attributes {
                Some(names) => fields.extend(
                    names
                        .iter()
                        .map(|name| Field::new(name.into(), DataType::String)),
                ),
                None => fields.push(Field::new("attributes".into(), pair_dtype())),
            }
        }
        for child in &self.children {
            let dtype = child.dtype(attributes)?;
            fields.push(Field::new(child.spec.selector.as_str().into(), dtype));
        }

        for (index, field) in fields.iter().enumerate() {
            if fields[..index].iter().any(|seen| seen.name == field.name) {
                polars_bail!(
                    Duplicate: "the matches of `{}` would have two fields named `{}`; \
                    rename the attribute or the child selector",
                    spec.selector, field.name
                );
            }
        }
        Ok(fields)
    }
}

/// The type of the `attributes` field: name/value pairs, in the order
/// class, id, then the rest as they appear in the tag.
fn pair_dtype() -> DataType {
    DataType::List(Box::new(DataType::Struct(vec![
        Field::new("name".into(), DataType::String),
        Field::new("value".into(), DataType::String),
    ])))
}

type Strings = MutableBinaryViewArray<str>;

/// The values of one section: one per document for the root, one per match
/// of the parent section for a child.
pub(super) struct Column {
    first: bool,
    /// For `Query.all`, where each value's matches start in `rows`.
    offsets: Offsets<i64>,
    validity: MutableBitmap,
    rows: Rows,
}

impl Column {
    pub(super) fn new(layout: &Layout<'_>, attributes: Option<&[String]>) -> Self {
        Self {
            first: layout.spec.first,
            offsets: Offsets::new(),
            validity: MutableBitmap::new(),
            rows: Rows::new(layout, attributes),
        }
    }

    pub(super) fn push_null(&mut self) {
        if self.first {
            self.rows.push_null();
        } else {
            self.offsets.extend_constant(1);
        }
        self.validity.push(false);
    }

    /// Push the value of one parent: its matches, if any.
    pub(super) fn push(&mut self, matches: Option<Elements<'_, '_, '_>>) -> PolarsResult<()> {
        if self.first {
            match matches.and_then(|mut matches| matches.next()) {
                Some(element) => {
                    self.rows.push(element)?;
                    self.validity.push(true);
                }
                None => self.push_null(),
            }
            return Ok(());
        }
        let start = self.rows.len;
        for element in matches.into_iter().flatten() {
            self.rows.push(element)?;
        }
        self.offsets.try_push(self.rows.len - start)?;
        self.validity.push(true);
        Ok(())
    }

    pub(super) fn finish(self) -> Box<dyn Array> {
        let validity = self.validity.into();
        let rows = self.rows.finish();
        if self.first {
            return rows.with_validity(validity).boxed();
        }
        let dtype = ArrowDataType::LargeList(Box::new(ArrowField::new(
            LIST_VALUES_NAME,
            rows.dtype().clone(),
            true,
        )));
        ListArray::<i64>::new(dtype, self.offsets.into(), rows.boxed(), validity).boxed()
    }
}

/// One struct per match.
struct Rows {
    len: usize,
    tag: Strings,
    inner_html: Option<Strings>,
    raw_text: Option<Strings>,
    text: Option<Strings>,
    attributes: Attributes,
    /// Child sections, with the field name each is saved under.
    children: Vec<(String, Column)>,
}

impl Rows {
    fn new(layout: &Layout<'_>, attribute_names: Option<&[String]>) -> Self {
        let spec = layout.spec;
        let saved = |saved: bool| saved.then(Strings::new);
        let attributes = match (spec.attributes, attribute_names) {
            (false, _) => Attributes::None,
            (true, Some(names)) => Attributes::Named(
                names
                    .iter()
                    .map(|name| (name.clone(), Strings::new()))
                    .collect(),
            ),
            (true, None) => Attributes::Pairs(Box::new(Pairs::new())),
        };
        Self {
            len: 0,
            tag: Strings::new(),
            inner_html: saved(spec.inner_html),
            raw_text: saved(spec.raw_text),
            text: saved(spec.text),
            attributes,
            children: layout
                .children
                .iter()
                .map(|child| {
                    (
                        child.spec.selector.clone(),
                        Column::new(child, attribute_names),
                    )
                })
                .collect(),
        }
    }

    fn push(&mut self, element: ElementRef<'_, '_, '_>) -> PolarsResult<()> {
        self.len += 1;
        self.tag.push_value(element.name());
        for (column, value) in [
            (&mut self.inner_html, element.inner_html()),
            (&mut self.raw_text, element.raw_text()),
            (&mut self.text, element.text()),
        ] {
            if let Some(column) = column {
                column.push(value);
            }
        }
        self.attributes.push(&element)?;
        for (index, (_, child)) in self.children.iter_mut().enumerate() {
            child.push(element.nested(index))?;
        }
        Ok(())
    }

    fn push_null(&mut self) {
        self.len += 1;
        self.tag.push_null();
        for column in [&mut self.inner_html, &mut self.raw_text, &mut self.text]
            .into_iter()
            .flatten()
        {
            column.push_null();
        }
        self.attributes.push_null();
        for (_, child) in &mut self.children {
            child.push_null();
        }
    }

    fn finish(self) -> StructArray {
        let mut fields: Vec<(String, Box<dyn Array>)> =
            vec![("tag".into(), self.tag.freeze().boxed())];
        for (name, column) in [
            ("inner_html", self.inner_html),
            ("raw_text", self.raw_text),
            ("text", self.text),
        ] {
            if let Some(column) = column {
                fields.push((name.into(), column.freeze().boxed()));
            }
        }
        match self.attributes {
            Attributes::None => {}
            Attributes::Named(columns) => fields.extend(
                columns
                    .into_iter()
                    .map(|(name, column)| (name, column.freeze().boxed())),
            ),
            Attributes::Pairs(pairs) => fields.push(("attributes".into(), pairs.finish())),
        }
        fields.extend(
            self.children
                .into_iter()
                .map(|(name, child)| (name, child.finish())),
        );
        struct_array(self.len, fields)
    }
}

enum Attributes {
    /// The section doesn't save attributes.
    None,
    /// One column per requested attribute.
    Named(Vec<(String, Strings)>),
    /// Every attribute, as name/value pairs.
    Pairs(Box<Pairs>),
}

impl Attributes {
    fn push(&mut self, element: &ElementRef<'_, '_, '_>) -> PolarsResult<()> {
        match self {
            Self::None => {}
            Self::Named(columns) => {
                for (name, column) in columns {
                    column.push(attribute(element, name));
                }
            }
            Self::Pairs(pairs) => pairs.push(element)?,
        }
        Ok(())
    }

    fn push_null(&mut self) {
        match self {
            Self::None => {}
            Self::Named(columns) => columns
                .iter_mut()
                .for_each(|(_, column)| column.push_null()),
            Self::Pairs(pairs) => pairs.push_null(),
        }
    }
}

/// `element`'s attribute `name`, reading `class` and `id` like the Arrow
/// export does.
fn attribute<'s>(element: &ElementRef<'s, '_, '_>, name: &str) -> Option<&'s str> {
    if name.eq_ignore_ascii_case("class") {
        element.class()
    } else if name.eq_ignore_ascii_case("id") {
        element.id()
    } else {
        element.attribute(name)
    }
}

/// A list of name/value structs per match.
struct Pairs {
    offsets: Offsets<i64>,
    validity: MutableBitmap,
    names: Strings,
    values: Strings,
}

impl Pairs {
    fn new() -> Self {
        Self {
            offsets: Offsets::new(),
            validity: MutableBitmap::new(),
            names: Strings::new(),
            values: Strings::new(),
        }
    }

    fn push(&mut self, element: &ElementRef<'_, '_, '_>) -> PolarsResult<()> {
        let start = self.names.len();
        for (name, value) in [("class", element.class()), ("id", element.id())] {
            if let Some(value) = value {
                self.names.push_value(name);
                self.values.push_value(value);
            }
        }
        for pair in element.attributes().into_iter().flatten() {
            self.names.push_value(pair.key);
            self.values.push(pair.value);
        }
        self.offsets.try_push(self.names.len() - start)?;
        self.validity.push(true);
        Ok(())
    }

    fn push_null(&mut self) {
        self.offsets.extend_constant(1);
        self.validity.push(false);
    }

    fn finish(self) -> Box<dyn Array> {
        let len = self.names.len();
        let pairs = struct_array(
            len,
            vec![
                ("name".into(), self.names.freeze().boxed()),
                ("value".into(), self.values.freeze().boxed()),
            ],
        );
        let dtype = ArrowDataType::LargeList(Box::new(ArrowField::new(
            LIST_VALUES_NAME,
            pairs.dtype().clone(),
            true,
        )));
        ListArray::<i64>::new(
            dtype,
            self.offsets.into(),
            pairs.boxed(),
            self.validity.into(),
        )
        .boxed()
    }
}

/// A struct array of `len` rows with these fields, all nullable.
fn struct_array(len: usize, fields: Vec<(String, Box<dyn Array>)>) -> StructArray {
    let dtype = ArrowDataType::Struct(
        fields
            .iter()
            .map(|(name, values)| ArrowField::new(name.into(), values.dtype().clone(), true))
            .collect(),
    );
    let values = fields.into_iter().map(|(_, values)| values).collect();
    StructArray::new(dtype, len, values, None)
}
