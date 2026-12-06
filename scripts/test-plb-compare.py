#!/usr/bin/env python3
"""Focused harness checks; no engine builds or benchmark downloads required."""
import importlib.util
import json
from pathlib import Path
import tempfile
import sys
sys.dont_write_bytecode = True
from types import SimpleNamespace
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('plb', Path(__file__).with_name('plb-compare.py'))
plb = importlib.util.module_from_spec(spec)
spec.loader.exec_module(plb)


class HarnessTests(unittest.TestCase):
    def setUp(self):
        scratch = plb.ROOT / 'target/plb-tests'
        scratch.mkdir(parents=True, exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(dir=scratch)
        self.addCleanup(self.temporary.cleanup)
        self.cache = Path(self.temporary.name)

    def source(self, problem, filename, content):
        path = plb.upstream(self.cache) / 'bench/algorithm' / problem / filename
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)

    def test_adaptation_changes_only_host_lines_and_records_original_numbers(self):
        self.source('pidigits', '3.js', 'let n = +process.argv[2];\nlet x = 1n << 3n;\nprocess.stdout.write("hi\\n");\n')
        out, edits, error = plb.prepare(self.cache,'pidigits','3.js','4000',self.cache/'adapted')
        self.assertIsNone(error)
        self.assertIn('let n = +"4000";', out.read_text())
        self.assertIn('let x = 1n << 3n;', out.read_text())
        self.assertEqual([e['line'] for e in edits], [1,3])
        self.assertIn('__plbWrite("hi\\n")', out.read_text())

    def test_native_typescript_output_adapter_retains_types(self):
        self.source('pidigits','3.ts','const utf8Encoder = new TextEncoder();\nfunction write(str: string) {\n Deno.stdout.write(utf8Encoder.encode(str));\n}\n')
        out, edits, error = plb.prepare(self.cache,'pidigits','3.ts','4000',self.cache/'adapted')
        self.assertIsNone(error)
        self.assertNotIn('TextEncoder', out.read_text())
        self.assertNotIn('Deno.', out.read_text())
        self.assertIn('function __plbWrite(s: string)', out.read_text())
        self.assertEqual([e['line'] for e in edits], [1,3])

    def test_workers_and_filesystem_are_explicitly_unsupported(self):
        self.source('spectral-norm','6.js',"const w = require('worker_threads');\n")
        self.source('json-serde','1.ts','await Deno.readTextFile("x.json");\n')
        for problem, filename in [('spectral-norm','6.js'),('json-serde','1.ts')]:
            out, _, reason = plb.prepare(self.cache,problem,filename,'1',self.cache/'adapted')
            self.assertIsNone(out)
            self.assertTrue(reason)

    def test_removed_worker_comment_does_not_reject_sequential_source(self):
        self.source('binarytrees','1.js','// Remove worker_threads usage\nconsole.log(process.argv[2]);\n')
        out, _, reason = plb.prepare(self.cache,'binarytrees','1.js','15',self.cache/'adapted')
        self.assertIsNone(reason)
        self.assertIn('console.log("15")',out.read_text())

    def test_normalization_preserves_internal_space_and_wrong_answers(self):
        a,b,c = [self.cache / name for name in ('a','b','c')]
        a.write_bytes(b'1  2\r\n3\n\t')
        b.write_bytes(b'1  2\n3')
        c.write_bytes(b'1 2\n3\n')
        digest = lambda p: plb.normalize(p,p.with_suffix('.norm'))
        self.assertEqual(digest(a),digest(b))
        self.assertNotEqual(digest(a),digest(c))
        c.write_bytes(b'1  2 \n3\n')
        self.assertNotEqual(digest(a),digest(c))

    def test_timed_failure_is_not_a_score(self):
        # Fake helper mirrors spawnrss's discard behavior. The wrapper must
        # recover program output independently of the four metadata integers.
        helper = self.cache / 'spawnrss'
        helper.write_text('#!/bin/sh\n"$@" >/dev/null 2>/dev/null\ns=$?\necho "100 2 3 4"\nexit "$s"\n')
        helper.chmod(0o755)
        m, output = plb.timed(['/bin/sh','-c','echo expected; echo diagnosis >&2; exit 7'],{},
                             self.cache/'timed',2,helper)
        self.assertEqual(m['status'],'failed')
        self.assertIn('diagnosis',m['reason'])
        self.assertEqual(m['rss_kib'],100)  # Diagnostic metrics never become a score.
        self.assertEqual(output.read_text(),'expected\n')

    def test_native_annotation_experiment_preserves_original(self):
        original = 'function main() {\n console.log(Deno.args[0]);\n}\n'
        self.source('binarytrees','1.ts',original)
        out, edits, error = plb.prepare(self.cache,'binarytrees','1.ts','15',self.cache/'adapted',annotate=True)
        self.assertIsNone(error)
        self.assertTrue(out.read_text().startswith('function main(): void {'))
        self.assertEqual([e['line'] for e in edits],[1,2])
        self.assertEqual((plb.upstream(self.cache)/'bench/algorithm/binarytrees/1.ts').read_text(),original)

    def test_timeout_is_reported_separately_without_a_score(self):
        helper = self.cache / 'spawnrss'
        helper.write_text('#!/bin/sh\n"$@"\necho "100 2 3 4"\n')
        helper.chmod(0o755)
        m, _ = plb.timed(['/bin/sh','-c','sleep 30'],{},self.cache/'timeout',.05,helper)
        self.assertEqual(m['status'],'timeout')
        self.assertNotIn('wall_s',m)

    def test_report_rejects_wrong_answers_and_calibrates_matching_files_only(self):
        published = self.cache / 'scripts/plb-published.json'
        published.parent.mkdir()
        published.write_text(json.dumps(dict(rows=[
            dict(problem='x',input='1',runtime='node 24.4.1',file='1.js',wall_ms=2000),
            dict(problem='x',input='1',runtime='deno 2.4.3',file='1.ts',wall_ms=1000),
            dict(problem='x',input='1',runtime='bun 1.2.19',file='1-m.js',wall_ms=500)])))
        median = dict(wall_s=1,rss_kib=10,cpu_s=1,minflt=1)
        result = self.cache / 'results.json'
        result.write_text(json.dumps(dict(offscript=dict(path='offscript',sha256='1234'),cpu=15,repetitions=3,
            rows=[dict(problem='x',input='1',engine=e,file=f,status=s,median={**median,'wall_s':t})
                  for e,f,s,t in [('node','1.js','ok',2),('deno','1.ts','ok',1),
                                   ('bun','1.js','ok',.5),('offscript-js','1.js','wrong-output',.001)]])))
        output = self.cache / 'report.md'
        with patch.object(plb,'ROOT',self.cache):
            plb.report(SimpleNamespace(results=result,output=output))
        text = output.read_text()
        self.assertIn('| node ← deno | 1 | 0.0% | 0.0% |',text)
        self.assertNotIn('| bun ←',text)
        self.assertIn('| offscript-js | 1.js | — |',text)
        self.assertNotIn('| offscript-js | 1.js | 1.00 |',text)


if __name__ == '__main__':
    unittest.main()
