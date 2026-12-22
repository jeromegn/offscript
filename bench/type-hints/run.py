"""Compare the same numeric loop with and without checked type information."""
import json
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

cli = sys.argv[1] if len(sys.argv) > 1 else "offscript"
source = Path(__file__).with_name("sample.ts")
program = source.read_text()
# Strip only the three annotations and the assertion in this specific example.
js = program.replace(": Float64Array", "").replace(": number", "").replace("[i]!", "[i]")
with tempfile.TemporaryDirectory() as tmp:
    plain = Path(tmp) / "sample.js"
    plain.write_text(js)
    cases = [
        ("typescript", [source]),
        ("javascript", [plain]),
        ("typescript_without_hints", ["--no-type-hints", source]),
    ]
    samples = {name: [] for name, _ in cases}
    for _ in range(9):
        for name, args in cases:
            output = subprocess.check_output([cli, "run", "--link", "whole", *args], text=True)
            elapsed, result = output.split()
            if result != "4992240000":
                raise ValueError(f"{name} returned {result}")
            samples[name].append(int(elapsed))
        cases = cases[1:] + cases[:1]
    print(json.dumps({
        "cli": subprocess.check_output([cli, "--version"], text=True).strip(),
        "samples_ms": samples,
        "median_ms": {name: statistics.median(values) for name, values in samples.items()},
    }, indent=2))
