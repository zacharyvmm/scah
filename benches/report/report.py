"""Normalize benchmark output into benches/results and render README tables.

Every suite (rust, python, node, java, csharp) is stored in one format so the
README and the project website read the same data:

    benches/results/<suite>/<scenario>.json

These are the headline machine's runs. Reruns of the same commit on other machines are in
benches/results/other-machines/<machine>/<suite>/<scenario>.json; `<!-- machines:SUITE -->`
blocks show all machines side by side.

benches/comparison.json fixes what each suite compares. Importing and rendering both
reject results that miss a library, hold an invalid timing, or used another input.

Usage:
    report.py input-url
    report.py check-input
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
import hashlib
import json
import math
import platform
import re
import subprocess
import sys
from dataclasses import asdict, dataclass, field
from datetime import datetime, timezone
from pathlib import Path

SCHEMA_VERSION = 1
REPO_ROOT = Path(__file__).resolve().parents[2]
RESULTS_DIR = REPO_ROOT / "benches" / "results"
OTHER_MACHINES = "other-machines"
COMPARISON = json.loads((REPO_ROOT / "benches" / "comparison.json").read_text())
WHATWG_INPUT = COMPARISON["whatwg_input"]
SUITES = ("rust", "python", "node", "java", "csharp")

MS_PER_SECOND = 1e3
NS_PER_MS = 1e6

# Samples are stored to 7 significant digits, so their mean may differ this much.
SAMPLE_MEAN_TOLERANCE = 1e-5
# README cells whose standard deviation exceeds this share of the mean get a dagger.
WIDE_SPREAD = 0.10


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
    r"(<!-- (?P<table>benchmarks|machines):(?P<suite>[a-z]+) -->\n).*?(<!-- /(?P=table):(?P=suite) -->)",
    re.DOTALL,
)


@dataclass(frozen=True, slots=True)
class ResultRow:
    """One library's timing in a results file, in milliseconds.

    `size` is the generated element count, or None for a real document. `samples` are the
    timings behind the mean, which runs before December 2026 did not keep.
    """

    library: str
    size: int | None
    mean: float
    stdev: float
    samples: list[float] = field(default_factory=list)


def measured_row(library: str, size: int | None, mean: float, samples: list[float]) -> ResultRow:
    return ResultRow(library, size, mean, _stdev(samples), [float(f"{s:.7g}") for s in samples])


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


def result_path(suite: str, scenario: str, results_dir: Path | None = None) -> Path:
    return (results_dir or RESULTS_DIR) / suite / f"{scenario}.json"


def write_results(suite: str, environment: dict, by_scenario: dict[str, list[ResultRow]]) -> list[Path]:
    """Write one file per scenario, after checking all of them so a bad run changes nothing."""
    if not by_scenario:
        raise SystemExit(f"no {suite} comparison results to import")
    documents = {}
    for scenario, rows in by_scenario.items():
        if scenario not in SCENARIOS:
            raise SystemExit(f"unknown scenario {scenario!r}; expected one of {list(SCENARIOS)}")
        used_input = whatwg_input_identity() if SCENARIOS[scenario].is_real_document else {}
        documents[scenario] = {
            "schema_version": SCHEMA_VERSION,
            "suite": suite,
            "scenario": scenario,
            "title": SCENARIOS[scenario].title,
            "unit": "ms",
            "environment": {**environment, **used_input},
            "results": [asdict(row) for row in sorted(rows, key=_smallest_size_then_fastest)],
        }
        validate(suite, scenario, documents[scenario])

    written = []
    for scenario, document in documents.items():
        path = result_path(suite, scenario)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(_format_json(document))
        print(f"wrote {path}")
        written.append(path)
    return written


def _format_json(document: dict) -> str:
    """Indented JSON, with each list of samples on one line."""
    text = json.dumps(document, indent=2, ensure_ascii=False, allow_nan=False)
    one_line = lambda match: re.sub(r"\s+", " ", match.group()).replace("[ ", "[").replace(" ]", "]")
    return re.sub(r'(?<="samples": )\[[^\]]*\]', one_line, text) + "\n"


def whatwg_input_identity() -> dict:
    digest = hashlib.sha256((REPO_ROOT / WHATWG_INPUT["path"]).read_bytes()).hexdigest()
    return {"input_sha256": digest}


def check_input() -> int:
    path = REPO_ROOT / WHATWG_INPUT["path"]
    if path.exists() and whatwg_input_identity()["input_sha256"] == WHATWG_INPUT["sha256"]:
        return 0
    problem = "is not the pinned WHATWG specification" if path.exists() else "is missing"
    print(f"{path} {problem}; run: just download-html-spec-bench", file=sys.stderr)
    return 1


def earlier_run(suite: str, document: dict) -> dict | None:
    """How a run from before comparison.json existed differs from it, if this is one."""
    return COMPARISON["earlier_runs"].get(document["environment"]["commit"], {}).get(suite)


def left_out(entry: dict, reasons: str, scenario: str) -> dict[str, str]:
    return {
        library: by_scenario[scenario]
        for library, by_scenario in entry.get(reasons, {}).items()
        if scenario in by_scenario
    }


def validate(suite: str, scenario: str, document: dict) -> None:
    """Reject a results file that cannot support its README column."""

    def require(condition: bool, problem: str) -> None:
        if not condition:
            raise SystemExit(f"invalid {suite}/{scenario} results: {problem}")

    earlier = earlier_run(suite, document)
    design = earlier or COMPARISON["suites"][suite]
    expected = set(design["libraries"]) - set(left_out(design, "omitted", scenario))
    require(
        (document["schema_version"], document["suite"], document["scenario"], document["unit"])
        == (SCHEMA_VERSION, suite, scenario, "ms"),
        "wrong schema, suite, scenario, or unit",
    )

    is_real_document = SCENARIOS[scenario].is_real_document
    headline_size = None if is_real_document else COMPARISON["synthetic_size"]
    libraries_by_size: dict[int | None, list[str]] = {}
    for row in document["results"]:
        libraries_by_size.setdefault(row["size"], []).append(row["library"])
    require(headline_size in libraries_by_size, f"no timings at size {headline_size}")
    require(not is_real_document or len(libraries_by_size) == 1, "several sizes of one document")
    for size, libraries in libraries_by_size.items():
        require(len(libraries) == len(set(libraries)), f"repeated library at size {size}")
        missing, extra = expected - set(libraries), set(libraries) - expected
        require(not missing, f"missing {sorted(missing)} at size {size}")
        require(not extra, f"unexpected {sorted(extra)} at size {size}")

    for row in document["results"]:
        name, samples = f"{row['library']} at size {row['size']}", row.get("samples", [])
        require(all(math.isfinite(v) and v > 0 for v in (row["mean"], *samples)), f"bad timing for {name}")
        require(math.isfinite(row["stdev"]) and row["stdev"] >= 0, f"bad stdev for {name}")
        if earlier and not samples:
            continue
        require(len(samples) >= 2, f"fewer than 2 samples for {name}")
        sample_mean = sum(samples) / len(samples)
        require(
            math.isclose(sample_mean, row["mean"], rel_tol=SAMPLE_MEAN_TOLERANCE),
            f"the mean of {name} is not the mean of its samples",
        )

    if is_real_document and not earlier:
        require(
            document["environment"].get("input_sha256") == WHATWG_INPUT["sha256"],
            "measured on another copy of the specification",
        )


def _smallest_size_then_fastest(row: ResultRow) -> tuple[int, float]:
    real_document_first = 0
    size = real_document_first if row.size is None else row.size
    return (size, row.mean)


def load_results(suite: str, results_dir: Path | None = None) -> dict[str, dict]:
    loaded = {}
    for scenario in COMPARISON["suites"][suite]["scenarios"]:
        path = result_path(suite, scenario, results_dir)
        if not path.exists():
            raise SystemExit(f"missing {path}")
        loaded[scenario] = json.loads(path.read_text())
        validate(suite, scenario, loaded[scenario])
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
        row = measured_row(
            library,
            int(rest[0]) if has_size else None,
            mean=record["mean"]["estimate"] / NS_PER_MS,
            samples=[sample / NS_PER_MS for sample in per_iteration_ns],
        )
        by_scenario.setdefault(scenario, []).append(row)

    return write_results("rust", capture_environment(_run("rustc", "--version")), by_scenario)


def import_pytest(
    path: Path, suite: str, scenario: str, runtime: str | None, size: int | None
) -> list[Path]:
    data = json.loads(path.read_text())
    machine = data.get("machine_info", {})
    if runtime is None and "python_version" in machine:
        runtime = f"{machine.get('python_implementation', 'Python')} {machine['python_version']}"
    results = [
        measured_row(
            bench["name"],
            size,
            mean=bench["stats"]["mean"] * MS_PER_SECOND,
            samples=[sample * MS_PER_SECOND for sample in bench["stats"]["data"]],
        )
        for bench in data["benchmarks"]
    ]
    return write_results(suite, capture_environment(runtime), {scenario: results})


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
        row = measured_row(
            run["params"]["library"],
            _synthetic_size(scenario, size),
            mean=metric["score"],
            samples=iterations,
        )
        by_scenario.setdefault(scenario, []).append(row)

    runtime = f"Java {runs[0]['jdkVersion']} ({runs[0]['vmName']})" if runs else None
    return write_results("java", capture_environment(runtime), by_scenario)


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
        row = measured_row(
            library.group(1),
            _synthetic_size(scenario, size),
            mean=stats["Mean"] / NS_PER_MS,
            samples=[sample / NS_PER_MS for sample in stats["OriginalValues"]],
        )
        by_scenario.setdefault(scenario, []).append(row)

    runtime = data["HostEnvironmentInfo"]["RuntimeVersion"].split(" (")[0]
    return write_results("csharp", capture_environment(runtime), by_scenario)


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
    """One README column: each library's mean at the scenario's headline size."""

    scenario: str
    size: int | None
    means: dict[str, float]
    wide_spread: frozenset[str] = frozenset()


def headline_column(scenario: str, document: dict) -> Column:
    size = None if SCENARIOS[scenario].is_real_document else COMPARISON["synthetic_size"]
    withheld = left_out(earlier_run(document["suite"], document) or {}, "withheld", scenario)
    rows = [
        row
        for row in (ResultRow(**row) for row in document["results"])
        if row.size == size and row.library not in withheld
    ]
    means = {row.library: row.mean for row in rows}
    wide_spread = frozenset(row.library for row in rows if row.stdev > WIDE_SPREAD * row.mean)
    return Column(scenario, size, means, wide_spread)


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
        if baseline_mean is not None and not is_baseline:
            cell += f" ({format_ratio(mean / baseline_mean)})"
        if library in column.wide_spread:
            cell += "†"
        cells.append(f"**{cell}**" if is_baseline else cell)
    return cells


def table_notes(suite: str, columns: list[Column], documents: dict[str, dict]) -> str:
    sizes = sorted({column.size for column in columns if column.size is not None})
    environments = [document["environment"] for document in documents.values()]
    dates = sorted({environment["date"] for environment in environments})
    measured = dates[0] if len(dates) == 1 else f"{dates[0]} to {dates[-1]}"
    machines = " and ".join(sorted({f"{e['cpu']}, {e['runtime']}" for e in environments}))

    notes = ["Mean time per parse and query; lower is better. Multipliers are relative to scah."]
    if sizes:
        size_list = ", ".join(f"{size:,}" for size in sizes)
        notes.append(f"Synthetic inputs use {size_list} elements.")
    if any(column.wide_spread for column in columns):
        notes.append(f"† Standard deviation above {WIDE_SPREAD:.0%} of the mean within the run.")
    uncommitted = " from uncommitted code" if any(e["dirty"] for e in environments) else ""
    notes.append(
        f"Measured {measured}{uncommitted} on {machines}; "
        f"data and run details in [`benches/results/{suite}`]"
        f"(https://github.com/zacharyvmm/scah/tree/main/benches/results/{suite})."
    )
    return " ".join(notes)


def comparison_limits(suite: str, documents: dict[str, dict]) -> list[str]:
    """What a reader must know before comparing two cells, as Markdown list items."""
    limits: list[str] = []
    for scenario, document in documents.items():
        earlier = earlier_run(suite, document)
        design = earlier or COMPARISON["suites"][suite]
        blanks = {**left_out(design, "omitted", scenario), **left_out(design, "withheld", scenario)}
        label = SCENARIOS[scenario].label
        limits += [f"No {label} time for {library}: {reason}." for library, reason in blanks.items()]
    for document in documents.values():
        design = earlier_run(suite, document) or COMPARISON["suites"][suite]
        limits += [note for note in design["notes"] if note not in limits]
    return limits


def render_table(suite: str) -> str:
    documents = load_results(suite)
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

    notes = table_notes(suite, columns, documents)
    limits = "".join(f"\n- {limit}" for limit in comparison_limits(suite, documents))
    return f"{table}\n\n{notes}\n{limits and limits + chr(10)}"


def results_by_machine(suite: str) -> list[dict[str, dict]]:
    """The suite's results on the headline machine, then on each other one that ran it."""
    others = sorted((RESULTS_DIR / OTHER_MACHINES).glob(f"*/{suite}"))
    return [load_results(suite), *(load_results(suite, path.parent) for path in others)]


