use criterion::measurement::WallTime;
use criterion::{BenchmarkGroup, BenchmarkId};
use lol_html::errors::RewritingError;
use scah::{Query, Save};
use std::error::Error;
use std::fmt;
use std::fs;
use std::path::PathBuf;

pub mod links;

/// The pinned WHATWG specification and its link count; see `benches/comparison.json`.
pub const SPEC_HTML_FILE: &str = "html.spec.whatwg.org.html";
pub const SPEC_LINKS: usize = 66_853;

pub const SPEED_BENCH_SIZES: [usize; 3] = [100, 1_000, 10_000];
pub const MEMORY_BENCH_SIZE: usize = 1_000;

pub const COMPARISON_SAVE: Save = Save {
    inner_html: true,
    raw_text: false,
    text: true,
    attributes: true,
};

pub const PRODUCT_SELECTOR: &str = "div.product";
pub const PRODUCT_TITLE_SELECTOR: &str = "> h1";
pub const PRODUCT_RATING_SELECTOR: &str = "> span.rating";
pub const PRODUCT_DESCRIPTION_SELECTOR: &str = "> p.description";

pub const PRODUCT_TITLE_GLOBAL_SELECTOR: &str = "div.product > h1";
pub const PRODUCT_RATING_GLOBAL_SELECTOR: &str = "div.product > span.rating";
pub const PRODUCT_DESCRIPTION_GLOBAL_SELECTOR: &str = "div.product > p.description";

pub const PRODUCT_XPATH: &str = "//div[@class='product']";
pub const PRODUCT_TITLE_XPATH: &str = "//div[@class='product']/h1";
pub const PRODUCT_RATING_XPATH: &str = "//div[@class='product']/span[@class='rating']";
pub const PRODUCT_DESCRIPTION_XPATH: &str = "//div[@class='product']/p[@class='description']";

pub fn comparison_all_query() -> Query<'static> {
    Query::all(PRODUCT_SELECTOR, COMPARISON_SAVE)
        .unwrap()
        .then(|product| {
            Ok([
                product.first(PRODUCT_TITLE_SELECTOR, COMPARISON_SAVE)?,
                product.first(PRODUCT_RATING_SELECTOR, COMPARISON_SAVE)?,
                product.first(PRODUCT_DESCRIPTION_SELECTOR, COMPARISON_SAVE)?,
            ])
        })
        .unwrap()
        .build()
}

pub fn comparison_first_query() -> Query<'static> {
    Query::first(PRODUCT_SELECTOR, COMPARISON_SAVE)
        .unwrap()
        .then(|product| {
            Ok([
                product.first(PRODUCT_TITLE_SELECTOR, COMPARISON_SAVE)?,
                product.first(PRODUCT_RATING_SELECTOR, COMPARISON_SAVE)?,
                product.first(PRODUCT_DESCRIPTION_SELECTOR, COMPARISON_SAVE)?,
            ])
        })
        .unwrap()
        .build()
}

pub fn generate_product_catalog_html(count: usize) -> String {
    let mut html = String::with_capacity(count * 180);
    html.push_str(r#"<html><body><section id="products">"#);

    for i in 1..=count {
        let rating = ((i - 1) % 5) + 1;
        html.push_str(&format!(
            r#"<div class="product"><h1>Product #{i}</h1><span class="rating">{rating}/5</span><p class="description">Description</p></div>"#
        ));
    }

    html.push_str("</section></body></html>");
    html
}

pub fn generate_article_list_html(count: usize) -> String {
    let mut html = String::with_capacity(count * 100);
    html.push_str("<html><body><div id='content'>");
    for i in 0..count {
        // Added some entities (&lt;) and bold tags (<b>) to make text extraction work harder
        html.push_str(&format!(
            r#"<div class="article"><a href="/post/{}"><b>Post</b> &lt;{}&gt;</a></div>"#,
            i, i
        ));
    }
    html.push_str("</div></body></html>");
    html
}

/// Returned from a lol_html handler to end the rewrite once the wanted match is read.
#[derive(Debug)]
pub struct StopParsing;

impl fmt::Display for StopParsing {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Stop parsing")
    }
}

impl Error for StopParsing {}

/// Whether `HtmlRewriter::write` ended at a [`StopParsing`] handler. Panics on any
/// other error. When this is false the caller still has to call `end()`.
// Inlined so timed regions compile as they did with this match written out in each bench.
#[inline(always)]
pub fn stopped_parsing(write_result: Result<(), RewritingError>) -> bool {
    match write_result {
        Ok(()) => false,
        Err(RewritingError::ContentHandlerError(err)) => {
            if err.downcast_ref::<StopParsing>().is_none() {
                panic!("Unexpected error: {}", err);
            }
            true
        }
        Err(err) => panic!("Unexpected rewriting error: {}", err),
    }
}

/// Time one library, after checking that the timed code finds what the scenario asks for.
pub fn bench_library(
    group: &mut BenchmarkGroup<'_, WallTime>,
    library: &str,
    size: Option<usize>,
    html: &str,
    expected: usize,
    scrape: impl Fn(&str) -> usize,
) {
    let found = scrape(html);
    assert_eq!(found, expected, "{library} found the wrong elements");
    let id = match size {
        Some(size) => BenchmarkId::new(library, size),
        None => BenchmarkId::from_parameter(library),
    };
    group.bench_function(id, |b| b.iter(|| scrape(html)));
}

pub fn bench_data_path(filename: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("bench_data")
        .join(filename)
}

pub fn load_bench_data(filename: &str) -> String {
    let path = bench_data_path(filename);
    fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read bench data {}: {err}", path.display()))
}
