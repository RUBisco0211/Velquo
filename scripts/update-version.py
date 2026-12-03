#!/usr/bin/env python3
"""Update the native package version and its lockfile; never build or publish."""
import argparse
import re
import subprocess
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version", help="Semantic version without a leading v")
    args = parser.parse_args()
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?", args.version):
        parser.error("Expected a semantic version, for example 1.5.0 or 1.5.0-beta.1")
    root = Path(__file__).resolve().parent.parent
    manifest = root / "Cargo.toml"
    original = manifest.read_text()
    updated, count = re.subn(r'(?m)^version = "[^"]+"$', f'version = "{args.version}"', original, count=1)
    if count != 1:
        parser.error("Could not locate the package version in Cargo.toml")
    manifest.write_text(updated)
    try:
        subprocess.run(["cargo", "update", "--workspace", "--offline"], cwd=root, check=True)
    except (OSError, subprocess.CalledProcessError):
        manifest.write_text(original)
        raise
    print(f"Native package version is {args.version}; review Cargo.toml and Cargo.lock before committing.")


if __name__ == "__main__":
    main()
