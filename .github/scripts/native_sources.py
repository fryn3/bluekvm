"""Pack the pinned, unmodified native sources alongside the release APK."""

import hashlib
import re
import tarfile
from pathlib import Path, PurePosixPath


def bundle(app: Path, output: Path) -> None:
    build = (app / "build.gradle.kts").read_text(encoding="utf-8")
    expected = set(re.findall(r'"([0-9a-f]{64})"', build))
    archives = sorted((app / ".deps").glob("*.tar.*"))
    if not archives or len(archives) != len(expected):
        raise ValueError("Run the release build from a clean checkout first")

    with tarfile.open(output, "w:gz") as dest:
        for archive in archives:
            digest = hashlib.sha256(archive.read_bytes()).hexdigest()
            if digest not in expected:
                raise ValueError(f"Unexpected archive or digest for {archive.name}")
            expected.remove(digest)
            with tarfile.open(archive) as source:
                for member in source:
                    path = PurePosixPath(member.name)
                    if path.is_absolute() or ".." in path.parts or not (member.isfile() or member.isdir()):
                        raise ValueError(f"Unsafe archive member in {archive.name}")
                    member.uid = member.gid = 0
                    member.uname = member.gname = "root"
                    member.pax_headers = {}
                    dest.addfile(member, source.extractfile(member) if member.isfile() else None)


if __name__ == "__main__":
    # The Android job runs in android/ and uses a fresh Gradle dependency cache.
    bundle(Path("app"), Path("release-inputs/native-sources.tar.gz"))