def machine_cell(library: str, columns: list[Column], baseline: str | None) -> str:
    """One library's scenario on every machine: scah's times, or multiples of them."""
    if all(library not in column.means for column in columns):
        return "—"
    if library == baseline:
        return " / ".join(format_duration(column.means[library]) for column in columns)
    ratios = [column.means[library] / column.means[baseline] for column in columns]
    changes_order = min(ratios) < 1 < max(ratios)
    return " / ".join(format_ratio(ratio) for ratio in ratios) + ("‡" if changes_order else "")


def render_machines(suite: str) -> str:
    """The README table's multipliers on every machine, to show which ones depend on it."""
    machines = results_by_machine(suite)
    commits = {document["environment"]["commit"] for machine in machines for document in machine.values()}
    if len(commits) != 1:
        raise SystemExit(f"{suite} results come from different commits: {sorted(commits)}")

    scenarios = COMPARISON["suites"][suite]["scenarios"]
    by_scenario = [[headline_column(name, machine[name]) for machine in machines] for name in scenarios]
    fastest_first = libraries_fastest_first([columns[0] for columns in by_scenario])
    baseline = find_baseline(fastest_first)

    rows = [["Library"] + [SCENARIOS[name].label for name in scenarios], [":---"] + ["---:"] * len(scenarios)]
    for library in baseline_first(fastest_first, baseline):
        name = f"**{library}**" if library == baseline else library
        rows.append([name] + [machine_cell(library, columns, baseline) for columns in by_scenario])
    table = "\n".join("| " + " | ".join(row) + " |" for row in rows)

    order = " / ".join(machine[scenarios[0]]["environment"]["cpu"] for machine in machines)
    notes = [f"Machines, in order: {order}."]
    if "‡" in table:
        notes.append("‡ Faster than scah on one machine and slower on another.")
    return f"{table}\n\n{' '.join(notes)}\n"


TABLES = {"benchmarks": render_table, "machines": render_machines}


def render_readme(text: str) -> str:
    return MARKER.sub(
        lambda m: f"{m.group(1)}{TABLES[m.group('table')](m.group('suite'))}{m.group(4)}", text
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

    commands.add_parser("input-url", help="print where to download the pinned WHATWG specification")
    commands.add_parser("check-input", help="fail unless the pinned WHATWG specification is in place")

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

    readme = commands.add_parser("readme", help="regenerate <!-- benchmarks:SUITE --> and <!-- machines:SUITE --> blocks")
    readme.add_argument("files", type=Path, nargs="+")
    readme.add_argument("--check", action="store_true", help="fail if any file is out of date")

    args = parser.parse_args(argv)
    if args.command == "input-url":
        print(WHATWG_INPUT["url"])
    elif args.command == "check-input":
        return check_input()
    elif args.command == "import-criterion":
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
