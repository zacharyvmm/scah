#[path = "../support/mod.rs"]
#[allow(dead_code)]
mod support;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use lexbor_css::HtmlDocument;
use lol_html::{HtmlRewriter, Settings, element, text};
use lxml::HtmlDocument as LxmlDocument;
use scah::{Program, parse, parse_compiled};
use scraper::{Html, Selector};
use std::cell::{Cell, RefCell};
use std::hint::black_box;
use support::{
    PRODUCT_DESCRIPTION_GLOBAL_SELECTOR, PRODUCT_DESCRIPTION_SELECTOR, PRODUCT_DESCRIPTION_XPATH,
    PRODUCT_RATING_GLOBAL_SELECTOR, PRODUCT_RATING_SELECTOR, PRODUCT_RATING_XPATH,
    PRODUCT_SELECTOR, PRODUCT_TITLE_GLOBAL_SELECTOR, PRODUCT_TITLE_SELECTOR, PRODUCT_TITLE_XPATH,
    PRODUCT_XPATH, SPEED_BENCH_SIZES, StopParsing, bench_library, comparison_all_query,
    comparison_first_query, generate_product_catalog_html, stopped_parsing,
};
use tl::ParserOptions;

fn consume_product(product: scah::ElementRef<'_, '_, '_>) {
    black_box(product.attribute("class"));
    black_box(product.inner_html());
    black_box(product.text());

    for selector in [
        PRODUCT_TITLE_SELECTOR,
        PRODUCT_RATING_SELECTOR,
        PRODUCT_DESCRIPTION_SELECTOR,
    ] {
        let child = product.get(selector).unwrap().next().unwrap();
        black_box(child.inner_html());
        black_box(child.text());
    }
}

fn consume_all_results(store: &scah::Store<'_, '_>) -> usize {
    let mut count = 0;
    for product in store.get(PRODUCT_SELECTOR).unwrap() {
        consume_product(product);
        count += 1;
    }
    count
}

fn consume_first_result(store: &scah::Store<'_, '_>) {
    consume_product(store.get(PRODUCT_SELECTOR).unwrap().next().unwrap());
}

