#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Generate the orbit360-bin submission from a checksummed Arch release."""
import argparse
import hashlib
from pathlib import Path
import re
import shlex
import subprocess
import tempfile


def prepare(package, output):
    match = re.fullmatch(
        r"orbit360-([0-9]+\.[0-9]+\.[0-9]+)((?:alpha|beta|rc)\.[0-9]+)?-([1-9][0-9]*)-x86_64\.pkg\.tar\.zst",
        package.name,
    )
    if not match:
        raise SystemExit("Expected an Orbit x86_64 Arch release package")
    base, suffix, release = match.groups("")
    version = base + suffix
    tag = "v" + base + ("-" + suffix if suffix else "")
    with package.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    checksums = package.with_name("SHA256SUMS").read_text().splitlines()
    if f"{digest}  {package.name}" not in checksums:
        raise SystemExit("Package does not match the release SHA256SUMS")
    info = subprocess.check_output(["bsdtar", "-xOf", package, ".PKGINFO"], text=True)
    fields = {}
    for line in info.splitlines():
        key, _, value = line.partition(" = ")
        fields.setdefault(key, []).append(value)
    expected = {"pkgname": "orbit360", "pkgver": f"{version}-{release}",
                "arch": "x86_64", "license": "MPL-2.0"}
    for key, value in expected.items():
        if fields.get(key) != [value]:
            raise SystemExit(f"Unexpected package metadata for {key}")
    template = Path(__file__).resolve().parents[1] / "packaging/aur/PKGBUILD.in"
    recipe = template.read_text()
    for key, value in {"VERSION": version, "RELEASE": release, "TAG": tag,
                       "SHA256": digest, "DEPENDS": shlex.join(fields["depend"])}.items():
        recipe = recipe.replace(f"@{key}@", value)
    with tempfile.TemporaryDirectory() as tmp:
        (Path(tmp) / "PKGBUILD").write_text(recipe)
        metadata = subprocess.check_output(["makepkg", "--printsrcinfo"], cwd=tmp, text=True)
    output.mkdir(parents=True, exist_ok=True)
    (output / "PKGBUILD").write_text(recipe)
    (output / ".SRCINFO").write_text(metadata)
    print(f"Prepared {output} for {tag}. Check the public download before submission.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("--output", type=Path, default=Path("dist/aur/orbit360-bin"))
    args = parser.parse_args()
    prepare(args.package, args.output)
