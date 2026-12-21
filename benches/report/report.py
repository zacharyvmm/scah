"""Normalize benchmark output into benches/results and render README tables.

Every suite (rust, python, node, java, csharp) is stored in one format so the
README and the project website read the same data:

    benches/results/<suite>/<scenario>.json

Usage:
    report.py import-criterion criterion.json
    report.py import-pytest whatwg.json --suite python --scenario whatwg-all-links
    report.py import-jmh jmh.json --size 10000
    report.py import-benchmarkdotnet ScrapeBenchmark-report-full.json --size 10000
    report.py readme README.md crates/bindings/scah-python/README.md

The pytest importer also accepts the pytest-benchmark-shaped JSON written by
the Node benchmark (crates/bindings/scah-node/benchmark/bench.ts).
"""

from __future__ import annotations

import argparse
import json
import platform
import re
import subprocess
import sys
from dataclasses import asdict, dataclass
from datetime import datetime, timezone
from pathlib import Path

SCHEMA_VERSION = 1
REPO_ROOT = Path(__file__).resolve().parents[2]
RESULTS_DIR = REPO_ROOT / "benches" / "results"
SUITES = ("rust", "python", "node", "java", "csharp")

MS_PER_SECOND = 1e3
NS_PER_MS = 1e6


@dataclass(frozen=True, slots=True)
class Scenario:
    label: str
    title: str
    criterion_group: str
    is_real_document: bool = False


# Display order of README columns.
SCENARIOS = {
    "whatwg-all-links": Scenario(
        label="WHATWG spec",
        title="Every <a> in the WHATWG HTML specification",
        criterion_group="whatwg_html_spec_all_links",
        is_real_document=True,
    ),
    "nested-all": Scenario(
        label="Nested (all)",
        title="Every product card, with nested title, rating, and description queries",
        criterion_group="nested_all_selection_comparison",
    ),
    "nested-first": Scenario(
        label="Nested (first)",
        title="The first product card, with nested title, rating, and description queries",
        criterion_group="nested_first_selection_comparison",
    ),
    "simple-all": Scenario(
        label="Flat (all)",
        title="Every <a> in a flat list of <div><a> pairs",
        criterion_group="simple_all_selection_comparison",
    ),
    "simple-first": Scenario(
        label="Flat (first)",
        title="The first <a> in a flat list of <div><a> pairs",
        criterion_group="simple_first_selection_comparison",
    ),
}

SCENARIO_BY_CRITERION_GROUP = {
    scenario.criterion_group: name for name, scenario in SCENARIOS.items()
}

# The comparison groups also hold internal scah measurements, such as
# scah_query_build_only and scah_parse_prebuilt_*, that are not libraries.
CRITERION_LIBRARIES = {"scah", "lol_html", "tl", "lexbor", "scraper", "lxml"}

MARKER = re.compile(
    r"(<!-- benchmarks:(?P<suite>[a-z]+) -->\n).*?(<!-- /benchmarks:(?P=suite) -->)",
    re.DOTALL,
)


@dataclass(frozen=True, slots=True)
class ResultRow:
    """One library's timing in a results file, in milliseconds.

    `size` is the generated element count, or None for a real document.
    """

    library: str
    size: int | None
    mean: float
    stdev: float


def _run(*args: str) -> str | None:
    try:
        return subprocess.run(
            args, capture_output=True, text=True, check=True, cwd=REPO_ROOT
        ).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return None


def _cpu() -> str | None:
    cpuinfo = Path("/proc/cpuinfo")
    if cpuinfo.exists():
        for line in cpuinfo.read_text().splitlines():
            if line.startswith("model name"):
                return line.split(":", 1)[1].strip()
    return _run("sysctl", "-n", "machdep.cpu.brand_string") or platform.processor() or None


# Files a `just bench` run rewrites; changes to them don't make the measured code dirty.
BENCH_OUTPUTS = (
    "benches/results",
    "README.md",
    "crates/bindings/scah-python/README.md",
    "crates/bindings/scah-node/README.md",
    "crates/bindings/scah-java/README.md",
    "crates/bindings/scah-csharp/README.md",
)


def capture_environment(runtime: str | None) -> dict:
    commit = _run("git", "rev-parse", "HEAD")
    dirty = _run(
        "git", "status", "--porcelain", "--untracked-files=no", "--",
        ".", *(f":(exclude){path}" for path in BENCH_OUTPUTS),
    )
    return {
        "date": datetime.now(timezone.utc).date().isoformat(),
        "commit": commit,
        "dirty": bool(dirty) if commit else None,
        "os": f"{platform.system()} {platform.release()}",
        "arch": platform.machine(),
        "cpu": _cpu(),
        "runtime": runtime,
    }


