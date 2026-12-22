from pathlib import Path

import pytest
from utils.inputs import product_html, simple_html

SPEC_FILE = Path(__file__).resolve().parents[4] / "benches/bench_data/html.spec.whatwg.org.html"


@pytest.fixture(scope="session")
def spec_html():
    if not SPEC_FILE.exists():
        pytest.skip(f"missing {SPEC_FILE}; run: just download-html-spec-bench")
    return SPEC_FILE.read_text(encoding="utf-8")


@pytest.fixture(scope="session")
def html():
    return simple_html()


@pytest.fixture(scope="session")
def products():
    return product_html()
