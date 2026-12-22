# Benchmarks

## Layout

| Path | Contents |
| ---- | -------- |
| `simple/`, `nested/`, `spec/` | Cross-library comparisons (scah vs `lol_html`, `tl`, lexbor, `scraper`, lxml) |
| `macro/` | Runtime query builder vs the `query!` macro (currently disabled in `Cargo.toml`) |
| `text_extraction/` | Text-mode throughput and memory, plus the text performance gate |
| `cursor_dominance/`, `sibling/`, `structural/`, `ordinary_gate/` | Parser engine workloads; `ordinary_gate` backs the sibling performance gate |
| `element_tape/`, `escape_scanner/`, `tag_classification/`, `tape_indexer/` | Microbenchmarks for internal design experiments; `tape_indexer` compares tag-indexing strategies |
| `experiments/` | Same-process comparisons for design experiments; `experiments/arrow/` compares Arrow export with the Python handle API |
| `gates/` | Scripts that compare a pull request against its base revision in CI; `gates/bindings/` holds the Python and Node workloads |
| `profiling/` | `capacity_profile`, a harness for measuring allocation peaks under valgrind massif |
| `notes/` | Write-ups of past performance experiments and proposals |
| `layout/` | Scripts that separate code-layout effects from code changes (see below) |
| `comparison.json` | What the published comparison measures: libraries, omissions, limits, and the pinned WHATWG input |
| `results/` | Published comparison results, one JSON file per suite and scenario |
| `report/` | Converts raw benchmark output into `results/` and renders the README tables |

The binding comparisons live with their bindings: Python in
`crates/bindings/scah-python/benches/` (pytest-benchmark), Node in
`crates/bindings/scah-node/benchmark/` (mitata on Bun), Java in
`crates/bindings/scah-java/benchmark/` (JMH), and C# in
`crates/bindings/scah-csharp/Scah.Benchmarks/` (BenchmarkDotNet).

## What the comparison measures

One timing covers building the query, parsing the document, and reading every
match: the `href`, inner HTML, and text of links, and the inner HTML and text
of product cards and their fields. (Java and C# also look up an `href` on the
cards, and Rust their `class`.) Every suite generates the same synthetic
documents. It answers "how long does this library take to give me these fields
from a string in memory?". Three things follow from that:

- A library that has no accessor for a field reads the closest thing it has.
  `comparison.json` lists each case, and the README tables repeat it.
- The "first" scenarios compare stopping early with parsing everything, so
  their multipliers grow with the document. They describe 10,000 elements, not
  a fixed speedup.
- Reading fewer fields can change the order. lol_html finds the first link
  faster than scah when only its `href` is read, and slower when its text is
  too; see the [December 2026 audit](notes/comparison-audit-2026-12-22.md).

Before timing a library, each harness runs the timed code once and fails if it
finds the wrong number of elements. A library that can't find them all is left
out of that scenario, with the reason under the table. scah's `text` separates
blocks and collapses whitespace like a browser's `innerText`, where most
libraries return `textContent`; that difference is accepted.

The mean is each tool's own: criterion, JMH, and pytest-benchmark average every
sample, mitata drops its two fastest and two slowest, and BenchmarkDotNet drops
upper outliers. The standard deviation describes one run. It says nothing about
a rerun on another day: the Java flat scenario has moved between 6.1 and 7.0 ms
on one laptop. Criterion and pytest-benchmark run every library in one process;
the others give each its own. Compare libraries within a table, not times
between tables: each suite has its own tool.

## Running

The WHATWG scenario parses a local copy of the HTML specification:

```bash
just download-html-spec-bench
```

The specification changes daily, so this fetches one archived copy and checks
its SHA-256 against `comparison.json`. To move to a newer copy, change its URL,
hash, and link count there and the link count in each harness, then rerun every
suite.

To measure the cost of scanning the same page for twelve independent
selectors, run the query batching comparison. It checks that each selector
returns the same inner HTML in the same order, then times twelve separate
parses and one combined parse. Both cases reuse the queries.

```bash
cargo bench -p scah-benches --bench speed_bench_spec_all_links -- whatwg_query_batch
```

Run a single Rust comparison while iterating:

