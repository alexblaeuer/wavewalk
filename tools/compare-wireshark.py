#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Compares the decoder with Wireshark (tshark).

    tools/compare-wireshark.py crates/wavewalk-ie/samples/beacons.txt

For real networks, which must not be committed:

    cargo run -p wavewalk-source --example scan -- --samples | tools/compare-wireshark.py -

Prints only the numbers of the networks and the fields that differ.
"""

import re
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

# Wireshark also uses these names for another field of the HT operation
# element, which follows. Only the first value is compared.
USED_TWICE = "wlan.ht.mcsset.rxbitmask."

# Wireshark leaves out those of these flags that have no meaning on the band.
HIDDEN_IF_UNUSED = "wlan.ext_tag.he_phy_cap.chan_width_set."

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "crates/wavewalk-ie/examples/wireshark_fields.rs"


def ours(text):
    out = subprocess.run(
        ["cargo", "run", "-q", "-p", "wavewalk-ie", "--example", "wireshark_fields"],
        input=text, capture_output=True, text=True, check=True, cwd=ROOT,
    ).stdout
    networks = []
    for line in out.splitlines():
        if line.startswith("= "):
            networks.append({"name": line[2:], "fields": {}})
        elif "\t" in line:
            key, value = line.split("\t", 1)
            networks[-1]["fields"][key] = value.split("|")
        else:
            key, value = line.split(" ", 1) if " " in line else (line, "")
            networks[-1][key] = value
    return networks


def write_capture(path, networks):
    with open(path, "wb") as f:
        # Link type 127: radiotap. Wireshark needs the frequency for Wi-Fi 7.
        f.write(struct.pack("<IHHiIII", 0xA1B2C3D4, 2, 4, 0, 0, 65535, 127))
        for n in networks:
            address = bytes([2, 0, 0, 0, 0, 1])
            frequency = int(n["frequency"])
            flags = 0x80 if frequency < 3000 else 0x100
            radiotap = struct.pack("<BBHIHH", 0, 0, 12, 1 << 3, frequency, flags)
            frame = radiotap + b"\x80\0\0\0" + b"\xff" * 6 + address * 2 + b"\0\0"
            frame += bytes(8) + struct.pack("<HH", 100, int(n["capability"]))
            frame += bytes.fromhex(n["elements"])
            f.write(struct.pack("<IIII", 0, 0, len(frame), len(frame)) + frame)


def wireshark(path, names):
    command = ["tshark", "-n", "-r", path, "-T", "fields", "-E", "separator=/t", "-E", "aggregator=|"]
    for name in names:
        command += ["-e", name]
    out = subprocess.run(command, capture_output=True, text=True, check=True).stdout
    rows = [line.split("\t") for line in out.splitlines()]
    return [{n: v.split("|") for n, v in zip(names, row) if v} for row in rows]


def normal(value):
    value = {"True": "1", "False": "0"}.get(value, value)
    if re.fullmatch("([0-9a-f]{2}:){5}[0-9a-f]{2}", value):
        return value.replace(":", "")
    # Names and addresses can look like numbers, so do not convert those.
    if len(value) < 12 and re.fullmatch("0x[0-9a-fA-F]+|[0-9]+", value):
        return int(value, 0)
    return value


def main():
    text = sys.stdin.read() if sys.argv[1:] == ["-"] else Path(sys.argv[1]).read_text()
    networks = ours(text)
    # Every field that the example can print, also those that it did not.
    names = sorted({k for n in networks for k in n["fields"]}
                   | set(re.findall(r'"((?:wlan|wps)\.[a-z0-9_.]+)"', SOURCE.read_text())))
    known = subprocess.run(["tshark", "-G", "fields"], capture_output=True, text=True, check=True).stdout
    known = {line.split("\t")[2] for line in known.splitlines() if line.startswith("F\t")}
    # The example also holds prefixes, which are the names of groups.
    names = [n for n in names if n in known and not any(m.startswith(n + ".") for m in names)]

    with tempfile.NamedTemporaryFile(suffix=".pcap") as f:
        write_capture(f.name, networks)
        theirs = wireshark(f.name, names)
    if len(theirs) != len(networks):
        sys.exit("tshark read a different number of frames")

    compared = different = 0
    for n, other in zip(networks, theirs):
        for name in names:
            a = [normal(v) for v in n["fields"].get(name, [])]
            b = [normal(v) for v in other.get(name, [])]
            if name.startswith(USED_TWICE):
                b = b[:1]
            if name.startswith(HIDDEN_IF_UNUSED) and not b and not any(a):
                a = []
            if not a and not b:
                continue
            compared += 1
            if a != b:
                different += 1
                shown = "values differ" if name == "wlan.ssid" else f"ours {a}, Wireshark {b}"
                print(f"network {n['name'].split()[0]}: {name}: {shown}")
    print(f"{len(networks)} networks, {compared} fields compared, {different} differ")
    sys.exit(different > 0)


if __name__ == "__main__":
    main()