def result_path(suite: str, scenario: str) -> Path:
    return RESULTS_DIR / suite / f"{scenario}.json"


def write_result(suite: str, scenario: str, environment: dict, results: list[ResultRow]) -> Path:
    if scenario not in SCENARIOS:
        raise SystemExit(f"unknown scenario {scenario!r}; expected one of {list(SCENARIOS)}")
    ordered = sorted(results, key=_smallest_size_then_fastest)
    document = {
        "schema_version": SCHEMA_VERSION,
        "suite": suite,
        "scenario": scenario,
        "title": SCENARIOS[scenario].title,
        "unit": "ms",
        "environment": environment,
        "results": [asdict(row) for row in ordered],
    }
    path = result_path(suite, scenario)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(document, indent=2, ensure_ascii=False) + "\n")
    print(f"wrote {path}")
    return path


def _smallest_size_then_fastest(row: ResultRow) -> tuple[int, float]:
    real_document_first = 0
    size = real_document_first if row.size is None else row.size
    return (size, row.mean)


def load_results(suite: str) -> dict[str, dict]:
    loaded = {}
    for scenario in SCENARIOS:
        path = result_path(suite, scenario)
        if path.exists():
            loaded[scenario] = json.loads(path.read_text())
    return loaded


def import_criterion(path: Path) -> list[Path]:
    """Read `cargo criterion --message-format=json` output.

    Later records win, so appending several runs to one file is safe.
    """
    latest: dict[str, dict] = {}
    for line in path.read_text().splitlines():
        try:
            record = json.loads(line)
        except json.JSONDecodeError:
            continue
        if record.get("reason") == "benchmark-complete":
            latest[record["id"]] = record

    by_scenario: dict[str, list[ResultRow]] = {}
    for bench_id, record in latest.items():
        group, library, *rest = bench_id.split("/")
        scenario = SCENARIO_BY_CRITERION_GROUP.get(group)
        if scenario is None or library not in CRITERION_LIBRARIES:
            continue
        has_size = bool(rest) and rest[0].isdigit()
        per_iteration_ns = [
            measured / count
            for measured, count in zip(record["measured_values"], record["iteration_count"])
            if count
        ]
        row = ResultRow(
            library=library,
            size=int(rest[0]) if has_size else None,
            mean=record["mean"]["estimate"] / NS_PER_MS,
            stdev=_stdev(per_iteration_ns) / NS_PER_MS,
        )
        by_scenario.setdefault(scenario, []).append(row)

    environment = capture_environment(_run("rustc", "--version"))
    return [
        write_result("rust", scenario, environment, results)
        for scenario, results in by_scenario.items()
    ]


def import_pytest(
    path: Path, suite: str, scenario: str, runtime: str | None, size: int | None
) -> Path:
    data = json.loads(path.read_text())
    machine = data.get("machine_info", {})
    if runtime is None and "python_version" in machine:
        runtime = f"{machine.get('python_implementation', 'Python')} {machine['python_version']}"
    results = [
        ResultRow(
            library=bench["name"],
            size=size,
            mean=bench["stats"]["mean"] * MS_PER_SECOND,
            stdev=bench["stats"]["stddev"] * MS_PER_SECOND,
        )
        for bench in data["benchmarks"]
    ]
    return write_result(suite, scenario, capture_environment(runtime), results)


def import_jmh(path: Path, size: int | None) -> list[Path]:
    """Read JMH's `-rf json` output from crates/bindings/scah-java/benchmark.

    Each benchmark method is a scenario, named in camelCase (`simpleAll`), and
    its `library` parameter is the library.
    """
    runs = json.loads(path.read_text())
    by_scenario: dict[str, list[ResultRow]] = {}
    for run in runs:
        metric = run["primaryMetric"]
        if metric["scoreUnit"] != "ms/op":
            raise SystemExit(f"expected ms/op, got {metric['scoreUnit']} in {run['benchmark']}")
        scenario = _kebab(run["benchmark"].rsplit(".", 1)[1])
        iterations = [score for fork in metric["rawData"] for score in fork]
        row = ResultRow(
            library=run["params"]["library"],
            size=_synthetic_size(scenario, size),
            mean=metric["score"],
            stdev=_stdev(iterations),
        )
        by_scenario.setdefault(scenario, []).append(row)

    runtime = f"Java {runs[0]['jdkVersion']} ({runs[0]['vmName']})" if runs else None
    environment = capture_environment(runtime)
    return [
        write_result("java", scenario, environment, results)
        for scenario, results in by_scenario.items()
    ]


