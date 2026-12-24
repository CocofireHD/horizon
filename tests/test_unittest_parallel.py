"""Check parallel discovery and forked test cleanup against unittest behavior."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest

ROOT = Path(__file__).resolve().parents[1]


class PackageDiscoveryTests(unittest.TestCase):
    def test_cli_discovers_package_initializers_and_honors_load_tests(self):
        passing_test = """\
import unittest

class FixtureTest(unittest.TestCase):
    def test_passes(self):
        self.assertTrue(True)
"""
        load_tests = """\
import unittest

def load_tests(loader, tests, pattern):
    def selected_by_hook():
        if pattern != "test*.py":
            raise AssertionError(f"unexpected discovery pattern: {pattern}")
    return unittest.TestSuite([unittest.FunctionTestCase(selected_by_hook)])
"""
        hidden_test = """\
import unittest

class HiddenTest(unittest.TestCase):
    def test_left_out_by_the_hook(self):
        self.assertTrue(True)
"""
        inputs = {
            "test_regular.py": passing_test,
            "plain_package/__init__.py": passing_test,
            "plain_package/test_nested.py": passing_test,
            "hook_package/__init__.py": load_tests,
            "hook_package/test_unselected.py": hidden_test,
            "hook_package/inner/__init__.py": "",
            "hook_package/inner/test_deeper.py": hidden_test,
        }
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            script = root / "tools/ci/unittest_parallel.py"
            script.parent.mkdir(parents=True)
            shutil.copyfile(ROOT / "tools/ci/unittest_parallel.py", script)
            for relative, source in inputs.items():
                target = root / "tests" / relative
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text(source, encoding="utf-8")

            expected = subprocess.run(
                [sys.executable, "-m", "unittest", "discover", "-s", "tests"],
                cwd=root, capture_output=True, encoding="utf-8", timeout=30,
            )
            result = subprocess.run(
                [sys.executable, str(script), "--jobs", "2"],
                cwd=root, capture_output=True, encoding="utf-8", timeout=30,
            )

        self.assertEqual(expected.returncode, 0, expected.stderr)
        self.assertIn("Ran 4 tests", expected.stderr)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        # Plain discovery runs only what the hook returns; the two modules it leaves out run too.
        self.assertIn("Ran 6 tests in 5", result.stdout)
        self.assertRegex(result.stdout, r"plain_package \(2 tests,")
        self.assertRegex(result.stdout, r"hook_package \(1 tests,")
        self.assertRegex(result.stdout, r"hook_package\.test_unselected \(1 tests,")
        self.assertRegex(result.stdout, r"hook_package\.inner\.test_deeper \(1 tests,")
        self.assertRegex(result.stdout, r"test_regular \(1 tests,")


@unittest.skipUnless(hasattr(os, "fork"), "needs fork")
class ForkedChildExitTests(unittest.TestCase):
    def test_child_runs_atexit_handlers_before_exiting(self):
        # A module that made scratch folders through tools.lab leaves them behind if the child's
        # os._exit skips atexit; the handler here stands in for that cleanup.
        script = textwrap.dedent(
            """
            import atexit, os, sys, tempfile
            sys.path.insert(0, "tools/ci")
            import unittest_parallel
            read, write = os.pipe()
            atexit.register(lambda: os.write(write, b"ran"))
            output = tempfile.TemporaryFile(mode="w+")
            pid = os.fork()
            if pid == 0:
                unittest_parallel.child(["no_such_module"], output)
            os.close(write)
            os.waitpid(pid, 0)
            sys.exit(0 if os.read(read, 3) == b"ran" else 1)
            """
        )
        result = subprocess.run(
            [sys.executable, "-c", script], cwd=ROOT, capture_output=True, text=True, check=False,
        )
        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
