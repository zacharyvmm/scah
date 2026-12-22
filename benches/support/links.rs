//! Parse a document and read every `<a>`: its `href`, inner HTML, and text. One
//! function per library, shared by the flat and WHATWG comparisons. Each returns how
//! many links it read, so [`super::bench_library`] can check the timed code itself.

use super::COMPARISON_SAVE;
use lexbor_css::HtmlDocument;
use lol_html::{HtmlRewriter, Settings, element, text};
use lxml::HtmlDocument as LxmlDocument;
use scah::{Query, parse};
use scraper::{Html, Selector};
use std::cell::{Cell, RefCell};
use std::hint::black_box;
use tl::ParserOptions;

pub const QUERY: &str = "a";

pub type Scrape = fn(&str) -> usize;

pub const LIBRARIES: [(&str, Scrape); 6] = [
    ("scah", scah),
    ("tl", tl),
    ("scraper", scraper),
    ("lexbor", lexbor),
    ("lxml", lxml),
    ("lol_html", lol_html),
];

pub fn consume_scah_results(store: &scah::Store<'_, '_>) -> usize {
    let mut count = 0;
    for element in store.get(QUERY).into_iter().flatten() {
        black_box(&element.attributes());
        black_box(&element.inner_html());
        black_box(&element.text());
        count += 1;
    }
    count
}

fn scah(html: &str) -> usize {
    let queries = &[Query::all(QUERY, COMPARISON_SAVE)
        .expect("link selector should parse")
        .build()];
    let store = parse(html, queries).unwrap();
    consume_scah_results(&store)
}

fn tl(html: &str) -> usize {
    let dom = tl::parse(html, ParserOptions::default()).unwrap();
    let parser = dom.parser();
    let mut count = 0;
    for node_handle in dom.query_selector(QUERY).unwrap() {
        let node = node_handle.get(parser).unwrap();
        black_box(node.as_tag().unwrap().attributes().get("href"));
        black_box(node.inner_html(parser));
        black_box(node.inner_text(parser));
        count += 1;
    }
    count
}

fn scraper(html: &str) -> usize {
    let document = Html::parse_document(html);
    let selector = Selector::parse(QUERY).unwrap();
    let mut count = 0;
    for element in document.select(&selector) {
        black_box(element.attr("href"));
        black_box(element.inner_html());
        black_box(element.text().collect::<Vec<&str>>());
        count += 1;
    }
    count
}

fn lexbor(html: &str) -> usize {
    let doc = HtmlDocument::parse(html).expect("Failed to parse HTML");
    let mut count = 0;
    for node in doc.select(QUERY).iter() {
        black_box(node.text_content());
        black_box(node.inner_html());
        black_box(node.attributes());
        count += 1;
    }
    count
}

fn lxml(html: &str) -> usize {
    let doc = LxmlDocument::new(html).expect("Failed to parse HTML");
    let mut count = 0;
    for node in doc.select(QUERY).iter() {
        black_box(node.get_attribute("href"));
        black_box(node.inner_html());
        black_box(node.text_content());
        count += 1;
    }
    count
}

/// lol_html streams text in chunks and has no inner-HTML accessor, so this reads the
/// `href` and the text only. Links don't nest, so a link's text is complete when the
/// next one starts.
fn lol_html(html: &str) -> usize {
    let count = Cell::new(0);
    let link_text = RefCell::new(String::new());
    let mut rewriter = HtmlRewriter::new(
        Settings::new()
            .append_element_content_handler(element!(QUERY, |el| {
                black_box(link_text.take());
                black_box(el.get_attribute("href"));
                count.set(count.get() + 1);
                Ok(())
            }))
            .append_element_content_handler(text!(QUERY, |chunk| {
                link_text.borrow_mut().push_str(chunk.as_str());
                Ok(())
            })),
        |_: &[u8]| {},
    );
    rewriter.write(html.as_bytes()).unwrap();
    rewriter.end().unwrap();
    black_box(link_text.take());
    count.get()
}