def import_benchmarkdotnet(path: Path, size: int | None) -> list[Path]:
    """Read BenchmarkDotNet's full JSON report from crates/bindings/scah-csharp/Scah.Benchmarks.

    Each benchmark method is a scenario, named in PascalCase (`SimpleAll`),
    and its `Library` parameter is the library. `Parameters` shortens long
    values, so the library comes from `FullName`, which keeps them whole.
    """
    data = json.loads(path.read_text())
    by_scenario: dict[str, list[ResultRow]] = {}
    for bench in data["Benchmarks"]:
        library = re.search(r'Library: "((?:[^"\\]|\\.)*)"', bench["FullName"])
        if library is None:
            raise SystemExit(f"no Library parameter in {bench['FullName']}")
        scenario = _kebab(bench["Method"])
        stats = bench["Statistics"]
        row = ResultRow(
            library=library.group(1),
            size=_synthetic_size(scenario, size),
            mean=stats["Mean"] / NS_PER_MS,
            stdev=stats["StandardDeviation"] / NS_PER_MS,
        )
        by_scenario.setdefault(scenario, []).append(row)

    runtime = data["HostEnvironmentInfo"]["RuntimeVersion"].split(" (")[0]
    environment = capture_environment(runtime)
    return [
        write_result("csharp", scenario, environment, results)
        for scenario, results in by_scenario.items()
    ]


def _synthetic_size(scenario: str, size: int | None) -> int | None:
    is_real_document = scenario in SCENARIOS and SCENARIOS[scenario].is_real_document
    return None if is_real_document else size


def _kebab(name: str) -> str:
    """`whatwgAllLinks` or `WhatwgAllLinks` to `whatwg-all-links`."""
    return re.sub(r"(?<!^)(?=[A-Z])", "-", name).lower()


def _stdev(values: list[float]) -> float:
    if len(values) < 2:
        return 0.0
    mean = sum(values) / len(values)
    return (sum((v - mean) ** 2 for v in values) / (len(values) - 1)) ** 0.5


def format_duration(ms: float) -> str:
    for scale, unit in ((1e3, "s"), (1.0, "ms"), (1e-3, "µs"), (1e-6, "ns")):
        if ms >= scale or unit == "ns":
            value = ms / scale
            digits = f"{value:#.3g}".rstrip(".") if value < 1000 else f"{value:,.0f}"
            return f"{digits} {unit}"
    raise AssertionError("unreachable")


def format_ratio(ratio: float) -> str:
    if ratio >= 100:
        return f"{ratio:,.0f}×"
    if ratio >= 10:
        return f"{ratio:.1f}×"
    return f"{ratio:.2f}×"


@dataclass(frozen=True, slots=True)
class Column:
    """One README column: each library's mean at the scenario's largest input."""

    scenario: str
    size: int | None
    means: dict[str, float]


def headline_column(scenario: str, document: dict) -> Column:
    rows = [ResultRow(**row) for row in document["results"]]
    synthetic_sizes = [row.size for row in rows if row.size is not None]
    largest_size = max(synthetic_sizes, default=None)
    means = {row.library: row.mean for row in rows if row.size == largest_size}
    return Column(scenario, largest_size, means)


def find_baseline(libraries: list[str]) -> str | None:
    return next((library for library in libraries if library.lower() == "scah"), None)


def libraries_fastest_first(columns: list[Column]) -> list[str]:
    """Each column's libraries from fastest to slowest, in column order, without repeats."""
    libraries: list[str] = []
    for column in columns:
        for library in sorted(column.means, key=column.means.__getitem__):
            if library not in libraries:
                libraries.append(library)
    return libraries


def baseline_first(libraries: list[str], baseline: str | None) -> list[str]:
    if baseline is None:
        return libraries
    others = [library for library in libraries if library != baseline]
    return [baseline, *others]


