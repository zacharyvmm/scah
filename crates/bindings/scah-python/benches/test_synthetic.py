import pytest
from utils.inputs import ELEMENTS
from utils.parsers import SCRAPERS


@pytest.mark.parametrize("name", SCRAPERS)
def test_parser_benchmark(benchmark, html, name):
    benchmark.group = "Simple Selection"
    benchmark.name = name

    result = benchmark.pedantic(SCRAPERS[name].all, args=(html, "a"), rounds=25, iterations=10)

    assert len(result) == ELEMENTS
    assert result[-1][0] == f"/post/{ELEMENTS - 1}"
