#!/usr/bin/env python3
"""One version, or no build (audit R10, P-62).

`Cargo.toml` is the single source. Everything else that names a version is
checked against it, because the artifacts already shipped a desktop labelled
1.6.0 next to an extension labelled 2.2.0, and the release notes had to explain
the difference instead of the build being right.

Run without arguments to check; `--set X.Y.Z` rewrites the source and every copy
in one step, so the next bump cannot be a partial one.

    python3 scripts/check-version.py
    python3 scripts/check-version.py --set 1.7.0
"""

from __future__ import annotations

import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
SOURCE = ROOT / "Cargo.toml"

# (label, path, how to read the version, how to write it)
CARGO_TOML_RE = re.compile(r'(?m)^(\[workspace\.package\][^\[]*?^version\s*=\s*")([^"]+)(")')
LOCK_RE = re.compile(r'(?m)^(name = "(getwort-[a-z]+)"\nversion = ")([^"]+)(")')


def read_source() -> str:
    text = SOURCE.read_text()
    match = CARGO_TOML_RE.search(text)
    if not match:
        raise SystemExit("Cargo.toml has no [workspace.package] version")
    return match.group(2)


def write_source(version: str) -> None:
    text = SOURCE.read_text()
    text = CARGO_TOML_RE.sub(lambda m: f'{m.group(1)}{version}{m.group(3)}', text, count=1)
    SOURCE.write_text(text)


def cargo_lock_versions() -> list[tuple[str, str]]:
    lock = ROOT / "Cargo.lock"
    if not lock.exists():
        return []
    return [(name, version) for _, name, version, _ in LOCK_RE.findall(lock.read_text())]


def write_cargo_lock(version: str) -> None:
    lock = ROOT / "Cargo.lock"
    if not lock.exists():
        return
    text = lock.read_text()

    def swap(match: re.Match[str]) -> str:
        return f'{match.group(1)}{version}{match.group(4)}'

    lock.write_text(LOCK_RE.sub(swap, text))


def json_version(path: pathlib.Path) -> str:
    return str(json.loads(path.read_text()).get("version", ""))


def set_json_version(path: pathlib.Path, version: str) -> None:
    data = json.loads(path.read_text())
    data["version"] = version
    # Keep the file's own formatting: two spaces, trailing newline, no sort.
    path.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n")


def main() -> int:
    if len(sys.argv) == 3 and sys.argv[1] == "--set":
        wanted = sys.argv[2]
        if not re.fullmatch(r"\d+\.\d+\.\d+", wanted):
            print(f"not a version: {wanted}", file=sys.stderr)
            return 2
        write_source(wanted)
        write_cargo_lock(wanted)
        for relative in ("src-tauri/tauri.conf.json", "web/package.json", "extension/manifest.json"):
            path = ROOT / relative
            if path.exists():
                set_json_version(path, wanted)
        print(f"version set to {wanted} in Cargo.toml, Cargo.lock and every manifest")
        return 0

    version = read_source()
    problems: list[str] = []

    for relative in ("src-tauri/tauri.conf.json", "web/package.json", "extension/manifest.json"):
        path = ROOT / relative
        if not path.exists():
            problems.append(f"{relative}: missing")
            continue
        found = json_version(path)
        status = "ok" if found == version else "MISMATCH"
        print(f"{status:<9} {relative:<32} {found or '(none)'}")
        if found != version:
            problems.append(f"{relative}: {found} != {version}")

    for name, found in cargo_lock_versions():
        status = "ok" if found == version else "MISMATCH"
        print(f"{status:<9} Cargo.lock ({name}){'':<14} {found}")
        if found != version:
            problems.append(f"Cargo.lock {name}: {found} != {version}")

    # The extension archives carry the version in their file name; a stale one is
    # the exact artifact mix-up this check exists to prevent.
    for archive in sorted((ROOT / "extension" / "dist").glob("GetWort-*.zip")):
        found = archive.name.split("-")[1]
        status = "ok" if found == version else "MISMATCH"
        print(f"{status:<9} {archive.relative_to(ROOT)}{'':<6} {found}")
        if found != version:
            problems.append(f"{archive.relative_to(ROOT)}: {found} != {version}")

    print(f"\nsource: Cargo.toml [workspace.package] version = {version}")
    if problems:
        print(f"\n{len(problems)} mismatch(es):", file=sys.stderr)
        for problem in problems:
            print(f"  - {problem}", file=sys.stderr)
        print("\nFix them in one step: python3 scripts/check-version.py --set " + version, file=sys.stderr)
        return 1
    print("every manifest and artifact name agrees")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
