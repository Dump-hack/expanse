#!/usr/bin/env python3
import argparse
import json
import re
from pathlib import Path

APP = Path(__file__).resolve().parent.parent / "app"
SEMVER = re.compile(
    r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)"
    r"(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
    r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
)
CARGO_FILES = {
    "src-tauri/Cargo.toml": r"\[package\]",
    "src-tauri/Cargo.lock": r"\[\[package\]\]",
}


def read(path):
    return (APP / path).read_bytes().decode("utf-8")


def format_json(value, original):
    contents = json.dumps(value, ensure_ascii=False, indent=2) + "\n"
    return contents.replace("\n", "\r\n") if "\r\n" in original else contents


def sync(version, check):
    package_path = "package.json"
    lock_path = "package-lock.json"
    original = {path: read(path) for path in (package_path, lock_path, *CARGO_FILES)}
    package = json.loads(original[package_path])
    lock = json.loads(original[lock_path])
    version = package["version"] if version is None else version
    if not isinstance(version, str) or not SEMVER.fullmatch(version):
        raise ValueError("Expected a version such as 1.0.2 or 1.0.2-beta.1")

    config = json.loads(read("src-tauri/tauri.conf.json"))
    if config.get("version") != "../package.json":
        raise ValueError("Tauri version must reference ../package.json")

    package["version"] = version
    lock["version"] = version
    lock["packages"][""]["version"] = version
    updated = {
        package_path: format_json(package, original[package_path]),
        lock_path: format_json(lock, original[lock_path]),
    }
    for path, section in CARGO_FILES.items():
        pattern = rf'(^{section}\s*\nname = "expanse"\s*\nversion = ")[^"]+"'
        updated[path], count = re.subn(
            pattern, lambda match: f'{match[1]}{version}"', original[path], flags=re.MULTILINE
        )
        if count != 1:
            raise ValueError(f"Expected one application version in {path}, found {count}")

    changed = [path for path in updated if updated[path] != original[path]]
    if check and changed:
        raise ValueError(
            f"Version differs in {', '.join(changed)}. "
            "Run python3 scripts/sync-app-version.py."
        )
    for path in changed:
        (APP / path).write_bytes(updated[path].encode("utf-8"))
    print(f"Expanse {version}")


def main():
    parser = argparse.ArgumentParser(
        description="Synchronize the Expanse application version.", allow_abbrev=False
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("version", nargs="?", help="new version (defaults to app/package.json)")
    mode.add_argument("--check", action="store_true", help="check without writing files")
    arguments = parser.parse_args()
    try:
        sync(arguments.version, arguments.check)
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.exit(1, f"{parser.prog}: {error}\n")


if __name__ == "__main__":
    main()
