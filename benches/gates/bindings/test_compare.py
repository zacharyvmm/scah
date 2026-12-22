import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parent))
import compare  # noqa: E402


class CompareTests(unittest.TestCase):
    def gate(self, base, candidate):
        with tempfile.TemporaryDirectory() as directory:
            for build, rounds in (("base", base), ("candidate", candidate)):
                for number, timings in enumerate(rounds, start=1):
                    path = Path(directory) / f"python-{build}-{number}.json"
                    path.write_text(json.dumps(timings))
            argv = ["compare.py", directory, "--rounds", str(len(base)), "--limit", "1.05", "--languages", "python"]
            with mock.patch.object(sys, "argv", argv), contextlib.redirect_stdout(io.StringIO()):
                return compare.main()

    def test_a_build_matches_itself_and_a_regression_fails(self):
        self.assertEqual(self.gate([{"parse": 100}] * 2, [{"parse": 100}] * 2), 0)
        self.assertEqual(self.gate([{"parse": 100}] * 2, [{"parse": 105}] * 2), 0)
        self.assertEqual(self.gate([{"parse": 100}] * 2, [{"parse": 106}] * 2), 1)

    def test_invalid_timings_are_an_error(self):
        valid = {"parse": 100}
        for bad in ({}, {"parse": float("nan")}, {"parse": 0}, {"parse": 100, "read": 1}, {"read": 100}):
            with self.subTest(bad):
                with self.assertRaises(SystemExit):
                    self.gate([valid, valid], [valid, bad])
                with self.assertRaises(SystemExit):
                    self.gate([valid, bad], [valid, valid])


if __name__ == "__main__":
    unittest.main()
