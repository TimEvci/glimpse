import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import unittest

REPO_ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
WRONG_PY = os.path.join(os.path.dirname(__file__), "wrong.py")
CASES_DIR = os.path.join(os.path.dirname(__file__), "app", "cases")


def load_wrong():
    spec = importlib.util.spec_from_file_location("quayside_wrong", WRONG_PY)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


wrong = load_wrong()


class WrongMutantTests(unittest.TestCase):
    def test_generates_all_quayside_mutants(self):
        with tempfile.TemporaryDirectory() as tmp:
            files = wrong.generate_mutants(CASES_DIR, tmp)
            self.assertEqual(len(files), 142)
            self.assertEqual(len({os.path.basename(f) for f in files}), 142)
            kinds = set()
            for path in files:
                with open(path, encoding="utf-8") as fh:
                    data = json.load(fh)
                for action in data["actions"]:
                    if "expect" in action:
                        kinds.add(action["expect"])
            self.assertEqual(kinds, set(wrong.CHECKS.keys()))

    def test_covers_all_previously_untested_submodes(self):
        with tempfile.TemporaryDirectory() as tmp:
            files = wrong.generate_mutants(CASES_DIR, tmp)
            by_name = {os.path.basename(f): f for f in files}

            with open(by_name["invoices__create__019_url.json"], encoding="utf-8") as fh:
                self.assertIn(wrong.TOKEN, json.load(fh)["actions"][-1]["regex"])
            with open(by_name["auth__sign-up-trial__012_text.json"], encoding="utf-8") as fh:
                self.assertIn(wrong.TOKEN, json.load(fh)["actions"][-1]["contains"])
            with open(by_name["auth__admin-sign-out__001_attr.json"], encoding="utf-8") as fh:
                self.assertIn(wrong.TOKEN, json.load(fh)["actions"][-1]["is"])
            with open(by_name["invoices__sort-filter__016_list.json"], encoding="utf-8") as fh:
                self.assertIn(wrong.TOKEN, json.load(fh)["actions"][-1]["is"][0])
            with open(by_name["offline__000_http.json"], encoding="utf-8") as fh:
                self.assertFalse(json.load(fh)["actions"][-1]["is"]["ok"])
            with open(by_name["payments__pay-live__010_http.json"], encoding="utf-8") as fh:
                self.assertIn(wrong.TOKEN, json.load(fh)["actions"][-1]["has"]["subject"])
            with open(by_name["settings-logo__012_image.json"], encoding="utf-8") as fh:
                self.assertEqual(json.load(fh)["actions"][-1]["width"], 255)
            with open(by_name["screenshots__invoices-desktop-light__006_no_sideways_scroll.json"], encoding="utf-8") as fh:
                actions = json.load(fh)["actions"]
                self.assertEqual(actions[0]["do"], "navigate")
                self.assertNotIn("width", actions[0])
                self.assertEqual(actions[2]["do"], "viewport")
                self.assertEqual(actions[2]["width"], 120)

    def test_case_filter_limits_mutants(self):
        with tempfile.TemporaryDirectory() as tmp:
            files = wrong.generate_mutants(CASES_DIR, tmp, filters=["offline.json"])
            self.assertEqual(len(files), 3)

    def test_unrecognized_expect_submode_exits_nonzero(self):
        with tempfile.TemporaryDirectory() as tmp:
            case_path = os.path.join(tmp, "bad-submode.json")
            out_dir = os.path.join(tmp, "out")
            with open(case_path, "w", encoding="utf-8") as fh:
                json.dump(
                    {
                        "case": "unknown submode",
                        "world": {"snapshot": "target/qs-admin", "base": "http://127.0.0.1:3100"},
                        "actions": [{"expect": "url", "exact": "http://127.0.0.1:3100/dashboard"}],
                    },
                    fh,
                )
            proc = subprocess.run(
                [sys.executable, WRONG_PY, case_path, "--out", out_dir, "--generate-only"],
                capture_output=True,
                text=True,
                cwd=REPO_ROOT,
            )
            self.assertNotEqual(proc.returncode, 0)
            self.assertIn("unknown keys", proc.stderr)

    def test_unrecognized_expect_kind_exits_nonzero(self):
        with tempfile.TemporaryDirectory() as tmp:
            case_path = os.path.join(tmp, "bad-kind.json")
            out_dir = os.path.join(tmp, "out")
            with open(case_path, "w", encoding="utf-8") as fh:
                json.dump(
                    {
                        "case": "unknown kind",
                        "world": {"snapshot": "target/qs-admin", "base": "http://127.0.0.1:3100"},
                        "actions": [{"expect": "cookie", "name": "sid"}],
                    },
                    fh,
                )
            proc = subprocess.run(
                [sys.executable, WRONG_PY, case_path, "--out", out_dir, "--generate-only"],
                capture_output=True,
                text=True,
                cwd=REPO_ROOT,
            )
            self.assertNotEqual(proc.returncode, 0)
            self.assertIn("unknown expect check", proc.stderr)

    def test_missing_submode_exits_nonzero(self):
        with tempfile.TemporaryDirectory() as tmp:
            case_path = os.path.join(tmp, "missing-submode.json")
            out_dir = os.path.join(tmp, "out")
            with open(case_path, "w", encoding="utf-8") as fh:
                json.dump(
                    {
                        "case": "missing submode",
                        "world": {"snapshot": "target/qs-admin", "base": "http://127.0.0.1:3100"},
                        "actions": [{"expect": "text", "target": {"text": "Hello"}}],
                    },
                    fh,
                )
            proc = subprocess.run(
                [sys.executable, WRONG_PY, case_path, "--out", out_dir, "--generate-only"],
                capture_output=True,
                text=True,
                cwd=REPO_ROOT,
            )
            self.assertNotEqual(proc.returncode, 0)

    def test_evaluate_run_rejects_pass_and_invalid(self):
        files = ["a.json", "b.json"]
        ok, failed_n, passed_n, invalid_n, _ = wrong.evaluate_run(
            files,
            "FAIL  guest    0.10 s  a.json\nFAIL  guest    0.10 s  b.json\n",
            "",
            1,
        )
        self.assertTrue(ok)
        self.assertEqual((failed_n, passed_n, invalid_n), (2, 0, 0))

        ok, failed_n, passed_n, invalid_n, _ = wrong.evaluate_run(
            files,
            "FAIL  guest    0.10 s  a.json\nINVALID  b.json\n",
            "",
            1,
        )
        self.assertFalse(ok)
        self.assertEqual((failed_n, passed_n, invalid_n), (1, 0, 1))

        ok, failed_n, passed_n, invalid_n, _ = wrong.evaluate_run(
            files,
            "FAIL  guest    0.10 s  a.json\npass  guest    0.10 s  b.json\n",
            "",
            1,
        )
        self.assertFalse(ok)
        self.assertEqual((failed_n, passed_n, invalid_n), (1, 1, 0))


if __name__ == "__main__":
    unittest.main()
