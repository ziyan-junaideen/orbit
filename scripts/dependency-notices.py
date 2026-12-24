#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Collect licence files for the Linux Cargo graph and Vite's bundled modules."""
import json
from pathlib import Path
import subprocess

root = Path(__file__).resolve().parents[1]
metadata = json.loads(subprocess.check_output([
    "cargo", "metadata", "--locked", "--format-version", "1",
    "--manifest-path", str(root / "src-tauri/Cargo.toml"),
    "--filter-platform", "x86_64-unknown-linux-gnu",
]))
crates = [p for p in metadata["packages"] if p["source"]]
paths = {p["name"]: Path(p["manifest_path"]).parent for p in crates}
# Some workspace members omit licence files shared at the repository root.
shared = {
    "alloc-stdlib": paths["alloc-no-stdlib"] / "LICENSE",
    "dlopen2": root / "packaging/licenses/dlopen2-MIT.txt",
    "dlopen2_derive": root / "packaging/licenses/dlopen2-MIT.txt",
    "libappindicator-sys": paths["libappindicator"] / "LICENSE-APACHE",
    "opencv-binding-generator": paths["opencv"] / "LICENSE",
    "selectors": root / "LICENSE",
    "tauri-plugin": paths["tauri"] / "LICENSE-APACHE-2.0",
}
texts = {}
entries = []


def record(name, version, license_id, directory, url, extra=None):
    files = sorted(f for f in directory.iterdir() if f.is_file() and
                   f.name.upper().startswith(("LICENSE", "LICENCE", "NOTICE", "COPYING", "COPYRIGHT")))
    if extra:
        files.append(extra)
    if any(f.suffix == ".spdx" for f in files):
        files.append(paths["tauri"] / "LICENSE-APACHE-2.0")
    if not license_id or not files:
        raise SystemExit(f"Review missing licence for {name} {version}")
    refs = []
    for file in files:
        text = file.read_text(encoding="utf-8").strip()
        if not text:
            raise SystemExit(f"Empty notice: {file}")
        refs.append(str(texts.setdefault(text, len(texts) + 1)))
    entries.append(f"{name} {version} ({license_id}) [{', '.join(refs)}]\n  {url}")


for p in crates:
    name, version = p["name"], p["version"]
    record(name, version, p["license"], Path(p["manifest_path"]).parent,
           f"https://crates.io/api/v1/crates/{name}/{version}/download", shared.get(name))

frontend = json.loads((root / "build/frontend-licenses.json").read_text())
for p in frontend:
    name, version = p["name"], p["version"]
    record(name, version, p["identifier"], root / "node_modules" / name,
           f"https://www.npmjs.com/package/{name}/v/{version}")

with (root / "build/DEPENDENCIES.txt").open("w", encoding="utf-8") as out:
    print("Dependency sources and licence text references\n", file=out)
    print("\n".join(sorted(entries)), file=out)
    for text, index in texts.items():
        print(f"\n[{index}]\n{text}", file=out)
print(f"Collected notices for {len(crates)} Rust packages and {len(frontend)} frontend packages")
