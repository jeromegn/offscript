#!/usr/bin/env python3
"""Regression tests for conformance accounting, not a language implementation test."""
import importlib.util
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('runner', Path(__file__).with_name('test262.py'))
r = importlib.util.module_from_spec(spec)
spec.loader.exec_module(r)


def process(phase='compile', code=0, stdout='', stderr='', timeout=False):
    return {'phase': phase, 'exit_code': code, 'stdout': stdout, 'stderr': stderr,
            'stdout_bytes': len(stdout), 'stderr_bytes': len(stderr), 'timeout': timeout}


def entry(**values):
    return dict({'flags': [], 'negative': None, 'includes': []}, **values)


class RunnerTests(unittest.TestCase):
    def test_structured_negatives_require_phase_and_intrinsic_identity(self):
        e = entry(negative={'phase': 'runtime', 'type': 'TypeError'})
        def result(phase='runtime', kind='TypeError', status='throw'):
            return process('execute', stdout=json.dumps({'protocol':1, 'phase':phase,
                'status':status, 'error_type':kind, 'stdout':'TypeError: spoofed'}))
        self.assertEqual(r.classify_structured(result(), e), 'pass')
        self.assertEqual(r.classify_structured(result(kind=None), e), 'fail-error-type')
        self.assertEqual(r.classify_structured(result(kind='Error'), e), 'fail-error-type')
        self.assertEqual(r.classify_structured(result(phase='harness'), e), 'harness-setup-failure')
        self.assertEqual(r.classify_structured(result(phase='parse'), e), 'adapter-protocol-failure')
        self.assertEqual(r.classify_structured(result(status='pass'), e), 'fail-expected-runtime-error')
        self.assertEqual(r.classify_structured(process('execute', stdout='not JSON'), e), 'adapter-protocol-failure')

    def test_structured_raw_negatives_do_not_need_source_injection(self):
        e = entry(flags=['raw'], negative={'phase':'parse', 'type':'SyntaxError'})
        self.assertIsNone(r.adapter_blocker(e, 'let = ;', '', 'ferro', True))
        value = {'protocol':1,'phase':'parse','status':'throw','error_type':'SyntaxError','stdout':''}
        self.assertEqual(r.classify_structured(process('compile', stdout=json.dumps(value)), e), 'pass')
        value.update(phase='compile',status='error')
        self.assertEqual(r.classify_structured(process('compile', stdout=json.dumps(value)), e), 'compiler-failure')

    def test_shards_partition_files_without_splitting_modes(self):
        entries = [{'path': f'language/{i}.js', 'variants': ['sloppy', 'strict']} for i in range(101)]
        shards = [r.shard(entries, i, 7) for i in range(7)]
        self.assertEqual(sorted(e['path'] for s in shards for e in s), sorted(e['path'] for e in entries))
        self.assertEqual(shards[2], list(reversed(r.shard(list(reversed(entries)), 2, 7))))
        with self.assertRaises(ValueError):
            r.shard(entries, 7, 7)

    def test_work_group_ownership_and_dependencies(self):
        for path, group in [('built-ins/Promise/all/x.js', '06-async'),
                            ('language/expressions/optional-chaining/x.js', '02-language'),
                            ('built-ins/TypedArray/x.js', '05-binary'),
                            ('language/statements/for-await-of/x.js', '06-async'),
                            ('annexB/language/x.js', '12-annex-b')]:
            result = r.ownership({'path': path, 'scope': 'core', 'features': ['Symbol.iterator']})
            self.assertEqual(result['work_group'], group)
            self.assertIn('04-iteration', result['dependencies'])
        with self.assertRaises(KeyError):
            r.ownership({'path': 'built-ins/Unknown/x.js', 'scope': 'core'})

    def test_scheduler_bounds_consumption_and_preserves_results(self):
        from concurrent.futures import ThreadPoolExecutor
        import threading
        release = threading.Event()
        consumed = []
        def tasks():
            for i in range(30):
                consumed.append(i)
                yield i
        def run(i):
            self.assertTrue(release.wait(3))
            return i * 2
        with ThreadPoolExecutor(max_workers=2) as pool:
            results = r.bounded_results(pool, tasks(), run, 4)
            with ThreadPoolExecutor(max_workers=1) as reader:
                first = reader.submit(next, results)
                import time
                deadline = time.monotonic() + 2
                while len(consumed) < 4 and time.monotonic() < deadline:
                    time.sleep(0.001)
                self.assertEqual(len(consumed), 4)
                release.set()
                values = [first.result()] + list(results)
        self.assertEqual(sorted(values), list(range(0, 60, 2)))

    def test_modes(self):
        self.assertEqual(r.variants([]), ['sloppy', 'strict'])
        for flag, mode in [('noStrict', 'sloppy'), ('onlyStrict', 'strict'), ('module', 'module'), ('raw', 'raw')]:
            self.assertEqual(r.variants([flag, 'generated']), [mode])
        self.assertEqual(r.variants(['module', 'raw']), ['module'])
        with self.assertRaises(ValueError):
            r.variants(['onlyStrict', 'noStrict'])
        with self.assertRaises(ValueError):
            r.variants(['future-unimplemented-flag'])

    def test_raw_is_byte_preserved(self):
        source = '#! /bin/js\r\n// preserve\rvar n = 1;'
        self.assertEqual(r.assemble(source, 'harness', 'raw', 'READY'), source)

    def test_strict_directive_precedes_all_injected_text(self):
        text = r.assemble('body;', 'harness;\n', 'strict', 'READY')
        self.assertTrue(text.startswith('"use strict";\nharness;\n'))
        self.assertTrue(text.endswith('body;'))
        self.assertNotIn('try {', text)

    def test_frontend_error_matches_parse_negative_only(self):
        negative = {'phase': 'parse', 'type': 'SyntaxError'}
        for diagnostic in ('error: JAWSM parse: invalid expression', 'error: TypeScript 7.1 rejected the module graph:\nExpected identifier'):
            outcome = process(code=1, stderr=diagnostic)
            self.assertEqual(r.classify_compile(outcome, negative), 'pass')
            self.assertEqual(r.classify_compile(outcome, None), 'syntax-rejected')
        self.assertEqual(r.classify_compile(process(), negative), 'fail-expected-parse-error')

    def test_arbitrary_compiler_failures_never_satisfy_negative(self):
        negative = {'phase': 'parse', 'type': 'SyntaxError'}
        for outcome in [process(code=1, stderr='unsupported expression'),
                        process(code=101, stderr='thread panicked at unsupported expression'),
                        process(code=-9), process(code=-9, timeout=True),
                        process(code=1, stderr='Wasm validation: type mismatch')]:
            self.assertNotEqual(r.classify_compile(outcome, negative), 'pass')

    def test_wrong_expected_error_never_passes(self):
        p = process(code=1, stderr='error: JAWSM parse: bad')
        self.assertNotEqual(r.classify_compile(p, {'phase': 'parse', 'type': 'TypeError'}), 'pass')

    def test_quickjs_runtime_syntaxerror_is_not_early_error(self):
        e = entry(); e['negative'] = {'phase': 'parse', 'type': 'SyntaxError'}
        p = process('execute', 1, stdout='READY\n', stderr='SyntaxError: thrown at runtime')
        self.assertNotEqual(r.classify_runtime(p, e, 'READY', 'quickjs'), 'pass')
        p['stdout'] = ''
        self.assertEqual(r.classify_runtime(p, e, 'READY', 'quickjs'), 'pass')

    def test_quickjs_positive_syntax_rejection_is_not_harness_failure(self):
        p = process('execute', 1, stderr='SyntaxError: unexpected syntax')
        self.assertEqual(r.classify_runtime(p, entry(), 'READY', 'quickjs'), 'syntax-rejected')

    def test_runtime_failure_and_setup_failure_separated(self):
        p = process('execute', 1, stdout='READY\n')
        self.assertEqual(r.classify_runtime(p, entry(), 'READY', 'ferro'), 'runtime-failure')
        p['stdout'] = ''
        self.assertEqual(r.classify_runtime(p, entry(), 'READY', 'ferro'), 'harness-setup-failure')

    def test_async_needs_one_success_and_no_failure(self):
        e = entry(); e['flags'] = ['async']
        for output, status in [('', 'fail-async-completion'),
                               (r.ASYNC_PASS + '\n', 'pass'),
                               ((r.ASYNC_PASS + '\n') * 2, 'fail-async-completion'),
                               (r.ASYNC_PASS + '\n' + r.ASYNC_FAIL + 'oops\n', 'fail-async')]:
            self.assertEqual(r.classify_runtime(process('execute', stdout=output), e, 'READY', 'ferro'), status)
        self.assertNotEqual(r.classify_runtime(process('execute', 1, stdout=r.ASYNC_PASS + '\n'), e, 'READY', 'ferro'), 'pass')

    def test_unsupported_adapter_cases_are_visible(self):
        for flags, source in [(['module'], ''), (['CanBlockIsTrue'], ''),
                              ([], '$262.createRealm()'), ([], '$262["evalScript"]("x")')]:
            e = entry(); e['flags'] = flags
            self.assertIsNotNone(r.adapter_blocker(e, source, '', 'ferro'))
        self.assertIsNone(r.adapter_blocker(entry(), '$262.global;', '', 'ferro'))
        self.assertIsNotNone(r.adapter_blocker(entry(), '', '$262.detachArrayBuffer(x)', 'ferro'))

    def test_negative_runtime_not_guessed_from_error_message(self):
        e = entry(); e['negative'] = {'phase': 'runtime', 'type': 'TypeError'}
        self.assertIsNotNone(r.adapter_blocker(e, 'throw new TypeError()', '', 'ferro'))

    def test_raw_host_dependency_is_not_faked(self):
        e = entry(); e['flags'] = ['raw']
        self.assertIsNotNone(r.adapter_blocker(e, '$262.global;', '', 'ferro'))
        self.assertIsNotNone(r.adapter_blocker(e, 'print("x");', '', 'ferro'))

    def test_timeout_reaps_process(self):
        with tempfile.TemporaryDirectory() as directory:
            result = r.invoke([sys.executable, '-c', 'import time; time.sleep(30)'],
                              Path(directory), 'execute', 0.1, os.environ.copy(), shutil.which('time'))
            self.assertTrue(result['timeout'])
            self.assertNotEqual(result['exit_code'], 0)
            self.assertLess(result['seconds'], 5)

    def test_includes_order_and_containment(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory); harness = root / 'harness'; harness.mkdir()
            for name in ['assert.js', 'sta.js', 'doneprintHandle.js', 'helper.js']:
                (harness / name).write_text(name)
            e = entry(); e['flags'] = ['async']; e['includes'] = ['helper.js']
            source = r.harness_source(root, e)
            self.assertTrue(source.index('assert.js') < source.index('sta.js') < source.index('doneprintHandle.js') < source.index('helper.js'))
            (root / 'outside.js').write_text('outside')
            e['includes'] = ['../outside.js']
            with self.assertRaises(ValueError):
                r.harness_source(root, e)

    def test_selection_stable_and_negative_strata_separate(self):
        rows = [{'path': f'built-ins/A/{n}.js', 'category': 'built-ins/A', 'scope': 'core', 'negative': None} for n in range(12)]
        rows.append(dict(rows[0], path='built-ins/A/negative.js', negative={'phase': 'parse'}))
        a = r.select(rows, ['core'], 2, 'seed')
        self.assertEqual(a, r.select(list(reversed(rows)), ['core'], 2, 'seed'))
        self.assertEqual(len(a), 3)
        self.assertEqual(len(r.select(rows, ['core'], 0, 'seed')), 13)

    def test_file_requires_all_variants_to_pass(self):
        rows = [{'engine': 'ferro', 'path': 'x', 'category': 'language/x', 'scope': 'core', 'mode': mode,
                 'negative': None, 'features': [], 'status': status} for mode, status in [('sloppy', 'pass'), ('strict', 'harness-blocked')]]
        summary = r.summarize(rows)['ferro']
        self.assertEqual(summary['files_all_selected_variants_pass'], 0)
        self.assertEqual(summary['variants'], 2)
        self.assertEqual(summary['statuses']['harness-blocked'], 1)

    def test_adapter_fingerprint_ignores_scheduling_but_tracks_semantics(self):
        source = Path(r.__file__).read_text()
        self.assertEqual(r.adapter_hash(source), r.adapter_hash(source.replace("default=['ferro'])", "default=['quickjs'])")))
        self.assertNotEqual(r.adapter_hash(source), r.adapter_hash(source.replace("return 'fail-async'", "return 'pass'")))


