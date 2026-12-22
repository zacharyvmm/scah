# Changelog

All notable changes to scah are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versions apply to the
Rust crates and the Python, npm, .NET, and Java packages together.

## [Unreleased]

### Fixed

- The cross-library benchmarks compare equal work: every library now reads the
  attribute, text, and inner HTML it can, selectolax also runs on its Lexbor
  backend, and libraries that miss links in the WHATWG specification are left
  out of that column. The specification is pinned by hash. The published tables
  still come from October 2026 and list where those runs differed.

## [0.2.0] - 2026-12-21

Python and JavaScript code keeps working, except that a query without matches
now gives an empty list instead of `None`/`null` or an error (see the last
breaking change). Rust code that reads results needs the changes in
[Migrating from 0.1](#migrating-from-01).

### Breaking

- The cursor engine and `QueryMultiplexer` are removed. `XHtmlParser::new` and
  `XHtmlParser::with_capacity` take the query slice directly, and debug trace
  events describe compiled steps instead of cursors. ([#95])
- Results are stored in flat tables. `Element` no longer has `next_sibling` or
  `first_child_query`, and `Store::push`, `Store::queries`, `QueryNode`, and
  `QueryId` are removed. An element saved by a nested query under several
  parent matches is stored once and listed under each of them. ([#97])
- `Position`, the `QuerySpec` navigation methods, `Transition::next`, and
  `exit_at_section_end` are removed from the query IR; `QuerySpec` only exposes
  query data. ([#98])
- `Element` is replaced by `ElementRef`, a handle to a row of the store.
  Fields become methods (`name()`, `class()`, `id()`, `inner_html()`), and
  accessors no longer take the store: `element.text()`,
  `element.attribute("href")`, `element.get(selector)`. `Store::get` and
  `Store::query` return `Elements`, an iterator of handles, and the public
  `Store::elements` and `Store::attributes` fields give way to
  `Store::element(id)`, `Store::elements()`, and `Store::len()`.
  `element.attributes()` returns `Attributes`, an iterator over the same
  attributes as before (all but the `class` and `id` that have their own
  methods), instead of a slice. ([#100])
- HTML of 4 GiB or more returns `ParseError::InputTooLarge`. ([#100])
- `XHtmlParser::next` panics if stepped over a different source than its
  first call. ([#100])
- The `scah-reader` crate is replaced by `scah-html`, which also holds the tag
  lexer and the open-element tree. `Attribute`, `TagId`, `AttributeMask`, and
  `Reader` move there from `scah-query-ir`, and `scah-macros` no longer exports
  `simd_nibble_tables!`. `scah` still re-exports `Reader`, `Attribute`, and
  `XHtmlElement`. ([#112])
- `Reader` only reads UTF-8, so it can no longer return a string that is not
  valid UTF-8: `Reader::from_bytes` returns an error for other bytes,
  `Reader::source_str` returns `&str`, and `Reader::slice` panics on a range
  that splits a character. `XHtmlElement::parse_attributes` is `unsafe`,
  because the attributes it lists point into a tape it doesn't borrow.
  ([#112])
- The result store moves to a new `scah-store` crate, which knows nothing of
  queries. The `scah` API is unchanged except for the debug trace:
  `Store::trace` is removed, and `scah::debug::parse_traced` returns the store
  together with its `TraceStore`. ([#113])
- Parse tracing needs the new `trace` cargo feature instead of a debug build.
  With it, `scah::debug::parse_traced` is available in release builds too;
  without it, debug builds no longer record a trace, so they parse faster.
  The `otel` feature now implies `trace`, so it emits events in release
  builds instead of silently doing nothing. ([#133], [#145])
- A query that matched nothing has empty results instead of none.
  `Store::get`, `Store::query`, `ElementRef::get`, and `ElementRef::nested`
  return an empty `Elements` (and `Store::results`, `query_results`,
  `child_results`, and `nested_results` an empty slice), and return `None`
  only for a selector or index that is not a query. In Python and
  JavaScript, `store.get` and `store.query` return `[]` instead of
  `None`/`null`, and `Element.get` returns `[]` instead of raising when its
  child query matched nothing under that element; it still raises for a
  selector that is not one of its child queries. The C, .NET, Java, and Arrow
  lookups added in this release follow the same rule: `scah_store_get`,
  `scah_store_query`, and `scah_element_get` give an empty list rather than
  NULL for a query without matches, the .NET and Java lookups throw for a
  selector or index that is not a query rather than returning an empty list,
  and `Store.to_arrow` and `scah_store_export_arrow` reject such a selector
  rather than exporting an empty table. ([#132])
- `ElementRef::class`, `id`, and `attribute` return `&'store str`, and
  `Attributes` yields `Attribute<'store>`, because a value with character
  references is decoded into a buffer the store keeps. `Store::field_range`
  returns the buffer of each value, which for attributes may be the new
  `Buffer::Attributes`, and `Field::buffer` is removed. The HTML entity
  decoder and its generated table move from `scah` to `scah-html`. ([#138], [#152])
- `XHtmlParser::trace_parse_started` is no longer public. It was an internal
  hook of `parse`; `scah::debug::parse_traced` still records the
  `ParseStarted` event. ([#186])
- `TraceEvent::ElementSaved::parent_id` is an `Option<ElementId>`, `None` for
  a result listed under the document, which `TraceStore::to_jsonl` writes as
  `"parent_id":null` instead of `4294967295`. ([#186])
- `scah` no longer exports the undocumented `scah_trace!` and
  `mut_prt_unchecked!` macros. ([#161])
- `StepPlan::first: bool` is replaced by `StepPlan::kind: SelectionKind`, so
  `plan.first` becomes `plan.kind == SelectionKind::First`. The unused
  `Program::transition`, `Program::has_children` (use `StepPlan::has_children`),
  and `Program::step_count` are removed, along with the `program::bits` helpers
  `clear`, `intersects`, `and_assign`, and `and_not_assign`. ([#183])
- `LazyQueryBuilder::to_query`, which panicked on an invalid selector, is
  removed. Call `try_to_query`, whose safety contract is now documented.
  ([#163])
- `Reader::peek_at`, `Reader::next_while`, `Reader::match_ignore_case`,
  `Reader::preceding_bytes_eq`, and `XHtmlElement::is_self_closing` are
  removed. Nothing in scah used them. ([#184])
- `Combinator::try_from(&mut Reader)` and the `From<&mut Reader>` impls for
  `ElementPredicate` and `AttributeSelection` are removed. Only tests called
  them: `Combinator::try_from` read combinators by its own rules, accepting
  `|` and a leading `+` that selectors reject, and the `From` impls panicked
  on an invalid selector. Parse selectors with `Query::all`, `Query::first`,
  or `ElementPredicate::try_from`, which return an error. ([#188])
- JavaScript `QueryBuilder.all`, `first`, and `then` return the builder they
  were called on, as in Python, instead of a copy of it. After
  `const b = a.all('y'); a.first('z')`, `b === a` and both hold `y` and `z`.
  A `then` callback that returns something other than an array of
  `QueryBuilder` now throws instead of reading the wrong object. ([#189])

### Added

- `Store::query(index)` and `ElementRef::nested(index)` select results by
  query position, and `Store::results`, `query_results`, `child_results`, and
  `nested_results` return element ids. Python and Node gain `Store.query`.
  ([#97], [#100])
- `parse_compiled` and `parse_compiled_without_text_capture` run a `Program`
  compiled once with `Program::compile`, for parsing many documents with the
  same queries. ([#98])
- A C ABI in `crates/bindings/scah-c`, with a generated `scah.h` header and
  C and C++ smoke tests. It shares its owned query and store handles with the
  Python and Node bindings. ([#48], [#49], [#53])
- `scah_store_query` looks up C results by query position, like
  `Store.query` in Python and Node. `crates/bindings/native/build.sh` builds
  `libscah_c` for Linux (glibc 2.17+ and musl), macOS, and Windows on x64 and
  arm64. ([#122])
- A .NET binding, the `Scah` NuGet package, in `crates/bindings/scah-csharp`.
  It calls the C ABI through `LibraryImport`, targets .NET 8 and newer, is
  Native AOT-compatible, and ships the native library for every platform
  `libscah_c` builds for. ([#123])
- A Java binding, `io.github.zacharyvmm:scah`, in `crates/bindings/scah-java`.
  It calls the C ABI through the Foreign Function and Memory API on Java 22
  and newer, and extracts the native library for its platform from the jar.
  ([#124]) On Java 11 to 21 it uses JNI, through `crates/bindings/scah-jni`.
  ([#125])
- `scah_parse_utf16`, and `ScahHtml` for UTF-16 that arrives in pieces, parse
  UTF-16 HTML, encoding it as UTF-8 straight into the store's copy in one
  pass. The .NET and Java bindings parse strings through them, which makes
  the conversion two to three times faster; Java now replaces lone
  surrogates with U+FFFD rather than `?`. ([#130])
- Arrow export: `Store.to_arrow()` in Python and `scah_store_export_arrow` in C
  hand matches over as an Arrow table whose string columns point into the
  parsed HTML and text buffers, ready for polars, pyarrow, DuckDB, and other
  Arrow consumers. In Rust, `Store::field_range` and `Store::buffer` read any
  string field as a byte range of the buffer it lives in.
- `scah.polars.parse(expr, query)` runs a query on every HTML document in a
  polars String column, as a polars expression plugin: in Rust, on polars'
  threads, in eager, lazy, and streaming queries. Each document gives a
  `list[struct]` of matches (`struct` for `Query.first`), with child sections
  nested as fields named by their selector. Install with `scah[polars]`.
- Python's `save` argument is optional, as in JavaScript: `Query.all`,
  `Query.first`, and the `all` and `first` of `QueryBuilder` and
  `QueryFactory` default to `Save.none()`, which keeps the name and
  attributes, so `Query.all("a[href]").build()` works. ([#141])

### Changed

- Queries run as one compiled bitset automaton instead of per-query cursors:
  every query, section, and selector-list alternative is compiled into one
  `Program`, and each open element carries a few bitsets. Deeply nested
  descendant chains and nested `.then()` scopes parse up to 15x faster, and
  parsing documents with no matches is about 14% faster. ([#94], [#95])
- Tag names are resolved once per tag to a one-byte id that drives parser,
  text, and selector lookups. ([#96])
- The parser reads quoted assignments such as `href="/about"` in one step
  after reading the attribute name.
- Saved elements are stored as columns of 32-bit spans, one per saved field,
  and a column exists only if some query saves that field. Attributes are two
  columns of key and value spans, `class` and `id` included, so an element
  without attributes stores nothing for them. ([#100])
- A dropped `Store` keeps its allocations, up to 32 MiB, for the next parse on
  the same thread, so parsing many documents in a loop no longer allocates
  and page-faults a fresh store each time. ([#100])
- Normalized text extraction copies long runs of prose with single spaces
  directly when they need no entity decoding or whitespace changes.
- Tags that end right after their name, such as `<div>`, skip attribute
  parsing in every parse, and rarely taken paths leave the parse loop. On
  documents of empty `div`s, parsing is about 16% faster. ([#102])
- Full parses detect the end of the document during the next tag search,
  skipping a check for trailing whitespace after every tag.
- Documents the adaptive policy indexes ahead are now indexed with a SIMD
  structural tape (via simdlex) instead of the full-document event index,
  which is removed. The tape records every `<`, `>`, and quote, and is built
  lazily in windows, so a parse that stops early only indexes what it read.
  Dense documents keep the rolling indexer. On a 409 KB prose page, finding
  every link is about 1.9× faster. ([#115])
- Documents scanned one tag at a time now search directly for delimiters.
  Long quoted attributes no longer require a buffer of delimiter masks.
- Python wheels and Node addons are built with profile-guided optimization,
  trained through each binding on `crates/bindings/pgo`. On the binding
  performance gate's workloads, Python parses 19–22% faster and Node 7–12%
  faster. Every wheel is now built on a native runner. ([#117])
- Python's `parse` releases the GIL while it parses, so parses from several
  Python threads run in parallel. On 8 threads, parsing a batch of 64 KB pages
  is 4× faster than before; single-threaded parsing is unchanged.
- Python's query classes have public names: `QueryBuilder`, `QueryFactory`,
  and `CompiledQuery` (what `build()` returns) instead of `PyQueryBuilder`,
  `PyQueryFactory`, and `PyQuery`, all in module `scah`. A `CompiledQuery`
  prints as `CompiledQuery('main > section', 2 child queries)` instead of
  the compiled IR. ([#141])
- TypeScript: `build()` returns, and `parse` takes, a `CompiledQuery`
  instead of `JsQuery`; `then`'s callback takes a `QueryFactory`, and
  `Store.get` and `Store.query` return `Element` arrays. `JsQuery` and the
  other `Js` type aliases remain. ([#141])
- An open tag finds the `p`, `li`, `option`, table row or cell it implicitly
  closes, and the scope barriers that stop it, from an index kept by the
  open-element stack instead of walking the stack. Nesting `div`s or
  `section`s, which close an open `p`, no longer costs time quadratic in the
  depth: 4,096 nested `section`s parse about 26× faster. ([#121])
- An end tag that doesn't close the current element finds the element it
  closes from per-name chains of open elements instead of walking the stack.
  End tags that match nothing open, or only elements behind a scope barrier,
  no longer cost time quadratic in the depth: 16,384 nested `div`s followed by
  as many stray `</span>`s parse about 160× faster. ([#149], [#151])
- Type stubs are more precise; runtime behavior is unchanged. In Python,
  `QueryBuilder.then` takes a
  `Callable[[QueryFactory], Sequence[QueryBuilder]]` and `Element.attributes`
  is a `dict[str, str | None]`. In TypeScript, `Element.attributes` and
  `JsonElement.attributes` are `Partial<Record<string, string | null>>` instead of
  `object`. A valueless attribute such as `disabled` reads as `None`/`null`.
  Missing attributes have no own property in JavaScript.
  ([#190])

### Deprecated

- `scah.PyQuery`, `scah.PyQueryBuilder`, and `scah.PyQueryFactory` are
  aliases of the renamed classes that warn when used. ([#141])

### Documentation

- Guides for [selector support](docs/selectors.md),
  [text extraction](docs/text-extraction.md), and
  [architecture](docs/architecture.md), and runnable examples in
  `crates/scah/examples`.
- `Query`, `QueryBuilder`, `SelectorParseError`, and `query!` are documented,
  and the crate overview no longer lists shipped selectors as unsupported.

### Fixed

- Character references in attribute values are decoded, as in a browser.
  Selectors compare decoded values, so `[title="&"]` matches `title="&amp;"`
  and `[title="&amp;"]` no longer does; this covers `#id`, `.class`, every
  attribute operator, and the `i` and `s` flags. `attribute()`, `attributes()`,
  `id()`, and `class()` return decoded values in every binding, the C ABI,
  and Arrow and polars exports. Values without `&` are still slices of the
  HTML. Parsing does no extra work: values are decoded when read, and
  matching decodes only compared values that contain `&`. ([#138], [#152])
- Attribute values read and match as a browser's tokenizer sees them: a CR
  or CRLF written in the HTML is LF, and a NUL is U+FFFD, so
  `title="a<CR><LF>b"` reads as `a\nb` and `[lang="x\u{FFFD}y"]` matches
  `lang="x<NUL>y"`. A CR from a reference such as `&#13;` stays CR. This
  covers the same reads, bindings, exports, and selectors as the character
  reference decoding above; values without `&`, CR, or NUL are still slices
  of the HTML. ([#153], [#154])
- End tags with attributes, such as `</div class=x>`, close their element.
  ([#92], [#96])
- A `/` ends a tag name, so `<x/y>` opens `x` and `</x/y>` closes it.
  ([#96])
- Elements left open when the input ends right after a tag, optionally
  followed by whitespace, keep their saved content. ([#93], [#96])
- Queries with the same selector string keep separate results; `Store::get`
  returns the first query with that selector. ([#91], [#97])
- Python and Node elements could read freed memory after their `Store` was
  garbage collected. Elements now keep the parsed HTML and queries alive.
  ([#50], [#51])
- In Python, `dict(element)` emitted a `DeprecationWarning` and copied the
  text into a `text_content` key, because `Element.keys()` listed the
  deprecated field. `keys()` no longer lists it; `element["text_content"]`
  still works, with its warning. ([#141])
- The `otel` feature no longer prints every trace event to stdout; events only
  go to `tracing`, at `debug` level on the `scah::trace` target. ([#146], [#147])
- Nested queries reject `:scope + p` and `:scope ~ p` when built instead of
  accepting selectors that can never match, and `query!` rejects them at
  compile time. A leading `+ p` or `~ p` in a nested query now explains that
  nested queries only match inside their parent match. ([#131])
- A query built with `Query::all` or `Query::first` and added under `.then()`
  or `QueryBuilder::append` follows the same `:scope` rules as one built with
  the `.then()` factory, `query!`, or the bindings. `Query::all("> :scope.foo",
  ...)` returned from `.then()` was accepted and matched nothing; it is now
  rejected with "compound :scope anchors are not supported", at the same byte
  as through the factory. The factory and `query!` applied the leading
  `:scope` rule twice, so `:scope :scope > b` matched the parent's `b`
  children and `:scope :scope` or `:scope :scope.foo` were rejected; all three
  are now accepted and match nothing, as in a browser, chained/appended
  builders, and the bindings. ([#187])
- Selector error positions are byte offsets into the whole selector. An error
  in a later alternative of a selector list, or inside a pseudo-class argument
  such as `:not(...)` or `:nth-child(... of S)`, counted from the start of that
  alternative or argument, and leading whitespace was not counted, so
  `Query::all("h2, + p", ...)` reported byte 0 for the `+` at byte 4. An empty
  alternative, as in `a,,b`, now points at its comma instead of byte 0. The
  Python and JavaScript error messages carry the same corrected position.
  `query!` reports an error in a nested selector on that selector's literal
  instead of the outermost one, so the byte in the message refers to the
  string the error is shown on. ([#143], [#150])
- `query!` reported "too many segments" for a save expression with too few
  path segments, such as `all()`. Any path other than `Save::<constructor>()`
  now gets an error that names the expected form. ([#178])
- `scah_html_push_utf16` with a NULL `units` and a non-zero length reported
  `` `html` must not be NULL `` instead of naming `units`. ([#159])
- Java reports the same messages on JNI as on the Foreign Function and Memory
  API: a contained panic is `internal panic in scah: …` rather than
  `scah panicked: …`. HTML of 4 GiB or more fails with
  `HTML input must be shorter than 4 GiB`, as Rust's `ParseError` says, in
  every binding, rather than `the HTML is 4 GiB or longer` when the C ABI or
  JNI caught it before parsing. ([#159])

### Migrating from 0.1

Results are now read through `ElementRef` handles that carry the store with
them, so accessors are methods and no longer take `&store`:

| 0.1 | 0.2 |
| --- | --- |
| `element.name`, `element.class`, `element.id`, `element.inner_html` | `element.name()`, `element.class()`, `element.id()`, `element.inner_html()` |
| `element.text(&store)`, `element.raw_text(&store)` | `element.text()`, `element.raw_text()` |
| `element.attribute(&store, "href")` | `element.attribute("href")` |
| `element.attributes(&store)`, a slice | `element.attributes()`, an iterator |
| `element.get(&store, "a")` | `element.get("a")` |
| `store.get("a")`, an iterator of `&Element` | `store.get("a")`, an `Elements` iterator of `ElementRef` |
| `store.elements`, `store.attributes` | `store.elements()`, `store.element(id)`, `store.len()` |
| `store.trace` | `scah::debug::parse_traced(html, queries)`, with the `trace` feature |

`Elements` is an `ExactSizeIterator`, so `.len()` gives the number of matches
without consuming it. A query that matched nothing gives `Some` of an empty
`Elements` rather than `None`, so `store.get("a").unwrap()` no longer panics
on a document without matches; `None` means no query has that selector.

## [0.1.0] - 2026-10-01

Follows 0.0.21. The minor version moves because of the breaking text changes below.

### Breaking

- **`text` replaces `text_content` and produces different output.** See
  [Migrating from `text_content`](#migrating-from-text_content). ([#56], [#59], [#60])
- `Save::all()` now captures `inner_html`, `raw_text`, and `text`, which does
  more work than the previous two-field `Save::all()`. Use `Save::only_text()`
  or `Save::only_raw_text()` when you need one representation.

### Added

- Adjacent (`+`) and general (`~`) sibling combinators, evaluated in a single
  pass without retaining earlier siblings. ([#40], [#41])
- Universal selectors, selector lists, attribute value flags (`i`, `s`),
  `:not()`, `:is()`, `:where()`, child and type ordinals (including
  `:nth-child(An+B of S)`), `:root`, and `:scope`. ([#64], [#65], [#66])
- `raw_text` / `rawText`: source-preserving descendant text. ([#56])
- Normalized `text` with HTML character reference decoding, generated from the
  WHATWG entity table. ([#55], [#56])
- `Save::name_only()` for capturing element names without attributes. ([#35])

### Changed

- Only the attributes that active queries need are parsed. ([#34], [#35])
- SIMD tag indexing that adapts to document density and query lifetime. ([#36], [#37], [#38])
- Finished query runners are skipped during dispatch. ([#42], [#45])
- Parsing without text capture no longer pays for text-capture code, and text
  extraction overhead is lower. ([#57], [#68])
- The crates declare a minimum supported Rust version of 1.88. ([#73])
- Releases publish through trusted publishing, so all npm packages, including
  the per-platform binaries, carry provenance. ([#79])

### Deprecated

- Rust: `Save::only_text_content()` and `Element::text_content()`.
- Python: `Save.only_text_content()`, `Save(text_content=...)`, and
  `Element.text_content`. These emit `DeprecationWarning`.
- Node: the `textContent` save option and `Element.textContent`.

The aliases return the new normalized `text`. They do not restore the old
output.

### Fixed

- Selector edge cases and Python error handling. ([#25])

### Migrating from `text_content`

`text` is not a renamed `text_content`. It decodes character references, omits
`script`, `style`, `template`, and `[hidden]` subtrees, inserts structural line
and table-cell boundaries, and applies different whitespace rules. Code that
compares, hashes, indexes, or persists extracted text should treat this as a
data migration.

For example, extracting the text of `main` from:

```html
<main><p>A&nbsp;&amp; B</p><div hidden>secret</div><p>C</p></main>
```

```text
old text_content: "A&nbsp;&amp; B secret C"
new text:         "A\u{00A0}& B\nC"
```

| Before | After |
| ------ | ----- |
| `Save::only_text_content()` | `Save::only_text()` |
| `Save { text_content: true, ... }` | `Save { text: true, ... }` |
| `element.text_content(&store)` | `element.text(&store)` |
| `CapacityOptions::reserve_text_content` | `CapacityOptions::reserve_text` |
| Python `element.text_content` | Python `element.text` |
| Node `element.textContent` | Node `element.text` |
| No raw equivalent | `raw_text` / `rawText` |

`Store::with_capacity` reserves capacity for both text representations by
default. `parse` grows the requested text buffers only after a query matches.

## 0.0.21 and earlier

See the [GitHub releases](https://github.com/zacharyvmm/scah/releases).

[Unreleased]: https://github.com/zacharyvmm/scah/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/zacharyvmm/scah/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/zacharyvmm/scah/compare/v0.0.21...v0.1.0
[#25]: https://github.com/zacharyvmm/scah/pull/25
[#34]: https://github.com/zacharyvmm/scah/pull/34
[#35]: https://github.com/zacharyvmm/scah/pull/35
[#36]: https://github.com/zacharyvmm/scah/pull/36
[#37]: https://github.com/zacharyvmm/scah/pull/37
[#38]: https://github.com/zacharyvmm/scah/pull/38
[#40]: https://github.com/zacharyvmm/scah/pull/40
[#41]: https://github.com/zacharyvmm/scah/pull/41
[#42]: https://github.com/zacharyvmm/scah/pull/42
[#45]: https://github.com/zacharyvmm/scah/pull/45
[#55]: https://github.com/zacharyvmm/scah/pull/55
[#56]: https://github.com/zacharyvmm/scah/pull/56
[#57]: https://github.com/zacharyvmm/scah/pull/57
[#59]: https://github.com/zacharyvmm/scah/pull/59
[#60]: https://github.com/zacharyvmm/scah/pull/60
[#64]: https://github.com/zacharyvmm/scah/pull/64
[#65]: https://github.com/zacharyvmm/scah/pull/65
[#66]: https://github.com/zacharyvmm/scah/pull/66
[#68]: https://github.com/zacharyvmm/scah/pull/68
[#73]: https://github.com/zacharyvmm/scah/pull/73
[#79]: https://github.com/zacharyvmm/scah/pull/79
[#94]: https://github.com/zacharyvmm/scah/pull/94
[#95]: https://github.com/zacharyvmm/scah/pull/95
[#92]: https://github.com/zacharyvmm/scah/issues/92
[#93]: https://github.com/zacharyvmm/scah/issues/93
[#96]: https://github.com/zacharyvmm/scah/pull/96
[#91]: https://github.com/zacharyvmm/scah/issues/91
[#97]: https://github.com/zacharyvmm/scah/pull/97
[#98]: https://github.com/zacharyvmm/scah/pull/98
[#100]: https://github.com/zacharyvmm/scah/pull/100
[#102]: https://github.com/zacharyvmm/scah/pull/102
[#112]: https://github.com/zacharyvmm/scah/pull/112
[#113]: https://github.com/zacharyvmm/scah/pull/113
[#115]: https://github.com/zacharyvmm/scah/pull/115
[#50]: https://github.com/zacharyvmm/scah/pull/50
[#51]: https://github.com/zacharyvmm/scah/pull/51
[#48]: https://github.com/zacharyvmm/scah/pull/48
[#49]: https://github.com/zacharyvmm/scah/pull/49
[#53]: https://github.com/zacharyvmm/scah/pull/53
[#117]: https://github.com/zacharyvmm/scah/pull/117
[#121]: https://github.com/zacharyvmm/scah/issues/121
[#122]: https://github.com/zacharyvmm/scah/pull/122
[#123]: https://github.com/zacharyvmm/scah/pull/123
[#124]: https://github.com/zacharyvmm/scah/pull/124
[#125]: https://github.com/zacharyvmm/scah/pull/125
[#130]: https://github.com/zacharyvmm/scah/pull/130
[#141]: https://github.com/zacharyvmm/scah/pull/141
[#146]: https://github.com/zacharyvmm/scah/issues/146
[#147]: https://github.com/zacharyvmm/scah/pull/147
[#131]: https://github.com/zacharyvmm/scah/issues/131
[#133]: https://github.com/zacharyvmm/scah/issues/133
[#145]: https://github.com/zacharyvmm/scah/pull/145
[#143]: https://github.com/zacharyvmm/scah/issues/143
[#150]: https://github.com/zacharyvmm/scah/pull/150
[#132]: https://github.com/zacharyvmm/scah/issues/132
[#138]: https://github.com/zacharyvmm/scah/issues/138
[#152]: https://github.com/zacharyvmm/scah/pull/152
[#149]: https://github.com/zacharyvmm/scah/issues/149
[#151]: https://github.com/zacharyvmm/scah/pull/151
[#153]: https://github.com/zacharyvmm/scah/issues/153
[#154]: https://github.com/zacharyvmm/scah/pull/154
[#159]: https://github.com/zacharyvmm/scah/pull/159
[#161]: https://github.com/zacharyvmm/scah/pull/161
[#163]: https://github.com/zacharyvmm/scah/pull/163
[#178]: https://github.com/zacharyvmm/scah/pull/178
[#183]: https://github.com/zacharyvmm/scah/pull/183
[#184]: https://github.com/zacharyvmm/scah/pull/184
[#186]: https://github.com/zacharyvmm/scah/pull/186
[#187]: https://github.com/zacharyvmm/scah/pull/187
[#188]: https://github.com/zacharyvmm/scah/pull/188
[#189]: https://github.com/zacharyvmm/scah/pull/189
[#190]: https://github.com/zacharyvmm/scah/pull/190