def library_row(library: str, columns: list[Column], baseline: str | None) -> list[str]:
    is_baseline = library == baseline
    cells = [f"**{library}**" if is_baseline else library]
    for column in columns:
        mean = column.means.get(library)
        if mean is None:
            cells.append("—")
            continue
        cell = format_duration(mean)
        column_baseline = find_baseline(list(column.means))
        baseline_mean = column.means.get(column_baseline) if column_baseline is not None else None
        if baseline_mean and not is_baseline:
            cell += f" ({format_ratio(mean / baseline_mean)})"
        cells.append(f"**{cell}**" if is_baseline else cell)
    return cells


def table_notes(suite: str, columns: list[Column], dates: list[str]) -> str:
    sizes = sorted({column.size for column in columns if column.size is not None})
    first_date, last_date = dates[0], dates[-1]
    measured = first_date if first_date == last_date else f"{first_date} to {last_date}"

    notes = ["Mean time per parse and query; lower is better. Multipliers are relative to scah."]
    if sizes:
        size_list = ", ".join(f"{size:,}" for size in sizes)
        notes.append(f"Synthetic inputs use {size_list} elements.")
    notes.append(
        f"Measured {measured}; "
        f"raw data and run details in [`benches/results/{suite}`]"
        f"(https://github.com/zacharyvmm/scah/tree/main/benches/results/{suite})."
    )
    return " ".join(notes)


def render_table(suite: str) -> str:
    documents = load_results(suite)
    if not documents:
        raise SystemExit(f"no results for suite {suite!r} in {RESULTS_DIR}")

    columns = [headline_column(scenario, document) for scenario, document in documents.items()]
    fastest_first = libraries_fastest_first(columns)
    baseline = find_baseline(fastest_first)
    libraries = baseline_first(fastest_first, baseline)

    header = ["Library"] + [SCENARIOS[column.scenario].label for column in columns]
    alignment = [":---"] + ["---:"] * len(columns)
    rows = [header, alignment]
    for library in libraries:
        rows.append(library_row(library, columns, baseline))
    table = "\n".join("| " + " | ".join(row) + " |" for row in rows)

    dates = sorted({document["environment"]["date"] for document in documents.values()})
    notes = table_notes(suite, columns, dates)
    return f"{table}\n\n{notes}\n"


def render_readme(text: str) -> str:
    return MARKER.sub(
        lambda m: f"{m.group(1)}{render_table(m.group('suite'))}{m.group(3)}", text
    )


def update_readmes(files: list[Path], *, check: bool) -> int:
    stale = []
    for file in files:
        original = file.read_text()
        updated = render_readme(original)
        if updated == original:
            continue
        stale.append(str(file))
        if not check:
            file.write_text(updated)
            print(f"updated {file}")
    if check and stale:
        print("benchmark tables are out of date; run `just bench-readme`:", *stale, sep="\n  ")
        return 1
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)

    criterion = commands.add_parser("import-criterion", help="import cargo-criterion JSON")
    criterion.add_argument("input", type=Path)

    pytest = commands.add_parser("import-pytest", help="import pytest-benchmark JSON")
    pytest.add_argument("input", type=Path)
    pytest.add_argument("--suite", choices=("python", "node"), required=True)
    pytest.add_argument("--scenario", choices=list(SCENARIOS), required=True)
    pytest.add_argument("--size", type=int, help="input element count for synthetic scenarios")
    pytest.add_argument("--runtime", help='e.g. "bun 1.3.0"; defaults to the Python version in the input')

    jmh = commands.add_parser("import-jmh", help="import JMH JSON (Java)")
    jmh.add_argument("input", type=Path)
    jmh.add_argument("--size", type=int, help="input element count for synthetic scenarios")

    dotnet = commands.add_parser("import-benchmarkdotnet", help="import BenchmarkDotNet full JSON (C#)")
    dotnet.add_argument("input", type=Path)
    dotnet.add_argument("--size", type=int, help="input element count for synthetic scenarios")

    readme = commands.add_parser("readme", help="regenerate <!-- benchmarks:SUITE --> blocks")
    readme.add_argument("files", type=Path, nargs="+")
    readme.add_argument("--check", action="store_true", help="fail if any file is out of date")

    args = parser.parse_args(argv)
    if args.command == "import-criterion":
        import_criterion(args.input)
    elif args.command == "import-pytest":
        import_pytest(args.input, args.suite, args.scenario, args.runtime, args.size)
    elif args.command == "import-jmh":
        import_jmh(args.input, args.size)
    elif args.command == "import-benchmarkdotnet":
        import_benchmarkdotnet(args.input, args.size)
    elif args.command == "readme":
        return update_readmes(args.files, check=args.check)
    return 0


if __name__ == "__main__":
    sys.exit(main())
