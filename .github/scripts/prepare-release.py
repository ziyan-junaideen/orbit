# SPDX-License-Identifier: MPL-2.0
"""Prepare makepkg inputs from the checked-out commit without changing the local recipe."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tomllib


def read(path):
    return subprocess.check_output(["git", "show", f"HEAD:{path}"]).decode()


def prepare(output, tag):
    npm_lock = json.loads(read("package-lock.json"))
    cargo_lock = tomllib.loads(read("src-tauri/Cargo.lock"))
    version = json.loads(read("package.json"))["version"]
    versions = {
        "package-lock.json": npm_lock["version"],
        "package-lock.json root": npm_lock["packages"][""]["version"],
        "tauri.conf.json": json.loads(read("src-tauri/tauri.conf.json"))["version"],
        "Cargo.toml": tomllib.loads(read("src-tauri/Cargo.toml"))["package"]["version"],
        "Cargo.lock": next(p["version"] for p in cargo_lock["package"] if p["name"] == "orbit"),
    }
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta|rc)\.[0-9]+)?", version):
        raise SystemExit(f"Unsupported version: {version}")
    for path, actual in versions.items():
        if actual != version:
            raise SystemExit(f"{path} has {actual}, expected {version}")
    if tag is not None:
        if tag != f"v{version}":
            raise SystemExit(f"Expected tag v{version}, got {tag}")
        if read_revision(f"refs/tags/{tag}") != read_revision("HEAD"):
            raise SystemExit("Release tag does not point to the checkout")

    # Arch does not allow hyphens in pkgver.
    pkgver = version.replace("-", "")
    revision = read_revision("HEAD")
    output.mkdir(parents=True)
    archive = output / f"orbit-{pkgver}.tar"
    subprocess.run(["git", "archive", f"--prefix=orbit-{pkgver}/",
                    f"--output={archive}", revision], check=True)
    with archive.open("rb") as source:
        digest = hashlib.file_digest(source, "sha256").hexdigest()
    recipe = read("packaging/arch/PKGBUILD")
    for key, value in (("pkgver", pkgver), ("_commit", revision), ("sha256sums", f"('{digest}')")):
        recipe, count = re.subn(rf"^{key}=.*$", f"{key}={value}", recipe, flags=re.M)
        if count != 1:
            raise SystemExit(f"Expected one {key} assignment in PKGBUILD")
    (output / "PKGBUILD").write_text(recipe)
    print(f"Orbit {version} from {revision}, source SHA-256 {digest}")


def read_revision(ref):
    return subprocess.check_output(["git", "rev-parse", "--verify", ref + "^{commit}"], text=True).strip()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--tag")
    args = parser.parse_args()
    prepare(args.output, args.tag)
