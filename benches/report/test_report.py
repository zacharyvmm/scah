import copy
import json
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parent))
import report  # noqa: E402


COMMIT = "0" * 40
SUITES = {
    "rust": {"libraries": ["scah", "tl"], "scenarios": ["simple-all"], "omitted": {}, "notes": []},
    "python": {
        "libraries": ["Scah", "Other", "Tags"],
        "scenarios": ["nested-all", "simple-all"],
        "omitted": {"Tags": {"nested-all": "finds tags only"}},
        "notes": ["Other reads outer HTML."],
    },
    "java": {
        "libraries": ["scah (JNI)", "jsoup"],
        "scenarios": ["simple-all", "whatwg-all-links"],
        "omitted": {"scah (JNI)": {"whatwg-all-links": "not measured"}},
        "notes": [],
    },
    "csharp": {
        "libraries": ["scah", "HtmlAgilityPack + Fizzler"],
        "scenarios": ["nested-all"],
        "omitted": {},
        "notes": [],
    },
}


def environment(runtime=None):
    return {"date": "2026-10-01", "commit": COMMIT, "dirty": False, "cpu": "Test CPU", "runtime": runtime}


def criterion_line(bench_id, mean_ns):
    return json.dumps(
        {
            "reason": "benchmark-complete",
            "id": bench_id,
            "measured_values": [mean_ns * 10, mean_ns * 20],
            "iteration_count": [10, 20],
            "mean": {"estimate": mean_ns},
        }
    )


class ReportTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        comparison = {"synthetic_size": 100, "suites": SUITES, "earlier_runs": {}}
        for patcher in (
            mock.patch.object(report, "RESULTS_DIR", Path(self.tmp.name)),
            mock.patch.object(report, "COMPARISON", comparison),
            mock.patch.object(report, "capture_environment", side_effect=environment),
            mock.patch.object(
                report,
                "whatwg_input_identity",
                return_value={"input_sha256": report.WHATWG_INPUT["sha256"]},
            ),
        ):
            patcher.start()
            self.addCleanup(patcher.stop)

    def write_python_results(self, means, scenario="simple-all"):
        rows = [report.measured_row(name, 100, mean, [mean, mean]) for name, mean in means.items()]
        return report.write_results("python", environment("CPython 3"), {scenario: rows})

    def test_format_duration_picks_unit_and_keeps_three_figures(self):
        self.assertEqual(report.format_duration(0.000408), "408 ns")
        self.assertEqual(report.format_duration(0.0472), "47.2 µs")
        self.assertEqual(report.format_duration(2.4), "2.40 ms")
        self.assertEqual(report.format_duration(968.0), "968 ms")
        self.assertEqual(report.format_duration(5449.6), "5.45 s")

    def test_format_ratio(self):
        self.assertEqual(report.format_ratio(0.957), "0.96×")
        self.assertEqual(report.format_ratio(15.55), "15.6×")
        self.assertEqual(report.format_ratio(4139.6), "4,140×")

    def test_import_criterion_keeps_latest_record_and_comparison_libraries(self):
        source = Path(self.tmp.name) / "criterion.json"
        source.write_text(
            "\n".join(
                [
                    criterion_line("simple_all_selection_comparison/scah/100", 2_000_000),
                    criterion_line("simple_all_selection_comparison/scah/100", 1_000_000),
                    criterion_line("simple_all_selection_comparison/tl/100", 3_000_000),
                    criterion_line("simple_all_selection_comparison/scah_query_build_only/100", 5),
                    criterion_line("cursor_domination/descendant/parse/8", 1),
                    "not json",
                ]
            )
        )
        written = report.import_criterion(source)

        self.assertEqual([p.name for p in written], ["simple-all.json"])
        document = json.loads(written[0].read_text())
        self.assertEqual(document["schema_version"], report.SCHEMA_VERSION)
        self.assertEqual(
            [(r["library"], r["size"], r["mean"]) for r in document["results"]],
            [("scah", 100, 1.0), ("tl", 100, 3.0)],
        )

    def test_import_jmh_splits_methods_into_scenarios(self):
        def run(method, library, score, raw):
            return {
                "benchmark": f"io.github.zacharyvmm.scah.bench.ScrapeBenchmark.{method}",
                "jdkVersion": "25",
                "vmName": "OpenJDK 64-Bit Server VM",
                "params": {"library": library},
                "primaryMetric": {"score": score, "scoreUnit": "ms/op", "rawData": raw},
            }

        source = Path(self.tmp.name) / "jmh.json"
        source.write_text(
            json.dumps(
                [
                    run("simpleAll", "jsoup", 4.0, [[3.0, 5.0], [4.0, 4.0]]),
                    run("simpleAll", "scah (JNI)", 1.0, [[1.0, 1.0]]),
                    run("whatwgAllLinks", "jsoup", 2.0, [[2.0, 2.0]]),
                ]
            )
        )
        written = report.import_jmh(source, size=100)

        self.assertEqual(sorted(p.name for p in written), ["simple-all.json", "whatwg-all-links.json"])
        simple = json.loads((Path(self.tmp.name) / "java" / "simple-all.json").read_text())
        self.assertEqual(simple["environment"]["runtime"], "Java 25 (OpenJDK 64-Bit Server VM)")
        self.assertEqual(
            [(r["library"], r["size"], r["mean"]) for r in simple["results"]],
            [("scah (JNI)", 100, 1.0), ("jsoup", 100, 4.0)],
        )
        self.assertAlmostEqual(simple["results"][1]["stdev"], (2 / 3) ** 0.5)
        whatwg = json.loads((Path(self.tmp.name) / "java" / "whatwg-all-links.json").read_text())
        self.assertIsNone(whatwg["results"][0]["size"])

    def test_import_benchmarkdotnet_reads_library_parameter_and_converts_ns(self):
        def bench(method, library, mean_ns):
            return {
                "Method": method,
                "Parameters": "Library=HtmlA(...)zzler [25]",
                "FullName": f'Scah.Benchmarks.ScrapeBenchmark.{method}(Library: "{library}")',
                "Statistics": {"Mean": mean_ns, "OriginalValues": [mean_ns * 0.9, mean_ns * 1.1]},
            }

        source = Path(self.tmp.name) / "report-full.json"
        source.write_text(
            json.dumps(
                {
                    "HostEnvironmentInfo": {"RuntimeVersion": ".NET 10.0.14 (10.0.14, 10.0.1426.52326)"},
                    "Benchmarks": [
                        bench("NestedAll", "HtmlAgilityPack + Fizzler", 3_000_000),
                        bench("NestedAll", "scah", 1_000_000),
                    ],
                }
            )
        )
        written = report.import_benchmarkdotnet(source, size=100)

        document = json.loads(written[0].read_text())
        self.assertEqual(written[0].parent.name, "csharp")
        self.assertEqual(document["scenario"], "nested-all")
        self.assertEqual(document["environment"]["runtime"], ".NET 10.0.14")
        self.assertEqual(
            [(r["library"], r["mean"], r["samples"]) for r in document["results"]],
            [("scah", 1.0, [0.9, 1.1]), ("HtmlAgilityPack + Fizzler", 3.0, [2.7, 3.3])],
        )

    def test_readme_block_is_regenerated_from_results(self):
        self.write_python_results({"Other": 5.0, "Scah": 2.0, "Tags": 9.0})
        self.write_python_results({"Other": 4.0, "Scah": 2.0}, "nested-all")
        text = "intro\n<!-- benchmarks:python -->\nstale\n<!-- /benchmarks:python -->\noutro\n"
        rendered = report.render_readme(text)

        self.assertNotIn("stale", rendered)
        self.assertTrue(rendered.startswith("intro\n<!-- benchmarks:python -->\n| Library | Nested (all) | Flat (all) |"))
        self.assertIn("| **Scah** | **2.00 ms** | **2.00 ms** |", rendered)
        self.assertIn("| Other | 4.00 ms (2.00×) | 5.00 ms (2.50×) |", rendered)
        self.assertIn("| Tags | — | 9.00 ms (4.50×) |", rendered)
        self.assertIn("\n- No Nested (all) time for Tags: finds tags only.\n- Other reads outer HTML.\n", rendered)
        self.assertIn("on Test CPU, CPython 3;", rendered)
        self.assertTrue(rendered.endswith("<!-- /benchmarks:python -->\noutro\n"))
        self.assertEqual(report.render_readme(rendered), rendered)

    def test_invalid_results_are_rejected_on_import_and_on_read(self):
        [path] = self.write_python_results({"Other": 5.0, "Scah": 2.0, "Tags": 9.0})
        valid = json.loads(path.read_text())
        report.validate("python", "simple-all", valid)

        def drop_library(document):
            document["results"].pop()

        def repeat_library(document):
            document["results"].append(document["results"][0])

        def add_unknown_library(document):
            document["results"][0]["library"] = "Unknown"

        def zero_mean(document):
            document["results"][0].update(mean=0.0, samples=[0.0, 0.0])

        def nan_mean(document):
            document["results"][0]["mean"] = float("nan")

        def nan_sample(document):
            document["results"][0]["samples"][0] = float("nan")

        def edited_mean(document):
            document["results"][0]["mean"] *= 1.01

        def lost_samples(document):
            document["results"][0]["samples"] = []

        def other_size(document):
            for row in document["results"]:
                row["size"] = 99

        def no_rows(document):
            document["results"] = []

        def other_scenario(document):
            document["scenario"] = "nested-all"

        for corrupt in (
            drop_library, repeat_library, add_unknown_library, zero_mean, nan_mean, nan_sample,
            edited_mean, lost_samples, other_size, no_rows, other_scenario,
        ):
            with self.subTest(corrupt.__name__):
                document = copy.deepcopy(valid)
                corrupt(document)
                with self.assertRaises(SystemExit):
                    report.validate("python", "simple-all", document)
                path.write_text(json.dumps(document))
                with self.assertRaises(SystemExit):
                    report.render_table("python")

    def test_a_bad_run_leaves_the_published_results_alone(self):
        [path] = self.write_python_results({"Other": 5.0, "Scah": 2.0, "Tags": 9.0})
        published = path.read_text()
        with self.assertRaises(SystemExit):
            self.write_python_results({"Other": 6.0, "Scah": 3.0})
        self.assertEqual(path.read_text(), published)

    def test_results_for_another_copy_of_the_specification_are_rejected(self):
        rows = [report.measured_row("jsoup", None, 2.0, [2.0, 2.0])]
        with mock.patch.object(report, "whatwg_input_identity", return_value={"input_sha256": "other"}):
            with self.assertRaises(SystemExit):
                report.write_results("java", environment(), {"whatwg-all-links": rows})

    def test_a_missing_scenario_is_rejected(self):
        self.write_python_results({"Other": 5.0, "Scah": 2.0, "Tags": 9.0})
        with self.assertRaises(SystemExit):
            report.render_table("python")

    def write_nested_results_on(self, machine, scah, other, commit=COMMIT):
        rows = [report.measured_row(n, 100, m, [m, m]) for n, m in (("Scah", scah), ("Other", other))]
        origin = {**environment(), "cpu": machine or "Headline CPU", "commit": commit}
        results_dir = report.RESULTS_DIR / report.OTHER_MACHINES / machine if machine else report.RESULTS_DIR
        with mock.patch.object(report, "RESULTS_DIR", results_dir):
            report.write_results("python", origin, {"nested-all": rows})

    def test_machines_are_shown_side_by_side(self):
        one_scenario = {**SUITES["python"], "scenarios": ["nested-all"]}
        report.COMPARISON["suites"] = {"python": one_scenario}
        self.write_nested_results_on(None, 2.0, 3.0)
        self.write_nested_results_on("laptop", 4.0, 2.0)
        rendered = report.render_readme("<!-- machines:python -->\nstale\n<!-- /machines:python -->\n")

        self.assertIn("| **Scah** | 2.00 ms / 4.00 ms |", rendered)
        self.assertIn("| Other | 1.50× / 0.50×‡ |", rendered)
        self.assertIn("Machines, in order: Headline CPU / laptop. ‡", rendered)
        self.assertEqual(report.render_readme(rendered), rendered)

        self.write_nested_results_on("laptop", 4.0, 2.0, commit="1" * 40)
        with self.assertRaises(SystemExit):
            report.render_machines("python")

    def test_wide_spread_is_marked(self):
        rows = [
            report.measured_row("Scah", 100, 2.0, [2.0, 2.0]),
            report.measured_row("Other", 100, 4.0, [3.0, 5.0]),
        ]
        report.write_results("python", environment(), {"nested-all": rows})
        document = json.loads(report.result_path("python", "nested-all").read_text())
        column = report.headline_column("nested-all", document)
        self.assertEqual(report.library_row("Other", [column], "Scah"), ["Other", "4.00 ms (2.00×)†"])

    def test_library_row_uses_each_columns_baseline_spelling(self):
        columns = [
            report.Column("simple-all", 100, {"scah": 1.0, "other": 2.0}),
            report.Column("simple-first", 100, {"Scah": 2.0, "other": 4.0}),
        ]
        self.assertEqual(
            report.library_row("other", columns, "scah"),
            ["other", "2.00 ms (2.00×)", "4.00 ms (2.00×)"],
        )


