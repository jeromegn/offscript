#!/usr/bin/env python3
"""Generate compact Unicode 17 Cased and Case_Ignorable range tables."""
import argparse
import struct
from collections import defaultdict
from pathlib import Path

RECORD = struct.Struct("<II")
PROPERTIES = ("Cased", "Case_Ignorable")


def generate(source: Path, outputs: dict[str, Path]) -> None:
    ranges: dict[str, list[tuple[int, int]]] = defaultdict(list)
    for line in source.read_text(encoding="utf-8").splitlines():
        line = line.split("#", 1)[0].strip()
        if not line:
            continue
        field, prop = (part.strip() for part in line.split(";", 1))
        if prop not in PROPERTIES:
            continue
        start, _, end = field.partition("..")
        ranges[prop].append((int(start, 16), int(end or start, 16)))

    for prop in PROPERTIES:
        merged: list[tuple[int, int]] = []
        for start, end in ranges[prop]:
            if merged and start <= merged[-1][1] + 1:
                merged[-1] = (merged[-1][0], max(end, merged[-1][1]))
            else:
                merged.append((start, end))
        outputs[prop].write_bytes(b"".join(RECORD.pack(*item) for item in merged))
        print(f"{prop}: {len(merged)} ranges, {outputs[prop].stat().st_size} bytes")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("derived_core_properties", type=Path)
    parser.add_argument("cased_output", type=Path)
    parser.add_argument("case_ignorable_output", type=Path)
    args = parser.parse_args()
    generate(args.derived_core_properties, {
        "Cased": args.cased_output,
        "Case_Ignorable": args.case_ignorable_output,
    })


if __name__ == "__main__":
    main()
