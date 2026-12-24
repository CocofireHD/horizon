#!/usr/bin/env python3
"""The repository's formatting scan used by `tools/pr_ready.py`.

    python3 tools/ci/format_scan.py

`cargo fmt --all` reaches only the modules a `mod` line names, so it misses the gameplay modules the build derives
(`.game-area`), the API and vocabulary files a build script includes, and the generator's and wire loopback's
fixtures. Each of those is checked by path as well. Every check runs, so one run names every unformatted file; the
exit status is 1 if any of them failed. On Windows, Cargo targets are checked one workspace package at a time,
and path-based rustfmt checks also fit the Windows command-line limit. The launcher is a separate workspace with
its own check.
"""

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
# Every `.rs` file under these folders, checked one file at a time (no child modules followed).
TREES = ("crates/horizon-mod-api/src", "crates/horizon-mod-vocab/src", "crates/horizon-client/src/game")
# Files no `mod` line reaches.
DISCOVERED = ("crates/horizon-mod-api-gen/dispatch-tests/src/fixtures/*.rs",
              "crates/horizon-mod-api-gen/dispatch-tests/src/fixtures/*/*.rs",
              "crates/horizon-mod-wasm/wire-loopback/tests/wire_loopback/*.rs")
RUSTFMT = ["rustfmt", "--edition", "2024", "--check", "--config", "skip_children=true"]
CHUNK = 200
WINDOWS_COMMAND_LIMIT = 32_767  # CreateProcessW counts UTF-16 code units, including the terminating NUL.


def windows_command_units(command: list[str]) -> int:
    quoted = subprocess.list2cmdline(command)
    return len(quoted.encode("utf-16-le", errors="surrogatepass")) // 2 + 1


def windows_rustfmt_commands(files):
    prefix_units = windows_command_units(RUSTFMT)
    units = prefix_units
    chunk = []
    for path in files:
        # When appending an argument, a separating space replaces its standalone terminating NUL.
        path_units = windows_command_units([path])
        if prefix_units + path_units > WINDOWS_COMMAND_LIMIT:
            raise ValueError(f"{path}: cannot fit in a Windows rustfmt command line")
        if len(chunk) == CHUNK or units + path_units > WINDOWS_COMMAND_LIMIT:
            yield RUSTFMT + chunk
            chunk = []
            units = prefix_units
        chunk.append(path)
        units += path_units
    if chunk:
        yield RUSTFMT + chunk


def commands(root: Path, *, windows: bool = False) -> list[list[str]]:
    workspace = [["cargo", "fmt", "--all", "--", "--check"]]
    if windows:
        # cargo fmt --all sends every target path to one rustfmt invocation per edition.
        # On Windows that can exceed CreateProcess's command-line limit before rustfmt starts.
        metadata = subprocess.check_output(["cargo", "metadata", "--no-deps", "--format-version", "1"],
                                           cwd=root, encoding="utf-8")
        workspace = [["cargo", "fmt", "-p", package["name"], "--", "--check"]
                     for package in json.loads(metadata)["packages"]]
    files = sorted(path.relative_to(root).as_posix() for tree in TREES for path in (root / tree).rglob("*.rs"))
    files += sorted(path.relative_to(root).as_posix() for pattern in DISCOVERED for path in root.glob(pattern))
    if windows:
        return workspace + list(windows_rustfmt_commands(files))
    return workspace + [
        RUSTFMT + files[start:start + CHUNK] for start in range(0, len(files), CHUNK)]


def main() -> int:
    try:
        checks = commands(ROOT, windows=sys.platform == "win32")
    except ValueError as error:
        print(f"format_scan: {error}", file=sys.stderr)
        return 1
    failed = [command for command in checks if subprocess.run(command, cwd=ROOT).returncode != 0]
    if failed:
        print(f"format_scan: {len(failed)} formatting check(s) failed; the differences are above.", file=sys.stderr)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
