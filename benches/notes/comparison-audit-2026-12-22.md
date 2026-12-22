# Comparison audit, 22 December 2026

The comparison published in October 2026 did not always give each library the
same work. Correcting it leaves scah first in every row re-measured below, but
one published ranking reverses and several margins change by 1.5× or more.

Multipliers are each library's time relative to scah, with the October harness
(`b488f14d`) and the corrected one on the same machine and the same scah build.

| Case | What was unequal | October harness | Corrected |
| --- | --- | ---: | ---: |
| Rust, Flat (first), lol_html | Read the `href` only, not the text | **0.75×** | **1.32×** |
| Rust, Flat (all), lol_html | Same | 1.69× | 2.96× |
| Rust, WHATWG, lol_html | Same | 1.78× | 2.25× |
| Python, WHATWG, selectolax | Older Modest backend instead of Lexbor | 3.8× | 2.8× |
| Python, Nested (all), selectolax | Same; inputs and fields read also changed | 7.0× | 3.0× |
| Python, Nested (all), lxml | Selectors recompiled for every product; inputs and fields read also changed | 43× | 11× |
| Node, Nested (all), linkedom | Did not read inner HTML; shared a process with the others | 2.2× | 2.6× |

Two published WHATWG times were not for the same task. HtmlCleaner found 4,033 of
the 66,853 links and node-html-parser 63,605. They are now left out of that column.

The nested Python rows change several things at once. Compiling lxml's selectors once
per document accounts for most of its change: on one input, reading only text, it
took 1,050 ms before and 245 ms after.

## Limits

These are short runs on one laptop (Intel i7-1065G7), meant to show the direction and rough size of
each correction. They do not replace the published tables, whose Rust, Python,
and Node numbers come from an Apple M5. Rust values are the median of four
alternating rounds; Python WHATWG values repeat over two rounds; the nested
Python and Node values are one run each. Not checked: whether recompiling
selectors for each product also slows the C#, Java, and Node libraries that take them as strings.

The [measurement record](comparison-audit-2026-12-22.json) has every run in the
table. The October runs did not record a hash of the specification they
parsed. The copy on this laptop matches the now pinned one.
