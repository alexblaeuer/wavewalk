#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Prints the Rust libraries in the program and their license texts.

    tools/third-party.py > third-party.txt

Fails if a library has a license that is not known to fit GPL-3.0-or-later.
Reads only what cargo has already downloaded.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

# https://www.gnu.org/licenses/license-list.html
COMPATIBLE = {
    "0BSD",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSL-1.0",
    "ISC",
    "LLVM-exception",
    "MIT",
    "Unicode-3.0",
    "Unlicense",
    "Zlib",
}
NAMES = ("LICEN", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE")
MIT = """\
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""


def run(*command: str) -> str:
    return subprocess.run(command, check=True, capture_output=True, text=True).stdout


def libraries() -> list[dict]:
    """What the program contains, without tools that only tests need."""
    host = re.search(r"^host: (.+)$", run("rustc", "-vV"), re.MULTILINE)[1]
    data = json.loads(
        run("cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", host)
    )
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    waiting = [i for i in data["workspace_members"] if packages[i]["name"] == "wavewalk"]
    seen = set()
    while waiting:
        current = waiting.pop()
        if current not in seen:
            seen.add(current)
            for dependency in nodes[current]["deps"]:
                if any(kind["kind"] != "dev" for kind in dependency["dep_kinds"]):
                    waiting.append(dependency["pkg"])
    found = (packages[i] for i in seen if packages[i]["source"])
    return sorted(found, key=lambda p: (p["name"], p["version"]))


def texts(package: dict) -> list[str]:
    folder = Path(package["manifest_path"]).parent
    files = sorted(f for f in folder.iterdir() if f.is_file() and f.name.upper().startswith(NAMES))
    found = [f.read_text(encoding="utf-8", errors="replace").strip() for f in files]
    if not found and package["license"] == "MIT":
        # Some leave the text out of the package.
        return [f"Copyright (c) {', '.join(package['authors'])}\n\n{MIT}"]
    if not found:
        sys.exit(f"{package['name']}: no license text")
    return found


def main() -> None:
    users: dict[str, list[str]] = {}
    print("Rust libraries in Wavewalk, and their licenses\n")
    for package in libraries():
        name = f"{package['name']} {package['version']}"
        terms = package["license"] or ""
        parts = set(re.findall(r"[\w.-]+", terms)) - {"OR", "AND", "WITH"}
        if not parts or not parts <= COMPATIBLE:
            sys.exit(f"{name}: check whether its license fits GPL-3.0-or-later: {terms!r}")
        print(f"{name}: {terms}")
        for text in texts(package):
            users.setdefault(text, []).append(name)
    for text, names in users.items():
        print(f"\n{'=' * 78}\n{', '.join(names)}\n{'-' * 78}\n{text}")


if __name__ == "__main__":
    main()