@unittest.skipUnless(os.environ.get('TEST262_INTEGRATION') == '1', 'set TEST262_INTEGRATION=1 for existing-engine checks')
class EngineAdapterTests(unittest.TestCase):
    def test_real_processes_detect_success_failure_async_errors_and_isolate_state(self):
        cases = [
            ('pass', 'assert.sameValue(1 + 1, 2);', [], None, 'pass'),
            ('false-assert', 'assert(false);', [], None, 'runtime-failure'),
            ('false-samevalue', 'assert.sameValue(1, 2);', [], None, 'runtime-failure'),
            ('throw-string', 'throw "failure";', [], None, 'runtime-failure'),
            ('async-pass', '$DONE();', ['async'], None, 'pass'),
            ('async-missing', 'void 0;', ['async'], None, 'fail-async-completion'),
            ('async-duplicate', '$DONE(); $DONE();', ['async'], None, 'fail-async-completion'),
            ('async-fail', '$DONE("failure");', ['async'], None, 'fail-async'),
            ('parse-negative', 'var = 1;', [], {'phase': 'parse', 'type': 'SyntaxError'}, 'pass'),
            ('missing-parse-error', 'var a = 1;', [], {'phase': 'parse', 'type': 'SyntaxError'}, 'fail-expected-parse-error'),
            ('negative-runtime', 'throw new TypeError("x");', [], {'phase': 'runtime', 'type': 'TypeError'}, 'harness-blocked'),
            ('set-state', 'globalThis.test262AdapterState = 42;', [], None, 'pass'),
            ('fresh-state', 'assert.sameValue(globalThis.test262AdapterState, undefined);', [], None, 'pass'),
            ('raw', 'var untouched = 1;\r\n', ['raw'], None, 'pass'),
        ]
        env = os.environ.copy(); env['RAYON_NUM_THREADS'] = '1'
        rows = []
        with tempfile.TemporaryDirectory() as temporary:
            suite = Path(temporary); (suite / 'test').mkdir(); (suite / 'work').mkdir()
            (suite / 'harness').symlink_to(r.SUITE / 'harness', target_is_directory=True)
            for name, source, flags, negative, expected in cases:
                engines = [('ferro', r.ROOT / 'target/release/ferroscript')]
                if os.environ.get('TEST262_VALIDATE_QUICKJS') == '1':
                    engines.append(('quickjs', r.ROOT / 'target/tools/quickjs/quickjs-2026-06-04/qjs'))
                for engine, executable in engines:
                    path = name + '.js'; (suite / 'test' / path).write_bytes(source.encode())
                    e = {'path': path, 'sha256': r.digest(source.encode()), 'category': 'adapter',
                         'scope': 'harness', 'flags': flags, 'features': [], 'includes': [], 'negative': negative}
                    result = r.execute(suite, e, 'raw' if 'raw' in flags else 'sloppy', engine,
                                       executable, 10, suite / 'work', env, shutil.which('time'))
                    rows.append(result)
                    with self.subTest(case=name, engine=engine):
                        self.assertEqual(result['status'], expected, result)
        output = r.ROOT / 'target/test262-adapter-validation.json'
        output.write_text(json.dumps({'cases': len(rows), 'results': rows}, indent=2) + '\n')


if __name__ == '__main__':
    unittest.main()