class PublishedClaimsTests(unittest.TestCase):
    """The multipliers written out in the READMEs, which `report.py readme` doesn't render."""

    # Each number in the README sentence, in order, with the results row behind it.
    WHATWG_CLAIMS = {
        "README.md": [
            ("rust", "lol_html"),
            ("rust", "scraper"),
            ("python", "Selectolax"),
            ("python", "BS4 (lxml)"),
            ("node", "linkedom"),
            ("node", "cheerio"),
            ("java", "jsoup"),
            ("csharp", "AngleSharp"),
        ],
        "crates/bindings/scah-python/README.md": [("python", "Selectolax"), ("python", "BS4 (lxml)")],
        "crates/bindings/scah-node/README.md": [("node", "linkedom"), ("node", "cheerio")],
        "crates/bindings/scah-java/README.md": [("java", "jsoup")],
        "crates/bindings/scah-csharp/README.md": [("csharp", "AngleSharp"), ("csharp", "HtmlAgilityPack")],
    }

    def test_whatwg_multipliers_match_the_results(self):
        for readme, rows in self.WHATWG_CLAIMS.items():
            text = " ".join((report.REPO_ROOT / readme).read_text().split())
            [sentence] = re.findall(
                r"every link in the 15 MB WHATWG HTML specification (.*?)\.(?= See| ```| \[| -|$)", text, re.I
            )
            stated = [float(number) for number in re.findall(r"([\d.]+)×", sentence)]
            self.assertEqual(len(stated), len(rows), f"{readme}: {sentence}")
            for multiplier, (suite, library) in zip(stated, rows):
                document = report.load_results(suite)["whatwg-all-links"]
                means = report.headline_column("whatwg-all-links", document).means
                measured = means[library] / means[report.find_baseline(list(means))]
                with self.subTest(readme=readme, library=library, stated=multiplier, measured=measured):
                    self.assertLess(abs(measured / multiplier - 1), 0.1)


if __name__ == "__main__":
    unittest.main()
