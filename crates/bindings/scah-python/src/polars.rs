//! The polars expression plugin behind `scah.polars.parse`.
//!
//! The plugin is elementwise, so polars runs it on each chunk or morsel of
//! the column independently, without the GIL.
//!
//! The in-memory engine hands it a whole column as one chunk, so a call
//! running alone also spreads a large chunk over threads of its own (see
//! [`parallel::parse_in_runs`]).

mod abi;
mod columns;
mod parallel;

use columns::{Column, Layout};
use parallel::{Run, parse_in_runs};
use polars_arrow::array::Array;
use polars_core::prelude::*;
use pyo3::IntoPyObject;
use scah_core::lazy::{LazyQuery, LazyQueryBuilder};
use scah_core::{Program, QuerySectionId, Save, SelectionKind};
use scah_ffi::OwnedQuery;
use serde::Deserialize;

/// One query section, as `Query._sections()` hands it to Python and Python
/// hands it back to the plugin.
#[derive(Debug, Deserialize, IntoPyObject)]
pub(crate) struct SectionSpec {
    pub selector: String,
    /// `Query.first` rather than `Query.all`.
    pub first: bool,
    /// Index of the section this one is nested under; `None` for the root.
    pub parent: Option<usize>,
    pub inner_html: bool,
    pub raw_text: bool,
    pub text: bool,
    pub attributes: bool,
}

impl SectionSpec {
    pub(crate) fn new(
        selector: &str,
        kind: SelectionKind,
        parent: Option<QuerySectionId>,
        save: Save,
    ) -> Self {
        Self {
            selector: selector.to_owned(),
            first: kind == SelectionKind::First,
            parent: parent.map(|parent| parent.index()),
            inner_html: save.inner_html,
            raw_text: save.raw_text,
            text: save.text,
            attributes: save.attributes,
        }
    }

    fn save(&self) -> Save {
        Save {
            inner_html: self.inner_html,
            raw_text: self.raw_text,
            text: self.text,
            attributes: self.attributes,
        }
    }
}

#[derive(Deserialize)]
struct ParseKwargs {
    /// The query's sections, root first, each after its parent.
    sections: Vec<SectionSpec>,
    /// One string field per named attribute, or `None` for a single
    /// `attributes` field listing every attribute as a name/value pair.
    attributes: Option<Vec<String>>,
}

fn parse_output(input_fields: &[Field], kwargs: ParseKwargs) -> PolarsResult<Field> {
    let input = &input_fields[0];
    polars_ensure!(
        input.dtype == DataType::String,
        InvalidOperation: "scah.polars.parse needs a String column of HTML, got {}",
        input.dtype
    );
    let layout = Layout::new(&kwargs.sections)?;
    let dtype = layout.dtype(kwargs.attributes.as_deref())?;
    Ok(Field::new(input.name.clone(), dtype))
}

fn parse(inputs: &[Series], kwargs: ParseKwargs) -> PolarsResult<Series> {
    let html = inputs[0].str()?;
    let attributes = kwargs.attributes.as_deref();
    let layout = Layout::new(&kwargs.sections)?;
    // Planning the dtype checks field names before parsing anything.
    let planned_dtype = layout.dtype(attributes)?;

    let query = OwnedQuery::build(query_builder(&kwargs.sections))
        .map_err(|err| polars_err!(InvalidOperation: "invalid selector: {err}"))?;
    let queries = [query.query()];
    let program = Program::compile(&queries);

    let documents: Vec<Option<&str>> = html.iter().collect();
    let chunks = parse_in_runs(&documents, |run| {
        parse_run(&layout, attributes, &program, run)
    })?;
    let series = Series::from_arrow_chunks(html.name().clone(), chunks)?;
    debug_assert_eq!(series.dtype(), &planned_dtype);
    Ok(series)
}

/// One chunk of the output: the value of each document in `run`.
fn parse_run(
    layout: &Layout<'_>,
    attributes: Option<&[String]>,
    program: &Program<'_>,
    run: Run<'_>,
) -> PolarsResult<Box<dyn Array>> {
    let mut column = Column::new(layout, attributes);
    for (row, document) in (run.first_row..).zip(run.documents) {
        let Some(document) = document else {
            column.push_null();
            continue;
        };
        let store = scah_core::parse_compiled(document, program)
            .map_err(|err| polars_err!(ComputeError: "row {row}: {err}"))?;
        column.push(store.query(0))?;
    }
    Ok(column.finish())
}

/// The query the sections describe.
fn query_builder(sections: &[SectionSpec]) -> LazyQueryBuilder<String> {
    let section = |spec: &SectionSpec| {
        let selector = spec.selector.clone();
        if spec.first {
            LazyQuery::first(selector, spec.save())
        } else {
            LazyQuery::all(selector, spec.save())
        }
    };
    // `Layout::new` checked the order: appending each section under its
    // parent rebuilds the same section indexes.
    let mut builder = section(&sections[0]);
    for spec in &sections[1..] {
        let parent = spec.parent.expect("only the root has no parent");
        builder.append(QuerySectionId(parent), section(spec));
    }
    builder
}