fn bench_nested_all(c: &mut Criterion) {
    let mut group = c.benchmark_group("nested_all_selection_comparison");

    for size in SPEED_BENCH_SIZES {
        let content = generate_product_catalog_html(size);
        group.throughput(Throughput::Bytes(content.len() as u64));

        bench_library(&mut group, "scah", Some(size), &content, size, |html| {
            let queries = [comparison_all_query()];
            let store = parse(html, &queries).unwrap();

            consume_all_results(&store)
        });

        let all_queries = [comparison_all_query()];
        let all_program = Program::compile(&all_queries);
        group.bench_with_input(
            BenchmarkId::new("scah_compiled", size),
            &content,
            |b, html| {
                b.iter(|| {
                    let store = parse_compiled(html, &all_program).unwrap();
                    consume_all_results(&store);
                })
            },
        );

        bench_library(&mut group, "tl", Some(size), &content, size, |html| {
            let dom = tl::parse(html, ParserOptions::default()).unwrap();
            let parser = dom.parser();
            let products = dom.query_selector(PRODUCT_SELECTOR).unwrap();

            let mut count = 0;
            for handle in products {
                count += 1;
                let node = handle.get(parser).unwrap();
                let tag = node.as_tag().unwrap();
                black_box(tag.attributes().get("class"));
                black_box(node.inner_html(parser));
                black_box(node.inner_text(parser));

                let title = tag
                    .query_selector(parser, "h1")
                    .unwrap()
                    .next()
                    .unwrap()
                    .get(parser)
                    .unwrap();
                black_box(title.inner_html(parser));
                black_box(title.inner_text(parser));

                let rating = tag
                    .query_selector(parser, "span.rating")
                    .unwrap()
                    .next()
                    .unwrap()
                    .get(parser)
                    .unwrap();
                black_box(rating.inner_html(parser));
                black_box(rating.inner_text(parser));

                let description = tag
                    .query_selector(parser, "p.description")
                    .unwrap()
                    .next()
                    .unwrap()
                    .get(parser)
                    .unwrap();
                black_box(description.inner_html(parser));
                black_box(description.inner_text(parser));
            }
            count
        });

        bench_library(&mut group, "scraper", Some(size), &content, size, |html| {
            let document = Html::parse_document(html);
            let product_selector = Selector::parse(PRODUCT_SELECTOR).unwrap();
            let title_selector = Selector::parse("h1").unwrap();
            let rating_selector = Selector::parse("span.rating").unwrap();
            let description_selector = Selector::parse("p.description").unwrap();

            let mut count = 0;
            for product in document.select(&product_selector) {
                count += 1;
                black_box(product.attr("class"));
                black_box(product.inner_html());
                black_box(product.text().collect::<Vec<&str>>());

                let title = product.select(&title_selector).next().unwrap();
                black_box(title.inner_html());
                black_box(title.text().collect::<Vec<&str>>());

                let rating = product.select(&rating_selector).next().unwrap();
                black_box(rating.inner_html());
                black_box(rating.text().collect::<Vec<&str>>());

                let description = product.select(&description_selector).next().unwrap();
                black_box(description.inner_html());
                black_box(description.text().collect::<Vec<&str>>());
            }
            count
        });

        bench_library(&mut group, "lexbor", Some(size), &content, size, |html| {
            let doc = HtmlDocument::parse(html).expect("Failed to parse HTML");

            let mut count = 0;
            for product in doc.select(PRODUCT_SELECTOR).iter() {
                count += 1;
                let attrs = product.attributes();
                black_box(attrs.get("class"));
                black_box(product.inner_html());
                black_box(product.text_content());
            }

            for title in doc.select(PRODUCT_TITLE_GLOBAL_SELECTOR).iter() {
                black_box(title.inner_html());
                black_box(title.text_content());
            }

            for rating in doc.select(PRODUCT_RATING_GLOBAL_SELECTOR).iter() {
                black_box(rating.inner_html());
                black_box(rating.text_content());
            }

            for description in doc.select(PRODUCT_DESCRIPTION_GLOBAL_SELECTOR).iter() {
                black_box(description.inner_html());
                black_box(description.text_content());
            }
            count
        });

        bench_library(&mut group, "lxml", Some(size), &content, size, |html| {
            let doc = LxmlDocument::new(html).expect("Failed to parse HTML");

            let mut count = 0;
            for product in doc.xpath(PRODUCT_XPATH).iter() {
                count += 1;
                black_box(product.get_attribute("class"));
                black_box(product.inner_html());
                black_box(product.text_content());
            }

            for title in doc.xpath(PRODUCT_TITLE_XPATH).iter() {
                black_box(title.inner_html());
                black_box(title.text_content());
            }

            for rating in doc.xpath(PRODUCT_RATING_XPATH).iter() {
                black_box(rating.inner_html());
                black_box(rating.text_content());
            }

            for description in doc.xpath(PRODUCT_DESCRIPTION_XPATH).iter() {
                black_box(description.inner_html());
                black_box(description.text_content());
            }
            count
        });

        bench_library(&mut group, "lol_html", Some(size), &content, size, |html| {
            let count = Cell::new(0);
            let product_text = RefCell::new(String::new());
            let mut rewriter = HtmlRewriter::new(
                Settings::new()
                    .append_element_content_handler(element!(PRODUCT_SELECTOR, |el| {
                        black_box(product_text.take());
                        black_box(el.get_attribute("class"));
                        count.set(count.get() + 1);
                        Ok(())
                    }))
                    .append_element_content_handler(text!(PRODUCT_SELECTOR, |chunk| {
                        product_text.borrow_mut().push_str(chunk.as_str());
                        Ok(())
                    }))
                    .append_element_content_handler(text!(PRODUCT_TITLE_GLOBAL_SELECTOR, |t| {
                        black_box(t.as_str());
                        Ok(())
                    }))
                    .append_element_content_handler(text!(PRODUCT_RATING_GLOBAL_SELECTOR, |t| {
                        black_box(t.as_str());
                        Ok(())
                    }))
                    .append_element_content_handler(text!(
                        PRODUCT_DESCRIPTION_GLOBAL_SELECTOR,
                        |t| {
                            black_box(t.as_str());
                            Ok(())
                        }
                    )),
                |_: &[u8]| {},
            );

            rewriter.write(html.as_bytes()).unwrap();
            rewriter.end().unwrap();
            black_box(product_text.take());
            count.get()
        });
    }

    group.finish();
}

