import contextlib
import io
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from tools.ci import format_scan  # noqa: E402


class FormatScanTest(unittest.TestCase):
    def test_cargo_fmt_then_every_file_no_mod_line_reaches_by_path(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for path in ("crates/horizon-client/src/game/world/levels.rs",
                         "crates/horizon-client/src/game/world/levels/tests.rs",
                         "crates/horizon-mod-api/src/lib.rs",
                         "crates/horizon-mod-vocab/src/hooks/player.rs",
                         "crates/horizon-mod-api-gen/dispatch-tests/src/fixtures/a.rs",
                         "crates/horizon-mod-api-gen/dispatch-tests/src/fixtures/b/c.rs",
                         "crates/horizon-mod-wasm/wire-loopback/tests/wire_loopback/d.rs",
                         # Reached by cargo fmt through its `mod` lines, so not listed by path.
                         "crates/horizon-client/src/lib.rs",
                         "crates/horizon-client/src/game/world/notes.md"):
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                (root / path).write_text("")
            self.assertEqual(format_scan.commands(root), [
                ["cargo", "fmt", "--all", "--", "--check"],
                ["rustfmt", "--edition", "2024", "--check", "--config", "skip_children=true",
                 "crates/horizon-client/src/game/world/levels.rs",
                 "crates/horizon-client/src/game/world/levels/tests.rs",
                 "crates/horizon-mod-api/src/lib.rs",
                 "crates/horizon-mod-vocab/src/hooks/player.rs",
                 "crates/horizon-mod-api-gen/dispatch-tests/src/fixtures/a.rs",
                 "crates/horizon-mod-api-gen/dispatch-tests/src/fixtures/b/c.rs",
                 "crates/horizon-mod-wasm/wire-loopback/tests/wire_loopback/d.rs"],
            ])

    def test_windows_checks_each_workspace_package_in_its_own_cargo_invocation(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            metadata = '{"packages": [{"name": "first"}, {"name": "second"}]}'
            with mock.patch.object(format_scan.subprocess, "check_output", return_value=metadata):
                self.assertEqual(format_scan.commands(root, windows=True), [
                    ["cargo", "fmt", "-p", "first", "--", "--check"],
                    ["cargo", "fmt", "-p", "second", "--", "--check"],
                ])

    def test_windows_batches_fit_the_utf16_command_line_limit(self):
        def command_units(command):
            return len(subprocess.list2cmdline(command).encode("utf-16-le")) // 2 + 1

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            game = (root / "crates/horizon-client/src/game" / "spatial navigation" / ("long_" + "x" * 29)
                    / ("section_" + "x" * 35) / ("area_" + "\U00010400" * 16))
            game.mkdir(parents=True)
            files = []
            for index in range(format_scan.CHUNK):
                path = game / f"m{index:03}.rs"
                path.touch()
                files.append(path.relative_to(root).as_posix())
            unbatched = format_scan.RUSTFMT + files
            self.assertLessEqual(len(subprocess.list2cmdline(unbatched)) + 1, 32_767)
            self.assertGreater(command_units(unbatched), 32_767)

            with mock.patch("shutil.which", return_value=None), \
                    mock.patch.object(format_scan.subprocess, "check_output",
                                      return_value='{"packages": [{"name": "fixture"}]}'):
                cargo, *batches = format_scan.commands(root, windows=True)
            self.assertEqual(cargo, ["cargo", "fmt", "-p", "fixture", "--", "--check"])
            prefix = len(format_scan.RUSTFMT)
            self.assertEqual([path for command in batches for path in command[prefix:]], files)
            for command in batches:
                self.assertEqual(command[:prefix], format_scan.RUSTFMT)
                self.assertLessEqual(len(command) - prefix, format_scan.CHUNK)
                self.assertLessEqual(command_units(command), 32_767)

    def test_windows_counts_the_selected_and_forwarded_executable_paths(self):
        def command_units(command):
            return len(subprocess.list2cmdline(command).encode("utf-16-le")) // 2 + 1

        for rustup_available in (False, True):
            with self.subTest(rustup_available=rustup_available), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                game = root / "crates/horizon-client/src/game"
                game.mkdir(parents=True)
                paths = []
                for name in ("a.rs", "b.rs"):
                    path = game / name
                    path.touch()
                    paths.append(path.relative_to(root).as_posix())
                long_bin = root / ("nested toolchain " + "x" * 80) / "bin"
                selected = (root / "proxy" if rustup_available else long_bin) / "rustfmt.exe"
                rustup = root / "proxy/rustup.exe" if rustup_available else None
                forwarded = long_bin / "rustfmt.exe"
                flags = format_scan.RUSTFMT[1:]
                limit = command_units([str(forwarded), *flags, paths[0]])
                self.assertLess(command_units(format_scan.RUSTFMT + paths), limit)
                metadata = '{"packages": [{"name": "fixture"}]}'
                located = {"rustfmt": str(selected), "rustup": str(rustup) if rustup else None}
                with mock.patch("shutil.which", side_effect=located.get), \
                        mock.patch.object(format_scan, "WINDOWS_COMMAND_LIMIT", limit), \
                        mock.patch.object(format_scan.subprocess, "check_output", return_value=metadata), \
                        mock.patch.object(format_scan.subprocess, "run", return_value=subprocess.CompletedProcess(
                            [], 0, stdout=str(forwarded) + "\n", stderr="")) as probe:
                    cargo, *batches = format_scan.commands(root, windows=True)
                self.assertEqual(cargo, ["cargo", "fmt", "-p", "fixture", "--", "--check"])
                self.assertEqual(batches, [format_scan.RUSTFMT + [path] for path in paths])
                if rustup:
                    probe.assert_called_once()
                    self.assertEqual(probe.call_args.args[0], [str(rustup), "which", "rustfmt"])
                    self.assertEqual(probe.call_args.kwargs["cwd"], root)
                else:
                    probe.assert_not_called()

    def test_one_oversized_windows_path_does_not_skip_other_checks(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            game = root / "crates/horizon-client/src/game"
            game.mkdir(parents=True)
            short = [game / name for name in ("a.rs", "z.rs")]
            oversized = game / "b" / ("long_" + "x" * 60) / "fixture.rs"
            oversized.parent.mkdir(parents=True)
            for path in [*short, oversized]:
                path.touch()
            paths = [path.relative_to(root).as_posix() for path in short]
            limit = format_scan.windows_command_units(format_scan.RUSTFMT + [paths[0]])
            ran = []
            with mock.patch("shutil.which", return_value=None), \
                    mock.patch.object(format_scan, "ROOT", root), \
                    mock.patch.object(format_scan, "WINDOWS_COMMAND_LIMIT", limit), \
                    mock.patch.object(format_scan.sys, "platform", "win32"), \
                    mock.patch.object(format_scan.subprocess, "check_output",
                                      return_value='{"packages": [{"name": "fixture"}]}'), \
                    mock.patch.object(format_scan.subprocess, "run",
                                      side_effect=lambda command, cwd: ran.append(command) or mock.Mock(returncode=0)), \
                    contextlib.redirect_stderr(io.StringIO()) as stderr:
                self.assertEqual(format_scan.main(), 1)
            self.assertEqual(ran, [
                ["cargo", "fmt", "-p", "fixture", "--", "--check"],
                *(format_scan.RUSTFMT + [path] for path in paths),
            ])
            self.assertIn(oversized.relative_to(root).as_posix(), stderr.getvalue())

    def test_long_file_lists_are_split_and_every_check_runs(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            game = root / "crates/horizon-client/src/game"
            game.mkdir(parents=True)
            for index in range(format_scan.CHUNK + 1):
                (game / f"m{index:03}.rs").write_text("")
            commands = format_scan.commands(root)
            self.assertEqual([len(command) - len(format_scan.RUSTFMT) for command in commands[1:]],
                             [format_scan.CHUNK, 1])
            ran = []
            # The first rustfmt chunk fails; the second still runs, and the scan fails.
            with mock.patch.object(format_scan, "ROOT", root), \
                    mock.patch.object(format_scan.sys, "platform", "linux"), \
                    mock.patch.object(format_scan.subprocess, "run",
                                      side_effect=lambda command, cwd: ran.append(command) or mock.Mock(
                                          returncode=1 if command == commands[1] else 0)):
                self.assertEqual(format_scan.main(), 1)
            self.assertEqual(ran, commands)


if __name__ == "__main__":
    unittest.main()
