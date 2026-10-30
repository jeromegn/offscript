#!/usr/bin/env python3
"""Measure ICU4X code and data size for Intl components (docs/intl.md).

Builds bench/intl/probe (and its segmenter and locale manifests) for
wasm32-unknown-unknown once per configuration, splits each module with
tools/wasm-sizes, and writes results/sizes.json plus results/data-*.json (per
marker and per locale data bytes from tools/subset-data). Run from anywhere:

    bench/intl/cargo.sh build --offline --locked --release \
        --manifest-path bench/intl/tools/Cargo.toml --target-dir target/intl-tools
    python3 -I bench/intl/measure.py [--only NAME ...] [--no-subsets] [--reports-only]
"""

import argparse
import glob
import json
import os
import shutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TOP = os.path.abspath(os.path.join(HERE, "..", ".."))
TARGET = os.path.join(TOP, "target")
WORK = os.path.join(TARGET, "intl-measure")
TOOLS = os.path.join(TARGET, "intl-tools", "release")
CARGO = os.path.join(HERE, "cargo.sh")
RESULTS = os.path.join(HERE, "results")


def registry():
    home = os.environ.get("CARGO_HOME", os.path.expanduser("~/.cargo"))
    found = sorted(glob.glob(os.path.join(home, "registry", "src", "index.crates.io-*")))
    if not found:
        sys.exit("no crates.io registry sources under " + home)
    return found[0]


FAMILIES = {
    "2.3": {
        "manifest": "probe",
        "data": [
            "icu_decimal_data-2.3.0", "icu_plurals_data-2.3.0", "icu_datetime_data-2.3.0",
            "icu_calendar_data-2.3.0", "icu_time_data-2.3.0", "icu_locale_fallback_data-2.3.0",
            "icu_normalizer_data-2.3.0", "icu_properties_data-2.3.0",
        ],
    },
    "2.4": {
        "manifest": "probe-segmenter",
        "data": ["icu_segmenter_data-2.4.0", "icu_locale_fallback_data-2.4.0"],
    },
    "2.2": {"manifest": "probe-locale", "data": ["icu_locale_data-2.2.0"]},
}

# (name, family, features, modes, subsets)
CONFIGS = [
    ("base", "2.3", [], ["buffer"], False),
    ("decimal", "2.3", ["decimal"], ["buffer", "baked"], True),
    ("plurals", "2.3", ["plurals"], ["buffer", "baked"], True),
    ("datetime_gregorian", "2.3", ["datetime_gregorian"], ["buffer", "baked"], True),
    ("datetime", "2.3", ["datetime"], ["buffer", "baked"], True),
    ("datetime_zoned", "2.3", ["datetime_zoned"], ["buffer", "baked"], True),
    ("calendar", "2.3", ["calendar"], ["buffer", "baked"], False),
    ("time", "2.3", ["time"], ["buffer", "baked"], False),
    ("decimal+plurals", "2.3", ["decimal", "plurals"], ["buffer"], False),
    ("all_2_3", "2.3", ["decimal", "plurals", "datetime", "datetime_zoned", "calendar", "time"], ["buffer", "baked"], False),
    # DateTimeFormatter's `_unstable` constructors over as_deserializing(),
    # without the legacy time zone data compatibility layer.
    ("datetime_unstable", "2.3", ["datetime", "unstable_ctors"], ["buffer"], False),
    ("datetime_zoned_unstable", "2.3", ["datetime_zoned", "unstable_ctors"], ["buffer"], False),
    ("all_2_3_unstable", "2.3", ["decimal", "plurals", "datetime", "datetime_zoned", "calendar", "time", "unstable_ctors"], ["buffer"], False),
    ("normalizer", "2.3", ["normalizer"], ["buffer"], False),
    ("decimal+normalizer", "2.3", ["decimal", "normalizer"], ["buffer"], False),
    ("all_2_3+normalizer", "2.3", ["decimal", "plurals", "datetime", "datetime_zoned", "calendar", "time", "normalizer"], ["buffer"], False),
    ("segmenter_grapheme", "2.4", ["segmenter_grapheme"], ["buffer", "baked"], False),
    ("segmenter_sentence", "2.4", ["segmenter_sentence"], ["buffer", "baked"], False),
    ("segmenter_word", "2.4", ["segmenter_word"], ["buffer", "baked"], True),
    ("segmenter_word_auto", "2.4", ["segmenter_word_auto"], ["buffer", "baked"], True),
    ("segmenter_all", "2.4", ["segmenter_grapheme", "segmenter_word", "segmenter_sentence"], ["buffer", "baked"], False),
    ("locale", "2.2", ["locale"], ["buffer", "baked"], False),
]

SUBSETS = {
    "und": "und",
    "en": "und,en",
    "en+ja": "und,en,ja",
    "en+ja+pl": "und,en,ja,pl",
    "en+ar": "und,en,ar",
    "en+ru": "und,en,ru",
}

# A set a CLI might carry beside the root locale: about 40 widely used UI
# languages, with common regional variants (47 tags with und).
REASONABLE = (
    "und,en,en-001,en-GB,en-AU,en-CA,en-IN,es,es-419,es-MX,fr,fr-CA,de,it,pt,pt-PT,nl,sv,da,nb,fi,"
    "pl,cs,sk,hu,ro,ru,uk,bg,hr,sr,el,tr,he,ar,fa,hi,bn,th,vi,id,ms,ja,ko,zh,zh-Hant,zh-Hant-HK"
)


