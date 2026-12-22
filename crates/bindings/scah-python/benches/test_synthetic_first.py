import pytest
from utils.parsers import SCRAPERS


@pytest.mark.parametrize("name", SCRAPERS)
def test_parser_first_benchmark(benchmark, html, name):
    benchmark.group = "Simple First Selection"
    benchmark.name = name

    result = benchmark.pedantic(SCRAPERS[name].first, args=(html, "a"), rounds=25, iterations=10)

    [(href, inner_html, text)] = result
    assert href == "/post/0"
    assert "<b>Post</b>" in inner_html
    assert "Post" in text