fn bench_nested_first(c: &mut Criterion) {
    let mut group = c.benchmark_group("nested_first_selection_comparison");

    for size in SPEED_BENCH_SIZES {
        let content = generate_product_catalog_html(size);
        group.throughput(Throughput::Bytes(content.len() as u64));

        bench_library(&mut group, "scah", Some(size), &content, 1, |html| {
            let queries = [comparison_first_query()];
            let store = parse(html, &queries).unwrap();

            consume_first_result(&store);
            1
        });

        let first_queries = [comparison_first_query()];
        let first_program = Program::compile(&first_queries);
        group.bench_with_input(
            BenchmarkId::new("scah_compiled", size),
            &content,
            |b, html| {
                b.iter(|| {
                    let store = parse_compiled(html, &first_program).unwrap();
                    consume_first_result(&store);
                })
            },
        );

        bench_library(&mut group, "tl", Some(size), &content, 1, |html| {
            let dom = tl::parse(html, ParserOptions::default()).unwrap();
            let parser = dom.parser();
            let node = dom
                .query_selector(PRODUCT_SELECTOR)
                .unwrap()
                .next()
                .unwrap()
                .get(parser)
                .unwrap();
            let tag = node.as_tag().unwrap();

            black_box(tag.attributes().get("class"));
            black_box(node.inner_html(parser));
            black_box(node.inner_text(parser));

            let title = tag
                .query_selector(parser, "h1")
                .unwrap()
                .next()
                .unwrap()
                .get(parser)
                .unwrap();
            black_box(title.inner_html(parser));
            black_box(title.inner_text(parser));

            let rating = tag
                .query_selector(parser, "span.rating")
                .unwrap()
                .next()
                .unwrap()
                .get(parser)
                .unwrap();
            black_box(rating.inner_html(parser));
            black_box(rating.inner_text(parser));

            let description = tag
                .query_selector(parser, "p.description")
                .unwrap()
                .next()
                .unwrap()
                .get(parser)
                .unwrap();
            black_box(description.inner_html(parser));
            black_box(description.inner_text(parser));
            1
        });

        bench_library(&mut group, "scraper", Some(size), &content, 1, |html| {
            let document = Html::parse_document(html);
            let product_selector = Selector::parse(PRODUCT_SELECTOR).unwrap();
            let title_selector = Selector::parse("h1").unwrap();
            let rating_selector = Selector::parse("span.rating").unwrap();
            let description_selector = Selector::parse("p.description").unwrap();

            let product = document.select(&product_selector).next().unwrap();
            black_box(product.attr("class"));
            black_box(product.inner_html());
            black_box(product.text().collect::<Vec<&str>>());

            let title = product.select(&title_selector).next().unwrap();
            black_box(title.inner_html());
            black_box(title.text().collect::<Vec<&str>>());

            let rating = product.select(&rating_selector).next().unwrap();
            black_box(rating.inner_html());
            black_box(rating.text().collect::<Vec<&str>>());

            let description = product.select(&description_selector).next().unwrap();
            black_box(description.inner_html());
            black_box(description.text().collect::<Vec<&str>>());
            1
        });

        bench_library(&mut group, "lexbor", Some(size), &content, 1, |html| {
            let doc = HtmlDocument::parse(html).expect("Failed to parse HTML");

            let product = doc.select(PRODUCT_SELECTOR);
            let product = product.first().unwrap();
            let attrs = product.attributes();
            black_box(attrs.get("class"));
            black_box(product.inner_html());
            black_box(product.text_content());

            let title = doc.select(PRODUCT_TITLE_GLOBAL_SELECTOR);
            let title = title.first().unwrap();
            black_box(title.inner_html());
            black_box(title.text_content());

            let rating = doc.select(PRODUCT_RATING_GLOBAL_SELECTOR);
            let rating = rating.first().unwrap();
            black_box(rating.inner_html());
            black_box(rating.text_content());

            let description = doc.select(PRODUCT_DESCRIPTION_GLOBAL_SELECTOR);
            let description = description.first().unwrap();
            black_box(description.inner_html());
            black_box(description.text_content());
            1
        });

        bench_library(&mut group, "lxml", Some(size), &content, 1, |html| {
            let doc = LxmlDocument::new(html).expect("Failed to parse HTML");

            let products = doc.xpath(PRODUCT_XPATH);
            let product = products.iter().next().unwrap();
            black_box(product.get_attribute("class"));
            black_box(product.inner_html());
            black_box(product.text_content());

            let titles = doc.xpath(PRODUCT_TITLE_XPATH);
            let title = titles.iter().next().unwrap();
            black_box(title.inner_html());
            black_box(title.text_content());

            let ratings = doc.xpath(PRODUCT_RATING_XPATH);
            let rating = ratings.iter().next().unwrap();
            black_box(rating.inner_html());
            black_box(rating.text_content());

            let descriptions = doc.xpath(PRODUCT_DESCRIPTION_XPATH);
            let description = descriptions.iter().next().unwrap();
            black_box(description.inner_html());
            black_box(description.text_content());
            1
        });

        bench_library(&mut group, "lol_html", Some(size), &content, 1, |html| {
            let count = Cell::new(0);
            let product_text = RefCell::new(String::new());
            let mut rewriter = HtmlRewriter::new(
                Settings::new()
                    .append_element_content_handler(element!(PRODUCT_SELECTOR, |el| {
                        black_box(product_text.take());
                        black_box(el.get_attribute("class"));
                        count.set(count.get() + 1);
                        Ok(())
                    }))
                    .append_element_content_handler(text!(PRODUCT_SELECTOR, |chunk| {
                        product_text.borrow_mut().push_str(chunk.as_str());
                        Ok(())
                    }))
                    .append_element_content_handler(text!(PRODUCT_TITLE_GLOBAL_SELECTOR, |t| {
                        black_box(t.as_str());
                        Ok(())
                    }))
                    .append_element_content_handler(text!(PRODUCT_RATING_GLOBAL_SELECTOR, |t| {
                        black_box(t.as_str());
                        Ok(())
                    }))
                    .append_element_content_handler(text!(
                        PRODUCT_DESCRIPTION_GLOBAL_SELECTOR,
                        |t| {
                            black_box(t.as_str());
                            Err(Box::new(StopParsing))
                        }
                    )),
                |_: &[u8]| {},
            );

            let write_result = rewriter.write(html.as_bytes());
            if !stopped_parsing(write_result) {
                rewriter.end().unwrap();
            }
            black_box(product_text.take());
            count.get()
        });
    }

    group.finish();
}

criterion_group!(benches, bench_nested_all, bench_nested_first);
criterion_main!(benches);
