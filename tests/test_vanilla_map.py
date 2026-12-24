"""Tests for vanilla-map references and recorded harness coverage."""

import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from tools import vanilla_map as vm


class CommentTextTest(unittest.TestCase):
    def test_slashes_in_a_string_are_not_a_comment(self):
        line = 'let url = "https://example.invalid//path"; // real comment'
        self.assertEqual(vm.comment_text(line), "// real comment")

    def test_slashes_in_a_raw_string_are_not_a_comment(self):
        line = 'let url = r#"http://net.minecraft.example/FooBar"#; // real comment'
        self.assertEqual(vm.comment_text(line), "// real comment")

    def test_escaped_quote_does_not_end_the_string(self):
        line = r'let s = "a\"//not-a-comment"; // real comment'
        self.assertEqual(vm.comment_text(line), "// real comment")

    def test_char_literal_slashes_are_not_a_comment(self):
        line = "let c = '/'; // real comment"
        self.assertEqual(vm.comment_text(line), "// real comment")

    def test_no_comment_returns_empty(self):
        self.assertEqual(vm.comment_text('let url = "https://example.invalid//path";'), "")

    def test_rust_references_ignores_a_class_inside_a_url_string(self):
        names = vm.Names(["net/minecraft/example/FooBar"])
        lines = 'let url = "http://net.minecraft.example/FooBar"; // plain comment\n'
        refs = vm.rust_references(["example.rs"], names, read=lambda f: lines)
        self.assertEqual(refs, {})


class RecordedDependenciesTest(unittest.TestCase):
    def test_dependency_lists_are_deduplicated_and_keep_empty_records(self):
        with tempfile.TemporaryDirectory() as directory:
            shared = Path(directory)
            self.assertEqual(vm.recorded_dependencies(shared), {})
            dependencies = shared / "dependencies"
            dependencies.mkdir()
            for name, payload in (
                ("demo#1", '{"dependencies": ["b.java", "a.java"]}'),
                ("demo#2", '{"dependencies": ["a.java", "c.java"]}'),
                ("demo#3", '{"dependencies": []}'),
                ("demo#4", '{"dependencies": '),
                ("demo#5", '{}'),
                ("demo#6", '{"dependencies": "invalid"}'),
                ("demo#7", '{"dependencies": ["also_invalid.java", null]}'),
                ("empty", '{"dependencies": []}'),
            ):
                (dependencies / f"{name}.json").write_text(payload, encoding="utf-8")

            self.assertEqual(vm.recorded_dependencies(shared), {
                "demo": ["a.java", "b.java", "c.java"],
                "empty": [],
            })

    def test_cli_maps_oracles_from_each_shard_of_a_harness(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            subprocess.run(["git", "init", "-q"], cwd=root, check=True)
            tool = root / "tools" / "vanilla_map.py"
            tool.parent.mkdir()
            shutil.copyfile(vm.__file__, tool)
            harness = tool.with_name("test_synthetic_parity.py")
            harness.write_text("PARITY_SHARDS = 2\n", encoding="utf-8")

            oracle_folder = Path(vm.ORACLES)
            (root / oracle_folder).mkdir(parents=True)
            shared = root / ".local" / "parity-shared" / "dependencies"
            shared.mkdir(parents=True)
            classes = {}
            for shard, (oracle, name) in enumerate((("ProbeAlpha", "FirstLink"), ("ProbeBeta", "SecondLink")), 1):
                relative = oracle_folder / f"{oracle}.java"
                (root / relative).write_text(f"import net.minecraft.synthetic.{name};\n", encoding="utf-8")
                (shared / f"synthetic#{shard}.json").write_text(
                    json.dumps({"dependencies": [relative.as_posix()]}), encoding="utf-8",
                )
                classes[f"net/minecraft/synthetic/{name}"] = {}

            subprocess.run(["git", "add", "--", harness.relative_to(root).as_posix(), oracle_folder.as_posix()],
                           cwd=root, check=True)
            index = root / "classes.json"
            index.write_text(json.dumps(classes), encoding="utf-8")
            result = subprocess.run(
                [sys.executable, str(tool), str(index), "--all"],
                cwd=root, capture_output=True, encoding="utf-8", timeout=15,
            )

        self.assertEqual(result.returncode, 0, result.stderr)
        mapping = json.loads(result.stdout)
        self.assertEqual(mapping["harnesses"]["synthetic"]["oracles"], ["ProbeAlpha", "ProbeBeta"])
        self.assertEqual(mapping["classes"], {
            "net/minecraft/synthetic/FirstLink": {"rust": {}, "harnesses": ["synthetic"]},
            "net/minecraft/synthetic/SecondLink": {"rust": {}, "harnesses": ["synthetic"]},
        })


if __name__ == "__main__":
    unittest.main()
