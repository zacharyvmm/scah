import pytest
from utils.inputs import SPEC_LINKS
from utils.parsers import SCRAPERS


@pytest.mark.parametrize("name", SCRAPERS)
def test_spec_benchmark(benchmark, spec_html, name):
    benchmark.group = "WHATWG All Links"
    benchmark.name = name

    result = benchmark(SCRAPERS[name].all, spec_html, "a")

    assert len(result) == SPEC_LINKS