def run(command, env=None):
    result = subprocess.run(command, env=env, capture_output=True, text=True)
    if result.returncode != 0:
        sys.stderr.write(result.stdout + result.stderr)
        raise SystemExit("failed: " + " ".join(command))
    return result.stdout


def data_dirs(reg, family):
    return [os.path.join(reg, name, "data") for name in FAMILIES[family]["data"]]


def subset_dir(reg, family, label, locales):
    out = os.path.join(WORK, "data", f"{family}-{label}")
    report = out + ".json"
    if os.path.exists(out):
        shutil.rmtree(out)
    run([os.path.join(TOOLS, "subset-data"), "--out", out, "--locales", locales, "--report", report]
        + data_dirs(reg, family))
    return out


def build(family, features, mode, data_dir=None):
    manifest = os.path.join(HERE, FAMILIES[family]["manifest"], "Cargo.toml")
    target_dir = os.path.join(TARGET, "intl-bench-" + family)
    env = dict(os.environ)
    env.pop("ICU4X_DATA_DIR", None)
    if data_dir:
        env["ICU4X_DATA_DIR"] = data_dir
    run([CARGO, "build", "--offline", "--locked", "--release", "--target", "wasm32-unknown-unknown",
         "--manifest-path", manifest, "--target-dir", target_dir,
         "--features", ",".join([mode] + features)], env=env)
    return os.path.join(target_dir, "wasm32-unknown-unknown", "release", "ferroscript_intl_probe.wasm")


def sizes_of(path):
    return json.loads(run([os.path.join(TOOLS, "wasm-sizes"), path]))


def sizes(wasm, name):
    keep = os.path.join(WORK, "wasm", name + ".wasm")
    os.makedirs(os.path.dirname(keep), exist_ok=True)
    shutil.copyfile(wasm, keep)
    return sizes_of(keep)


def summary(report):
    return {
        "bytes": report["without_custom_bytes"],
        "code": report["code_bytes"],
        "data": report["data_bytes"],
        "serde": report["serde_bytes"],
        "functions": report["functions"],
        "imports": report["imports"],
        "crates": report["crates"][:25],
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--only", nargs="*", help="configuration names to measure")
    parser.add_argument("--no-subsets", action="store_true")
    parser.add_argument("--resummarize", action="store_true",
                        help="re-split the modules kept under target/intl-measure/wasm")
    parser.add_argument("--reports-only", action="store_true",
                        help="only write results/data-*.json and the per-identifier key sizes")
    args = parser.parse_args()
    reg = registry()
    os.makedirs(RESULTS, exist_ok=True)
    out_path = os.path.join(RESULTS, "sizes.json")
    results = json.load(open(out_path)) if os.path.exists(out_path) else {}
    if args.resummarize:
        for name, entry in results.items():
            for mode in ("buffer", "baked"):
                if mode in entry:
                    entry[mode] = summary(sizes_of(os.path.join(WORK, "wasm", f"{name}.{mode}.wasm")))
            for subset in entry.get("subsets", {}):
                path = os.path.join(WORK, "wasm", f"{name}.baked-{subset}.wasm")
                entry["subsets"][subset] = summary(sizes_of(path))
        with open(out_path, "w") as f:
            json.dump(results, f, indent=1, sort_keys=True)
        return

    # Per-marker, per-locale data bytes: every locale, and the reasonable set.
    for family in FAMILIES:
        for label, locales in (("all", "all"), ("reasonable", REASONABLE)):
            subset_dir(reg, family, label, locales)
            with open(os.path.join(WORK, "data", f"{family}-{label}.json")) as f:
                report = json.load(f)
            for marker in report:
                marker.pop("keys", None)
            with open(os.path.join(RESULTS, f"data-{family}-{label}.json"), "w") as f:
                json.dump(report, f, separators=(",", ":"))
    # Every identifier's value bytes, for the request log (host/src/bin/request-log.rs).
    run([os.path.join(TOOLS, "subset-data"), "--out", os.path.join(WORK, "data", "keys-2.3"),
         "--locales", "all", "--keys", os.path.join(WORK, "keys-2.3.json")] + data_dirs(reg, "2.3"))
    if args.reports_only:
        return

    subsets = {}
    if not args.no_subsets:
        for family in ("2.3", "2.4"):
            for label, locales in SUBSETS.items():
                subsets[(family, label)] = subset_dir(reg, family, label, locales)
        for family in ("2.3", "2.4"):
            subsets[(family, "reasonable")] = os.path.join(WORK, "data", f"{family}-reasonable")

    for name, family, features, modes, with_subsets in CONFIGS:
        if args.only and name not in args.only:
            continue
        entry = results.setdefault(name, {"family": family, "features": features})
        for mode in modes:
            label = f"{name}.{mode}"
            print("measuring", label, file=sys.stderr, flush=True)
            entry[mode] = summary(sizes(build(family, features, mode), label))
        if with_subsets and not args.no_subsets:
            entry["subsets"] = {}
            for subset in list(SUBSETS) + ["reasonable"]:
                label = f"{name}.baked-{subset}"
                print("measuring", label, file=sys.stderr, flush=True)
                report = sizes(build(family, features, "baked", subsets[(family, subset)]), label)
                entry["subsets"][subset] = summary(report)
        with open(out_path, "w") as f:
            json.dump(results, f, indent=1, sort_keys=True)
    print(out_path)


if __name__ == "__main__":
    main()
