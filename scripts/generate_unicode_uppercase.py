#!/usr/bin/env python3
"""Generate the guest uppercase map from Unicode 17.0.0 UCD inputs.

The output is a sorted sequence of fixed-width little-endian records:
  uint32 source, uint32 output_scalar_count, uint32 output[3]
Unconditional SpecialCasing mappings override UnicodeData simple mappings.
"""

import argparse
import struct
from pathlib import Path


VERSION = "17.0.0"
RECORD = struct.Struct("<IIIII")


def parse_unicode_data(path: Path) -> dict[int, tuple[int, ...]]:
    result: dict[int, tuple[int, ...]] = {}
    for row in path.read_text(encoding="utf-8").splitlines():
        fields = row.split(";")
        if len(fields) < 13 or not fields[12]:
            continue
        source = int(fields[0], 16)
        result[source] = (int(fields[12], 16),)
    return result


def parse_special_casing(path: Path, result: dict[int, tuple[int, ...]]) -> None:
    for row in path.read_text(encoding="utf-8").splitlines():
        row = row.split("#", 1)[0].strip()
        if not row:
            continue
        fields = [field.strip() for field in row.split(";")]
        if len(fields) < 5 or fields[4]:
            continue
        source = int(fields[0], 16)
        output = tuple(int(scalar, 16) for scalar in fields[3].split())
        if not output or len(output) > 3:
            raise ValueError(f"unsupported uppercase expansion at U+{source:04X}")
        result[source] = output


def generate(unicode_data: Path, special_casing: Path, output: Path) -> tuple[int, int]:
    mappings = parse_unicode_data(unicode_data)
    parse_special_casing(special_casing, mappings)
    records = []
    maximum = 0
    for source, values in sorted(mappings.items()):
        if values == (source,):
            continue
        if len(values) > 3:
            raise ValueError(f"unsupported uppercase expansion at U+{source:04X}")
        maximum = max(maximum, len(values))
        padded = values + (0,) * (3 - len(values))
        records.append(RECORD.pack(source, len(values), *padded))
    output.write_bytes(b"".join(records))
    return len(records), maximum


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("unicode_data", type=Path)
    parser.add_argument("special_casing", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    count, maximum = generate(args.unicode_data, args.special_casing, args.output)
    print(f"Unicode {VERSION}: {count} mappings, max expansion {maximum}, {args.output.stat().st_size} bytes")


if __name__ == "__main__":
    main()
