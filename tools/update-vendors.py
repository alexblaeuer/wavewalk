#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Refreshes the vendor list from the public IEEE registry.

    tools/update-vendors.py

Writes one line per address block: its hex digits, a tab, and the name.
Needs curl. The app itself never does this.
"""

import csv
import io
import subprocess
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "crates/wavewalk-core/data/vendors.tsv"
BASE = "https://standards-oui.ieee.org/"
# Digits per block, and the fewest entries that are believable.
LISTS = {"oui/oui.csv": (6, 30000), "oui28/mam.csv": (7, 4000), "oui36/oui36.csv": (9, 4000)}
# The first is a block that is split up in the other lists.
NO_VENDOR = {"IEEE Registration Authority", "Private", ""}


def main():
    vendors = {}
    for path, (digits, fewest) in LISTS.items():
        data = subprocess.run(["curl", "-sSf", "--max-time", "120", BASE + path],
                              capture_output=True, check=True).stdout.decode("utf-8")
        rows = list(csv.DictReader(io.StringIO(data)))
        if len(rows) < fewest:
            raise SystemExit(f"{path}: only {len(rows)} entries, not updating")
        for row in rows:
            block = row["Assignment"].strip().upper()
            name = " ".join(row["Organization Name"].split())
            if len(block) != digits or not all(c in "0123456789ABCDEF" for c in block):
                raise SystemExit(f"{path}: unexpected block {block!r}")
            if name not in NO_VENDOR:
                vendors.setdefault(block, name)
    OUT.write_text("".join(f"{b}\t{n}\n" for b, n in sorted(vendors.items())), encoding="utf-8")
    print(f"{len(vendors)} vendors written to {OUT}")


if __name__ == "__main__":
    main()
