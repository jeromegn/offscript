#!/usr/bin/env python3
"""Focused measurement-integrity checks; no engine builds or network requests."""
import copy
import ast
import importlib.util
import io
from pathlib import Path
import tarfile
import tempfile
from types import SimpleNamespace
import unittest

spec = importlib.util.spec_from_file_location("zoo_compare", Path(__file__).with_name("zoo-compare.py"))
zoo = importlib.util.module_from_spec(spec)
spec.loader.exec_module(zoo)


class ComparisonTests(unittest.TestCase):
    @unittest.skipUnless((zoo.CACHE / "tools.json").exists(), "run zoo-compare.py tools first")
    def test_pinned_upstream_transforms_and_expected_scores(self):
        upstream = zoo.CACHE / "upstream" / ("javascript-zoo-" + zoo.REVISION)
        functions = ast.parse((upstream / "bench/bench.py").read_text()).body
        selected = [f for f in functions if isinstance(f, ast.FunctionDef)
                    and f.name in ("apply_transforms", "extract_scores")]
        import re
        scope = {"re": re, "Prelude": object}
        exec(compile(ast.Module(body=selected, type_ignores=[]), "pinned-zoo-functions", "exec"), scope)
        work = zoo.ROOT / "target/zoo-compare-tests"
        work.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=work) as temporary:
            prepared = zoo.prepare(zoo.CACHE, Path(temporary), zoo.ORDER)
            prelude = (upstream / "harness/prelude-print.js").read_text()
            for name in zoo.ORDER:
                source = zoo.source_path(zoo.CACHE, name).read_text()
                expected = scope["apply_transforms"](source, [], [SimpleNamespace(code=prelude, if_tag=None)])
                self.assertEqual(Path(prepared[name]["path"]).read_text(), expected)
                self.assertEqual(set(scope["extract_scores"](source, name + ".js")),
                                 set(zoo.expected_scores(name)))

    def test_full_octane_scope(self):
        self.assertEqual(len(zoo.SOURCES), 15)
        self.assertEqual(len(set(zoo.SCORES)), 17)
        self.assertIn("MandreelLatency", zoo.SCORES)
        self.assertIn("SplayLatency", zoo.SCORES)
        self.assertEqual(len(zoo.VENDORED), 6)

    def test_numeric_scores_and_harness_failures(self):
        scores, errors = zoo.parse_scores("Richards: 1.234e+3\n", ["Richards"])
        self.assertEqual(scores, {"Richards": 1234})
        self.assertEqual(errors, [])
        for raw in ["NaN", "Infinity", "0", "1e999", "Error: bad checksum", "123 trailing"]:
            scores, errors = zoo.parse_scores("Richards: " + raw + "\n", ["Richards"])
            self.assertEqual(scores, {})
            self.assertTrue(errors)
        self.assertTrue(zoo.parse_scores("Richards: 1\nRichards: 2\n", ["Richards"])[1])
        self.assertTrue(zoo.parse_scores("Splay: 200\n", ["Splay", "SplayLatency"])[1])

    def test_complete_median_and_failure_is_not_silently_omitted(self):
        result = {"engines": ["quickjs-ng"], "repetitions": 3, "runs": []}
        for score in [10, 100, 20]:
            result["runs"].append({"engine": "quickjs-ng", "benchmark": "richards",
                                   "phase": "measurement", "scores": {"Richards": score}, "errors": []})
        self.assertEqual(zoo.medians(result)["quickjs-ng"], {"Richards": 20})
        result["runs"][-1]["errors"] = ["nonzero exit after printing score"]
        self.assertEqual(zoo.medians(result)["quickjs-ng"], {})
        result["runs"][-1]["errors"] = []
        result["runs"][-1]["phase"] = "warm-prime"
        self.assertEqual(zoo.medians(result)["quickjs-ng"], {})

    def test_product_normalization_and_complete_geomeans(self):
        local = {"quickjs-ng": {"Richards": 200, "Crypto": 400},
                 "offscript-default-cold": {"Richards": 100, "Crypto": 1600}}
        published = {"quickjs-ng": {"Richards": 50, "Crypto": 100}}
        estimate = zoo.estimates(local, published, "offscript-default-cold")
        self.assertEqual(estimate, {"Richards": 25, "Crypto": 400})
        self.assertAlmostEqual(zoo.geomean(estimate, ["Richards", "Crypto"]), 100)
        self.assertIsNone(zoo.geomean(estimate, zoo.VENDORED))
        self.assertIsNone(zoo.geomean(estimate, zoo.SCORES))

    def test_published_selection_requires_exact_default_build(self):
        data = []
        for name, ref in zoo.REFERENCES.items():
            entry = {"arch": "amd64", "revision": ref["revision"],
                     "binary_sha256": ref["binary_sha256"], **dict.fromkeys(zoo.SCORES, 100)}
            if ref["variant"]:
                entry["variant"] = ref["variant"]
            wrong = {**entry, "variant": "gcc", **dict.fromkeys(zoo.SCORES, 10)}
            data.append({"id": ref["engine"], "bench": [wrong, entry]})
        self.assertEqual(zoo.published(data)["quickjs-ng"]["Crypto"], 100)
        bad = copy.deepcopy(data)
        bad[0]["bench"][1]["variant"] = None
        with self.assertRaises(ValueError):
            zoo.published(bad)
        bad = copy.deepcopy(data)
        bad[1]["bench"][1]["revision"] = "wrong-hermes-version"
        with self.assertRaises(ValueError):
            zoo.published(bad)

    def test_cache_is_cold_but_fixed_runtime_is_shared(self):
        work = zoo.ROOT / "target/zoo-compare-tests"
        work.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=work) as temporary:
            root = Path(temporary)
            seed = root / "seed/runtimes"
            seed.mkdir(parents=True)
            (seed / "runtime-fixed.cwasm").write_bytes(b"immutable")
            (seed / "unit-script.cwasm").write_bytes(b"script")
            cache = root / "cache"
            zoo.seed_cache(seed.parent, cache)
            self.assertEqual(zoo.cache_inventory(cache), {"runtime_artifacts": 1, "script_artifacts": 0})
            self.assertEqual([p.name for p in (cache / "runtimes").iterdir()], ["runtime-fixed.cwasm"])
            self.assertEqual((cache / "runtimes/runtime-fixed.cwasm").stat().st_ino,
                             (seed / "runtime-fixed.cwasm").stat().st_ino)
            (cache / "runtimes/new-unit-format.lazy").write_bytes(b"script")
            (cache / "unknown-unit-directory").mkdir()
            (cache / "unknown-unit-directory/script").write_bytes(b"script")
            self.assertEqual(zoo.cache_inventory(cache)["script_artifacts"], 2)
            zoo.clear_units(cache)
            self.assertEqual([p.name for p in cache.iterdir()], ["runtimes"])
            self.assertEqual([p.name for p in (cache / "runtimes").iterdir()], ["runtime-fixed.cwasm"])

    def test_archive_rejects_escape(self):
        work = zoo.ROOT / "target/zoo-compare-tests"
        work.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=work) as temporary:
            root = Path(temporary)
            archive = root / "bad.tar"
            with tarfile.open(archive, "w") as tar:
                item = tarfile.TarInfo("../escaped")
                item.size = 1
                tar.addfile(item, io.BytesIO(b"x"))
            with self.assertRaises(tarfile.FilterError):
                zoo.unpack(archive, root / "output")
            self.assertFalse((root / "escaped").exists())


if __name__ == "__main__":
    unittest.main()