```bash
just bench-rust-simple-all   # or bench-rust-first, bench-rust-nested, bench-rust-whatwg
```

Record published results and refresh the README tables in one go (needs
`cargo-criterion`, `bun`, `uv`, `dotnet` (SDK 10), and JDK 22 or newer on
`PATH` or `JAVA_HOME`; install the first with `cargo install cargo-criterion`):

```bash
just bench
```

This checks the tools up front, rebuilds the Node and Python bindings in release
mode, runs every suite into `results/`, and regenerates the README tables. The
suites can also run one at a time with `just bench-rust`, `just bench-node`,
`just bench-python`, `just bench-java`, `just bench-csharp`, and
`just bench-readme`.

Commit the updated `results/` files together with the README changes. Each
file records the date, commit, OS, CPU, and runtime of its run; record results
on an otherwise idle machine. The lockfiles, `pom.xml`, and `.csproj` at that
commit give every library's version, so run from a clean checkout.

`report.py` rejects a run that misses a library, has an invalid timing, or used
another copy of the specification, and leaves the published files as they were.

To check the harnesses without timing anything, as CI does:

```bash
cargo bench -p scah-benches --bench speed_bench_simple_all -- --test
(cd crates/bindings/scah-node && bun benchmark/bench.ts --check)
(cd crates/bindings/scah-python && uv run --extra bench pytest benches --benchmark-disable)
```

Memory benchmarks use gungraun (Valgrind) and run only on Linux:

```bash
cargo bench -p scah-benches --features linux-memory-benches --bench memory_bench_simple_all
```

## Code layout

The parse loop is sensitive to where the linker places its code. On Intel
CPUs the share of its µops served from the decoded-µop cache moves by over 20
points between builds that differ only in function order, and its speed moves
with it. A comparison of one build per side, as the CI gates make, can
therefore show a few percent in either direction that no source change
caused. Two scripts help tell the difference:

```bash
# Mean change of this checkout vs a base revision over 4 shuffled layouts
just layout-compare origin/main 4

# The same tree with and without the `#[cold]`/`#[inline(never)]` hints
CANDIDATE_RUSTFLAGS="--cfg scah_no_layout_hints" just layout-compare HEAD 4

# Which functions PGO places in .text.hot / .text.unlikely
just pgo-sections
```

`compare.sh` reports each build's IPC and µop-cache share when `perf` can
read hardware counters (`kernel.perf_event_paranoid` 2 or lower).

The layout hints in `crates/scah/src/parser.rs` move rarely run paths
(raw text, mismatched close tags, implied closes, end of input, errors) out
of the parse loop. They are written as
`#[cfg_attr(not(scah_no_layout_hints), cold, inline(never))]`, so building
with `RUSTFLAGS="--cfg scah_no_layout_hints"` removes all of them: use it to
check that they still help, or to train PGO without them and compare its
verdict from `pgo-sections.sh` with where the hints are.

## Result format

`results/<suite>/<scenario>.json` holds the runs behind the README tables, all
from one headline machine per suite. Reruns of the same commit on other
machines use the same layout under `results/other-machines/<machine>/`. In
both, `suite` is `rust`, `python`, `node`, `java`, or `csharp`:

```json
{
  "schema_version": 1,
  "suite": "rust",
  "scenario": "simple-all",
  "title": "Every <a> in a flat list of <div><a> pairs",
  "unit": "ms",
  "environment": {
    "date": "2026-06-06",
    "commit": "…",
    "dirty": false,
    "os": "Linux 7.0.0",
    "arch": "x86_64",
    "cpu": "…",
    "runtime": "rustc 1.98.1"
  },
  "results": [
    { "library": "scah", "size": 10000, "mean": 1.92, "stdev": 0.01, "samples": [1.91, 1.93] }
  ]
}
```

`mean`, `stdev`, and `samples` are milliseconds per parse-and-query; the first
two can be recomputed from `samples`. `size` is the number of generated elements
for synthetic inputs and `null` for real documents, whose files also record
`environment.input_sha256`.

Runs before December 2026 have no `samples` or input hash. `earlier_runs` in
`comparison.json` records, by commit, how each differs from the current
harness; the README tables show those notes until the suite is rerun.
