"""The documents every library parses; the same ones the other suites generate."""

ELEMENTS = 10_000
# Links in the pinned specification; `matches` in benches/comparison.json.
SPEC_LINKS = 66_853


def simple_html(count=ELEMENTS):
    links = "".join(
        f'<div class="article"><a href="/post/{i}"><b>Post</b> &lt;{i}&gt;</a></div>'
        for i in range(count)
    )
    return f"<html><body><div id='content'>{links}</div></body></html>"


def product_html(count=ELEMENTS):
    products = "".join(
        f'<div class="product"><h1>Product #{i}</h1>'
        f'<span class="rating">{(i - 1) % 5 + 1}/5</span>'
        f'<p class="description">Description</p></div>'
        for i in range(1, count + 1)
    )
    return f'<html><body><section id="products">{products}</section></body></html>'
