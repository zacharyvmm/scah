# Selector support

scah evaluates CSS selectors in a single forward pass, deciding each element
when its start tag is read. It supports the selectors that can be decided at
that point, and it rejects the rest when the query is built. It never quietly
runs a narrowed version of a selector it doesn't support: unsupported syntax
is an error.

## Supported syntax

| Syntax | Example | Notes |
|--------|---------|-------|
| Type | `a`, `div` | |
| ID | `#main` | |
| Class | `.card`, `.card.featured` | |
| Universal | `*`, `*.card` | |
| Descendant combinator | `main section a` | |
| Child combinator | `main > section` | |
| Next-sibling combinator | `h1 + p` | Evaluated without keeping earlier siblings |
| Subsequent-sibling combinator | `h1 ~ p` | Evaluated without keeping earlier siblings |
| Attribute presence | `a[href]` | |
| Attribute value | `[lang="en"]`, `[href^="https:"]`, `[src$=".png"]`, `[class*="btn"]` | Exact, prefix, suffix, substring |
| Attribute case flags | `[type="SUBMIT" i]`, `[data-kind="Foo" s]` | ASCII case-insensitive or case-sensitive; the flag itself is case-insensitive |
| Selector lists | `h1, h2`, `main > h1, main > h2` | |
| Negation | `a:not(.external)` | Arguments must be compound selectors |
| Matches-any | `:is(h1, h2) > a`, `:where(.a, .b)` | Arguments must be compound selectors |
| Child ordinals | `li:first-child`, `tr:nth-child(2n+1)`, `:nth-child(odd)` | |
| Type ordinals | `p:first-of-type`, `td:nth-of-type(3)` | |
| Filtered ordinals | `li:nth-child(2 of .result)` | `of S` must be a list of compound selectors |
| Root | `:root` | |
| Scope | `:scope > a` | In nested queries, where `:scope` is the parent match |

A *compound selector* is a sequence of simple selectors with no combinator,
such as `a.external[href]`.

IDs, classes, and attribute values are compared with their character
references decoded, as a browser compares them: `[title="&"]` matches
`title="&amp;"`, `a[href*="a=1&b=2"]` matches `href="?a=1&amp;b=2"`, and `.x`
matches `class="x&#32;y"`. Values read back from results are decoded the same
way. As in HTML, a named reference without its `;` stays as written when an
`=` or a letter or digit follows it, so `href="?a=1&copy=2"` keeps its
`&copy`.

Values are also compared and read back as a browser's tokenizer sees them:
a CR or CRLF written in the HTML reads as LF, and a NUL as U+FFFD, so a
selector matches a value written with NUL by having U+FFFD in its place. A
CR that a reference produces, as `&#13;` does, stays CR.

## Rejected selectors

### Selectors that depend on what comes later

These need to see an element's descendants or later siblings, which a single
forward pass has not read when the element opens:

- `:has()`
- `:empty`
- `:last-child`, `:last-of-type`, `:only-child`, `:only-of-type`
- `:nth-last-child()`, `:nth-last-of-type()`

### Selectors scah does not model

These fail closed, even inside nested `:not()`, `:is()`, or `:where()`:

- Combinators inside `:not()`, `:is()`, `:where()`, or `of S`, as in
  `:is(main a)`.
- CSS escapes (`\`), comments (`/* */`), the nesting selector `&`, NUL
  characters, and namespaces (`ns|a`, `[ns|attr]`).
- Escaped or non-ASCII identifiers, including attribute names, and escaped
  attribute values such as `[title="a\"b"]`.
- Out-of-range `An+B` numbers.
- Pseudo-elements, state pseudo-classes such as `:hover` or `:checked`, and
  any pseudo-class not listed above.

### Forgiving and strict selector lists

`:is()` and `:where()` are *forgiving*, as CSS specifies: an alternative that
is invalid CSS is dropped, so `div:is(.card, .bad])` matches `div.card`. An
alternative that is valid CSS but that scah cannot evaluate still rejects the
whole selector, because dropping it would match fewer elements than a browser.

`:not()` and `of S` lists are *strict*: any invalid or unsupported alternative
rejects the selector.

### Limits

- Selector lists inside functional pseudo-classes nest at most
  `MAX_SELECTOR_NESTING_DEPTH` (32) levels deep.
- `:scope` is supported only as a standalone leading anchor, as in
  `:scope > a`. In a nested query, an alternative consisting only of
  `:scope` is rejected, as is a compound anchor such as `:scope.card`.
  A later `:scope` in a nested selector (such as `:scope :scope` or
  `:scope :scope.foo`) matches nothing.

## Errors

A rejected selector fails when the query is built. In Rust that is a
`SelectorParseError` from `Query::all`, `Query::first`, or the builder
methods, and a compile error from `query!`:

```rust
use scah::{Query, Save};

let err = Query::all("li:last-child", Save::none()).unwrap_err();
assert_eq!(err.position(), 2);
println!("{err}"); // "unsupported pseudo-class at byte 2"
```

The position is a byte offset into the selector as you wrote it, counting any
leading whitespace. In a selector list it counts from the start of the whole
list, not from the alternative that failed: `h2, + p` reports byte 4. An empty
alternative, as in `a,,b` or `a,`, points at the comma that leaves it empty.
`query!` puts its compile error on the selector literal, and the byte in the
message counts from the start of the selector string.

The Python and JavaScript bindings check selectors when `build()` is called:
Python raises `ValueError`, and JavaScript throws an `Error`.

## Nested queries

A query added with `.then()` matches the descendants of each match of its
parent:

- A leading `>` is relative to the parent match, so `> a` selects the
  parent's child links; `:scope > a` is the same. Without it, the selector
  matches any descendant of the parent.
- A `+` or `~` right after the parent match, as in `+ p` or `:scope ~ p`, is
  an error: it would select the parent's siblings, and nested queries only
  match inside their parent. This applies to every alternative of a selector
  list, so `:scope + p, h2` is rejected too. Later sibling combinators stay
  inside the parent and work, as in `:scope > h2 + p` or `h2 ~ p`.
- A query built with `Query::all` or `Query::first` and returned from the
  `.then()` callback follows the same rules: it is compiled again as a nested
  query when it is added, so `> :scope.card` is rejected there too.
- `first()` keeps the first match within each parent match.
- An element matched under several parent matches is listed under each of
  them.
