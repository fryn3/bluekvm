"""Keep release links, the workspace manifest and the lockfile in sync."""

import argparse
import re
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PAGES = ("README.md", "android/README.md", "docs/setup.md")
NOTICES = ("android/app/src/main/assets/NOTICES.txt", "bluekvm/packaging/NOTICES.txt")


def parts(version: str) -> tuple[int, int, int]:
    if not re.fullmatch(r"(?:0|[1-9]\d{0,3})(?:\.(?:0|[1-9]\d{0,2})){2}", version, re.ASCII):
        raise ValueError("Expected MAJOR.MINOR.PATCH without a v prefix")
    major, minor, patch = map(int, version.split("."))
    if major > 2099 or (major, minor, patch) == (0, 0, 0):
        raise ValueError("Version outside the Android versionCode range")
    return major, minor, patch


def current(root: Path) -> str:
    manifest = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    version = manifest["workspace"]["package"]["version"]
    parts(version)
    packages = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))["package"]
    if [p["version"] for p in packages if p["name"] == "bluekvm"] != [version]:
        raise ValueError("The bluekvm entry in Cargo.lock must match Cargo.toml")
    for page in PAGES:
        if version not in (root / page).read_text(encoding="utf-8"):
            raise ValueError(f"Update download links in {page} for {version}")
    for notice in NOTICES:
        if not (root / notice).read_text(encoding="utf-8").startswith(f"bluekvm {version} "):
            raise ValueError(f"Update the bluekvm version in {notice}")
    return version


def bump(root: Path, version: str) -> None:
    old = current(root)
    if parts(version) <= parts(old):
        raise ValueError(f"Choose a newer version than {old}")
    changes = {}
    for name in ("Cargo.toml", "Cargo.lock", *PAGES, *NOTICES):
        path = root / name
        data = path.read_bytes()
        if name.startswith("Cargo."):
            section = b"[workspace.package]" if name == "Cargo.toml" else b'name = "bluekvm"'
            before, sep, block = data.partition(section)
            needle = f'version = "{old}"'.encode()
            if not sep or not block.lstrip().startswith(needle):
                raise ValueError(f"Unexpected version field in {name}")
            data = before + sep + block.replace(needle, f'version = "{version}"'.encode(), 1)
        elif name in NOTICES:
            # Dependency versions in the license list can also match the old app version.
            data = data.replace(f"bluekvm {old} ".encode(), f"bluekvm {version} ".encode(), 1)
            data = data.replace(f"/bluekvm/releases/tag/v{old}".encode(), f"/bluekvm/releases/tag/v{version}".encode())
        else:
            data = data.replace(old.encode(), version.encode())
        changes[path] = data
    for path, data in changes.items():
        path.write_bytes(data)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--set", metavar="VERSION", help="update files locally without committing or tagging")
    parser.add_argument("--tag", help="validate a release tag against the workspace")
    parser.add_argument("--after", help="require a higher version than this release tag")
    args = parser.parse_args()
    if args.set:
        bump(ROOT, args.set)
    version = current(ROOT)
    if args.tag and args.tag != "v" + version:
        parser.error(f"Expected tag v{version} for this commit")
    if args.after and parts(version) <= parts(args.after.removeprefix("v")):
        parser.error(f"The version must be newer than {args.after}")
    print(version)
