#!/usr/bin/env python3
"""Count generic JS binding/GC operations in one Navier frame (not a score)."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "vendor/javascript-zoo/bench/navier-stokes.js"
SHA256 = "f6788c96f00aa61f9dbdca113e1e57b08572a643b281d3a7b940f8f974179d47"
METRICS = ["gc_allocations", "number_boxes", "scopes", "variable_reads",
           "variable_writes", "map_lookups", "map_key_comparisons", "primitive_hint_boxes",
           "string_boxes", "static_string_boxes", "i32_arrays", "primitive_conversions",
           "constant_number_boxes", "number_constructor_calls", "increment_calls",
           "decrement_calls", "to_number_calls", "computed_reads", "computed_writes",
           "numeric_index_reads", "numeric_index_writes", "property_map_lookups",
           "property_key_comparisons", "dynamic_name_lookups"]
ENTRIES = {"get_variable": "variable_reads", "assign_variable": "variable_writes",
           "variablemap_get": "map_lookups", "ToPrimitive": "primitive_conversions",
           "new_number": "number_constructor_calls", "increment_number": "increment_calls",
           "decrement_number": "decrement_calls", "ToNumber": "to_number_calls",
           "get_property_or_array_value": "computed_reads",
           "set_property_or_array_value": "computed_writes",
           "fs_get_numeric_index": "numeric_index_reads",
           "fs_set_numeric_index": "numeric_index_writes",
           "propertymap_get": "property_map_lookups",
           "get_data_offset_str": "dynamic_name_lookups"}


def increment(name):
    return [f"global.get $probe_{name}", "i64.const 1", "i64.add",
            f"global.set $probe_{name}"]


def instrument(source, entry_name="runNavierStokes-1"):
    starts = list(re.finditer(r"^[ \t]*\(func \$([^\s()]+)", source, re.M))
    number_sites = {}
    for i, start in enumerate(starts):
        end = starts[i + 1].start() if i + 1 < len(starts) else len(source)
        if re.search(r"^\s*struct\.new \$Number\s*$", source[start.start():end], re.M):
            number_sites[start[1]] = f"number_site_{len(number_sites)}"
    metrics = METRICS + list(number_sites.values())
    parts = [source[:starts[0].start()]]
    found_entry = False
    for i, start in enumerate(starts):
        name = start[1]
        end = starts[i + 1].start() if i + 1 < len(starts) else len(source)
        lines = source[start.start():end].splitlines()
        body = next(j for j, line in enumerate(lines)
                    if line.strip() and not line.strip().startswith("("))
        output = lines[:body]
        entry = name == entry_name
        if entry:
            found_entry = True
            # This specific entry has one final return. Do not silently miss
            # early returns if the compiler or source changes.
            assert sum(line.strip() == "return" for line in lines) == 1
            for metric in metrics:
                output.extend(["i64.const 0", f"global.set $probe_{metric}"])
        if name in ENTRIES:
            output.extend(increment(ENTRIES[name]))
        for j, line in enumerate(lines[body:], body):
            text = line.strip()
            if text.startswith(("struct.new ", "struct.new_default ", "array.new ",
                                "array.new_default ", "array.new_fixed ",
                                "array.new_data ", "array.new_elem ")):
                output.extend(increment("gc_allocations"))
            if text == "struct.new $Number":
                output.extend(increment("number_boxes"))
                output.extend(increment(number_sites[name]))
            if text == "struct.new $Scope":
                output.extend(increment("scopes"))
            if text == "struct.new $String":
                output.extend(increment("string_boxes"))
            if text == "struct.new $StaticString":
                output.extend(increment("static_string_boxes"))
            if re.match(r"array\.new(?:_fixed|_default|_data|_elem)? \$I32Array(?:\s|$)", text):
                output.extend(increment("i32_arrays"))
            if name == "variablemap_get" and text == "struct.get $VariableMapEntry $key":
                output.extend(increment("map_key_comparisons"))
            if name == "propertymap_get" and text in ("struct.get $PropertyMapEntry $key", "struct.get $Property $key"):
                output.extend(increment("property_key_comparisons"))
            if name == "ToPrimitive" and text == "call $new_static_string":
                output.extend(increment("primitive_hint_boxes"))
            if text in ("call $new_number", "struct.new $Number") and lines[j - 1].strip().startswith("f64.const "):
                output.extend(increment("constant_number_boxes"))
            if entry and text == "return":
                output.append("call $probe_report")
            output.append(line)
        parts.append("\n".join(output) + "\n")
    assert found_entry, f"Missing entry function {entry_name}"
    result = "".join(parts)
    globals_ = "\n".join(f"(global $probe_{m} (mut i64) (i64.const 0))" for m in metrics) + "\n"
    position = result.index("  (global ")
    result = result[:position] + globals_ + result[position:]
    report = ["(func $probe_report"]
    report.extend(f"(local $snapshot_{m} i64)" for m in metrics)
    # Snapshot all counts before reporting allocates boxed numbers and strings.
    for metric in metrics:
        report.extend([f"global.get $probe_{metric}", f"local.set $snapshot_{metric}"])
    for metric in metrics:
        report.extend([f"local.get $snapshot_{metric}", "f64.convert_i64_u",
                       "call $new_number", "call $create_arguments_1", "call $log"])
    report.append(")")
    position = result.rindex(")")
    return result[:position] + "\n".join(report) + "\n" + result[position:], metrics, number_sites


def run(command, output, stem):
    result = subprocess.run(command, capture_output=True, text=True, timeout=300)
    (output / f"{stem}.stdout").write_text(result.stdout)
    (output / f"{stem}.stderr").write_text(result.stderr)
    if result.returncode or result.stderr:
        raise RuntimeError(f"{stem} failed; inspect {output / (stem + '.stderr')}")
    return result.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runner", type=Path, default=ROOT / "target/release/js")
    parser.add_argument("--output", type=Path, default=ROOT / "target/zoo-navier-bindings-probe")
    parser.add_argument("--no-bindings", action="store_true")
    parser.add_argument("--module", type=Path,
                        help="reuse a saved program.wasm with matching input.js and program.wat")
    args = parser.parse_args()
    source = SOURCE.read_bytes()
    assert hashlib.sha256(source).hexdigest() == SHA256, "Pinned source changed"
    source = source.decode()
    marker = "BenchmarkSuite.RunSuites({ NotifyResult: PrintResult,"
    assert source.count(marker) == 1
    # Preserve every solver/harness definition. Replace only the automatic
    # timing invocation with original setup and one original frame.
    driver = source[:source.index(marker)] + (
        'setupNavierStokes();\nrunNavierStokes();\nprint("frame: " + nsFrameCounter);\n')
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    input_path = output / "one-frame.js"
    input_path.write_text(driver)
    runner = args.runner.resolve()
    command = [str(runner)] + (["--no-bindings"] if args.no_bindings else [])
    command += [str(input_path), str(output / "plain")]
    if args.module:
        module = args.module.resolve()
        assert module.with_name("input.js").read_text() == driver, "Module uses a different driver"
        (output / "plain").mkdir(exist_ok=True)
        for source_path, name in [(module, "program.wasm"), (module.with_suffix(".wat"), "program.wat"),
                                  (module.with_name("input.js"), "input.js")]:
            destination = output / "plain" / name
            if source_path != destination:
                shutil.copy2(source_path, destination)
        command = [str(runner), "--run-wasm", str(output / "plain/program.wasm")]
    assert run(command, output, "plain") == "frame: 1\n"
    wat = (output / "plain/program.wat").read_text()
    counted = output / "counted.wat"
    instrumented, metrics, number_sites = instrument(wat)
    counted.write_text(instrumented)
    lines = run([str(runner), "--run-wasm", str(counted)], output, "counted").splitlines()
    assert len(lines) == len(metrics) + 1 and lines[-1] == "frame: 1", lines
    counts = dict(zip(metrics, map(int, lines[:-1])))
    sites = {name: counts[metric] for name, metric in number_sites.items() if counts[metric]}
    assert sum(sites.values()) == counts["number_boxes"]
    report = {
        "scope": "one original NavierStokes frame after original setup; timing invocation replaced",
        "measurement": "executed allocation instructions and runtime operations, not CPU-time attribution",
        "source_sha256": SHA256,
        "driver_sha256": hashlib.sha256(driver.encode()).hexdigest(),
        "runner_sha256": hashlib.sha256(runner.read_bytes()).hexdigest(),
        "wasm_sha256": hashlib.sha256((output / "plain/program.wasm").read_bytes()).hexdigest(),
        "optimize_bindings": ";; JS binding pass:" in wat,
        "optimize_numbers": ";; JS numeric locals:" in wat,
        "counts": {metric: counts[metric] for metric in METRICS},
        "number_boxes_by_function": dict(sorted(sites.items(), key=lambda item: -item[1])),
    }
    (output / "counts.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report["counts"], indent=2))


if __name__ == "__main__":
    main()
