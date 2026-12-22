#[path = "../../support/mod.rs"]
#[allow(dead_code)]
mod support;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use lexbor_css::HtmlDocument;
use lol_html::{HtmlRewriter, Settings, element, end_tag, text};
use lxml::HtmlDocument as LxmlDocument;
use scah::{Program, Query, parse, parse_compiled};
use scraper::{Html, Selector};
use std::cell::{Cell, RefCell};
use std::hint::black_box;
use std::rc::Rc;
use support::{
    COMPARISON_SAVE, SPEED_BENCH_SIZES, StopParsing, bench_library, generate_article_list_html,
    stopped_parsing,
};
use tl::ParserOptions;

const QUERY: &str = "a";

fn consume_scah_result(store: &scah::Store<'_, '_>) {
    let element = store.get(QUERY).unwrap().next().unwrap();
    black_box(&element.attributes());
    black_box(&element.inner_html());
    black_box(&element.text());
}

fn bench_comparison(c: &mut Criterion) {
    let mut group = c.benchmark_group("simple_first_selection_comparison");

    for size in SPEED_BENCH_SIZES {
        let content = generate_article_list_html(size);
        group.throughput(Throughput::Bytes(content.len() as u64));

        bench_library(&mut group, "scah", Some(size), &content, 1, |html| {
            let queries = &[Query::first(black_box(QUERY), COMPARISON_SAVE)
                .expect("simple bench selector should parse")
                .build()];

            let store = parse(html, queries).unwrap();
            consume_scah_result(&store);
            1
        });

        let compiled_queries = [Query::first(QUERY, COMPARISON_SAVE)
            .expect("simple bench selector should parse")
            .build()];
        let program = Program::compile(&compiled_queries);
        group.bench_with_input(
            BenchmarkId::new("scah_compiled", size),
            &content,
            |b, html| {
                b.iter(|| {
                    let store = parse_compiled(html, &program).unwrap();
                    consume_scah_result(&store);
                })
            },
        );

        bench_library(&mut group, "tl", Some(size), &content, 1, |html| {
            let dom = tl::parse(html, ParserOptions::default()).unwrap();
            let parser = dom.parser();
            let node_handle = dom.query_selector(QUERY).unwrap().next().unwrap();

            if let Some(node) = node_handle.get(parser) {
                let attributes = node.as_tag().unwrap().attributes();
                black_box(attributes.get("href"));
                black_box(node.inner_html(parser));
                black_box(node.inner_text(parser));
            }
            1
        });

        bench_library(&mut group, "scraper", Some(size), &content, 1, |html| {
            let document = Html::parse_document(html);
            let selector = Selector::parse(QUERY).unwrap();

            let element = document.select(&selector).next().unwrap();
            black_box(element.attr("href"));
            black_box(element.inner_html());
            black_box(element.text().collect::<Vec<&str>>());
            1
        });

        bench_library(&mut group, "lexbor", Some(size), &content, 1, |html| {
            let doc = HtmlDocument::parse(html).expect("Failed to parse HTML");
            let nodes = doc.select(QUERY);

            let node = nodes.first().unwrap();
            black_box(node.text_content());
            black_box(node.inner_html());
            black_box(node.attributes());
            1
        });

        bench_library(&mut group, "lxml", Some(size), &content, 1, |html| {
            let doc = LxmlDocument::new(html).expect("Failed to parse HTML");
            let nodes = doc.select(QUERY);
            let node = nodes.iter().next().unwrap();

            black_box(node.get_attribute("href"));
            black_box(node.inner_html());
            black_box(node.text_content());
            1
        });

        bench_library(&mut group, "lol_html", Some(size), &content, 1, |html| {
            let count = Cell::new(0);
            // The end-tag handler must be 'static, so it shares the text buffer.
            let link_text = Rc::new(RefCell::new(String::new()));
            let mut rewriter = HtmlRewriter::new(
                Settings::new()
                    .append_element_content_handler(element!(QUERY, |el| {
                        black_box(el.get_attribute("href"));
                        count.set(count.get() + 1);
                        let link_text = link_text.clone();
                        el.on_end_tag(end_tag!(move |_| {
                            black_box(link_text.take());
                            Err(Box::new(StopParsing))
                        }))
                    }))
                    .append_element_content_handler(text!(QUERY, |chunk| {
                        link_text.borrow_mut().push_str(chunk.as_str());
                        Ok(())
                    })),
                |_: &[u8]| {},
            );
            let write_result = rewriter.write(html.as_bytes());
            if !stopped_parsing(write_result) {
                rewriter.end().unwrap();
            }
            count.get()
        });
    }
    group.finish();
}

criterion_group!(benches, bench_comparison);
criterion_main!(benches);
