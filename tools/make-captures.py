#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Writes the sample captures from the invented networks of the decoder.

    tools/make-captures.py
"""

import struct
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BEACONS = ROOT / "crates/wavewalk-ie/samples/beacons.txt"
OUT = ROOT / "crates/wavewalk-source/samples"
START = 1767225600  # 2026-01-01 00:00:00 UTC


def networks():
    result = []
    for line in BEACONS.read_text().splitlines():
        line = line.split("#")[0].strip()
        if line.startswith("= "):
            result.append({"elements": b""})
        elif line.startswith("frequency "):
            result[-1]["frequency"] = int(line.split()[1])
        elif line.startswith("capability "):
            result[-1]["capability"] = int(line.split()[1], 16)
        elif result:
            result[-1]["elements"] += bytes.fromhex(line)
    return result


def frame(index, network, elements=None, control=0x80, to=b"\xff" * 6):
    # 00-00-5E-00-53-xx is reserved for documentation (RFC 9542).
    address = bytes([0, 0, 0x5E, 0, 0x53, index])
    head = bytes([control, 0, 0, 0]) + to + address * 2 + b"\0\0"
    fixed = bytes(8) + struct.pack("<HH", 100, network["capability"])
    return head + fixed + (network["elements"] if elements is None else elements)


def radiotap(frequency, signal, noise=None, flags=0):
    band = 0x80 if frequency < 3000 else 0x100
    present = 1 << 1 | 1 << 3 | 1 << 5 | (1 << 6 if noise is not None else 0)
    body = struct.pack("<BxHHb", flags, frequency, band, signal)
    if noise is not None:
        body += struct.pack("<b", noise)
    return struct.pack("<BBHI", 0, 0, 8 + len(body), present) + body


def checksum(data):
    return struct.pack("<I", zlib.crc32(data))


def radiotap_packets():
    """(time in µs, data, original length)"""
    all_networks = networks()
    # Ten rounds, one second apart.
    for second in range(10):
        for i, n in enumerate(all_networks):
            at = second * 1_000_000 + i * 10_000
            # Every other radio reports noise.
            noise = -95 if i % 2 == 0 else None
            signal = -40 - 3 * i - second % 3
            data = radiotap(n["frequency"], signal, noise) + frame(i, n)
            yield at, data, len(data)
    late = 10_000_000
    hidden = all_networks[1]
    answer = b"\0\x06Secret" + hidden["elements"][8:]
    # A probe response that tells the name of the hidden network.
    data = radiotap(2462, -44) + frame(1, hidden, answer, 0x50, bytes([2, 0, 0, 0, 0, 9]))
    yield late, data, len(data)
    # Encrypted data, which is ignored.
    data = radiotap(2412, -50) + b"\x08\x41" + bytes(22) + b"\xa5" * 60
    yield late + 1000, data, len(data)
    # A checksum at the end, as announced by the flag.
    body = frame(0, all_networks[0])
    data = radiotap(2412, -41, -95, 0x10) + body + checksum(body)
    yield late + 2000, data, len(data)
    # Four damaged packets: wrong checksum, cut off, no room for the fixed
    # part, and an impossible radiotap length.
    data = radiotap(2412, -41, -95, 0x50) + frame(77, all_networks[0]) + b"\0\0\0\0"
    yield late + 3000, data, len(data)
    data = radiotap(2412, -41, -95) + frame(78, all_networks[0])
    yield late + 4000, data[:80], len(data)
    data = radiotap(2412, -41, -95) + frame(79, all_networks[0])[:30]
    yield late + 5000, data, len(data)
    data = b"\0\0\xff\xff" + bytes(20)
    yield late + 6000, data, len(data)


def write_pcap(path):
    with open(path, "wb") as f:
        f.write(struct.pack("<IHHiIII", 0xA1B2C3D4, 2, 4, 0, 0, 65535, 127))
        for at, data, original in radiotap_packets():
            f.write(struct.pack("<IIII", START + at // 1_000_000, at % 1_000_000, len(data), original))
            f.write(data)


def block(kind, body):
    body += b"\0" * (-len(body) % 4)
    size = struct.pack("<I", len(body) + 12)
    return struct.pack("<I", kind) + size + body + size


def write_pcapng(path):
    def interface(link_type):
        # Option 9: time in nanoseconds.
        options = struct.pack("<HHB3x", 9, 1, 9) + bytes(4)
        return block(1, struct.pack("<HHI", link_type, 0, 0) + options)

    def packet(number, at_ns, data):
        head = struct.pack("<IIIII", number, at_ns >> 32, at_ns & 0xFFFFFFFF, len(data), len(data))
        return block(6, head + data)

    with open(path, "wb") as f:
        f.write(block(0x0A0D0D0A, struct.pack("<IHHq", 0x1A2B3C4D, 1, 0, -1)))
        f.write(interface(1) + interface(105))
        # Ethernet, which is ignored.
        f.write(packet(0, START * 10**9, bytes(60)))
        for i, n in enumerate(networks()):
            data = frame(i, n)
            # Some with a checksum that nothing announces.
            if i % 3 == 0:
                data += checksum(data)
            f.write(packet(1, START * 10**9 + i * 1_000_001, data))


OUT.mkdir(exist_ok=True)
write_pcap(OUT / "radiotap.pcap")
write_pcapng(OUT / "plain.pcapng")
