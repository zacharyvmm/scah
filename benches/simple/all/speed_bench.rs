#[path = "../../support/mod.rs"]
#[allow(dead_code)]
mod support;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use scah::{Program, Query, Save, parse, parse_compiled};
use std::hint::black_box;
use support::links::{self, QUERY, consume_scah_results};
use support::{COMPARISON_SAVE, SPEED_BENCH_SIZES, bench_library, generate_article_list_html};

fn bench_comparison(c: &mut Criterion) {
    let mut group = c.benchmark_group("simple_all_selection_comparison");

    for size in SPEED_BENCH_SIZES {
        let content = generate_article_list_html(size);
        group.throughput(Throughput::Bytes(content.len() as u64));

        group.bench_with_input(
            BenchmarkId::new("scah_query_build_only", size),
            &size,
            |b, _| {
                b.iter(|| {
                    let query = Query::all(black_box(QUERY), Save::all())
                        .expect("simple bench selector should parse")
                        .build();
                    black_box(query);
                })
            },
        );

        let save_none_queries = &[Query::all(QUERY, Save::none())
            .expect("simple bench selector should parse")
            .build()];
        group.bench_with_input(
            BenchmarkId::new("scah_parse_prebuilt_save_none", size),
            &content,
            |b, html| {
                b.iter(|| {
                    let store = parse(black_box(html), black_box(save_none_queries)).unwrap();
                    black_box(store);
                })
            },
        );

        let save_inner_html_queries = &[Query::all(QUERY, Save::only_inner_html())
            .expect("simple bench selector should parse")
            .build()];
        group.bench_with_input(
            BenchmarkId::new("scah_parse_prebuilt_save_inner_html", size),
            &content,
            |b, html| {
                b.iter(|| {
                    let store = parse(black_box(html), black_box(save_inner_html_queries)).unwrap();
                    black_box(store);
                })
            },
        );

        let save_text_queries = &[Query::all(QUERY, Save::only_text())
            .expect("simple bench selector should parse")
            .build()];
        group.bench_with_input(
            BenchmarkId::new("scah_parse_prebuilt_save_text", size),
            &content,
            |b, html| {
                b.iter(|| {
                    let store = parse(black_box(html), black_box(save_text_queries)).unwrap();
                    consume_scah_results(black_box(&store));
                })
            },
        );

        let save_all_queries = &[Query::all(QUERY, Save::all())
            .expect("simple bench selector should parse")
            .build()];
        group.bench_with_input(
            BenchmarkId::new("scah_parse_prebuilt_save_all", size),
            &content,
            |b, html| {
                b.iter(|| {
                    let store = parse(black_box(html), black_box(save_all_queries)).unwrap();
                    consume_scah_results(black_box(&store));
                })
            },
        );

        for (library, scrape) in links::LIBRARIES {
            bench_library(&mut group, library, Some(size), &content, size, scrape);
        }

        let compiled_queries = [Query::all(QUERY, COMPARISON_SAVE)
            .expect("simple bench selector should parse")
            .build()];
        let program = Program::compile(&compiled_queries);
        group.bench_with_input(
            BenchmarkId::new("scah_compiled", size),
            &content,
            |b, html| {
                b.iter(|| {
                    let store = parse_compiled(html, &program).unwrap();
                    consume_scah_results(&store);
                })
            },
        );
    }
    group.finish();
}

criterion_group!(benches, bench_comparison);
criterion_main!(benches);
