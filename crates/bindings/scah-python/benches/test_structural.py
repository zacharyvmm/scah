import pytest
from utils.inputs import ELEMENTS
from utils.parsers import NESTED_SCRAPERS


@pytest.mark.parametrize("name", NESTED_SCRAPERS)
def test_structured_benchmark(benchmark, products, name):
    benchmark.group = f"Synthetic Nested Query ({ELEMENTS} products)"
    benchmark.name = name

    result = benchmark(NESTED_SCRAPERS[name].nested, products)

    assert len(result) == ELEMENTS
    texts = [text for _, text in result[-1][1:]]
    assert texts == [f"Product #{ELEMENTS}", "5/5", "Description"]
