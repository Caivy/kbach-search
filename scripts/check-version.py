#!/usr/bin/env python3
"""Check the workspace, lockfile and optional release tag (Python 3.11+)."""

import argparse
from pathlib import Path
import re
import sys
import tomllib


def read_toml(path: Path) -> dict:
    with path.open("rb") as source:
        return tomllib.load(source)


def check_version(root: Path, tag: str | None = None) -> str:
    workspace = read_toml(root / "Cargo.toml")["workspace"]
    version = workspace["package"]["version"]
    if not re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", version):
        raise ValueError("workspace version must be stable SemVer: MAJOR.MINOR.PATCH")
    if any(int(part) > 65535 for part in version.split(".")):
        raise ValueError("version components must be <= 65535 for the Windows installer")
    if tag is not None and tag != f"v{version}":
        raise ValueError(f"tag {tag!r} must match workspace version: v{version}")

    locked = read_toml(root / "Cargo.lock")["package"]
    for member in workspace["members"]:
        package = read_toml(root / member / "Cargo.toml")["package"]
        if package["version"] != {"workspace": True}:
            raise ValueError(f"{member}/Cargo.toml must use version.workspace = true")
        entries = [p for p in locked if p["name"] == package["name"] and "source" not in p]
        if len(entries) != 1 or entries[0]["version"] != version:
            raise ValueError(f"Cargo.lock version for {package['name']} must be {version}; run cargo check --workspace")
    return version


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", help="release tag, e.g. v0.1.0")
    args = parser.parse_args()
    try:
        print(check_version(Path(__file__).resolve().parent.parent, args.tag))
    except (ValueError, KeyError, OSError) as error:
        print(f"version check failed: {error}", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
