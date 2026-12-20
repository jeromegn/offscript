#!/usr/bin/env python3
"""Regression tests for conformance accounting, not a language implementation test."""
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('runner', Path(__file__).with_name('test262.py'))
r = importlib.util.module_from_spec(spec)
spec.loader.exec_module(r)
progress_spec = importlib.util.spec_from_file_location('progress', Path(__file__).with_name('test262-progress.py'))
progress = importlib.util.module_from_spec(progress_spec)
progress_spec.loader.exec_module(progress)
gate_spec = importlib.util.spec_from_file_location('perf_gate', Path(__file__).with_name('perf-gate.py'))
gate = importlib.util.module_from_spec(gate_spec)
gate_spec.loader.exec_module(gate)


def process(phase='compile', code=0, stdout='', stderr='', timeout=False):
    return {'phase': phase, 'exit_code': code, 'stdout': stdout, 'stderr': stderr,
            'stdout_bytes': len(stdout), 'stderr_bytes': len(stderr), 'timeout': timeout}


def entry(**values):
    return dict({'flags': [], 'negative': None, 'includes': []}, **values)


class RunnerTests(unittest.TestCase):
    def test_batch_preflight_isolates_parse_and_unsupported_cases(self):
        with tempfile.TemporaryDirectory() as tmp:
            suite = Path(tmp)
            path = 'built-ins/Array/example.js'
            file = suite / 'test' / path
            file.parent.mkdir(parents=True)
            file.write_text('print(1);')
            base = entry(path=path, category='built-ins', scope='core', features=[], sha256=r.file_hash(file))
            negative = dict(base, negative={'phase': 'parse', 'type': 'SyntaxError'})
            tasks = [(base, 'sloppy', 'offscript'), (base, 'strict', 'offscript'), (negative, 'raw', 'offscript')]
            preflight = [dict(protocol=1, phase='compile', status='pass', error_type=None, stdout=''),
                         dict(protocol=1, phase='compile', status='error', error_type=None, stdout='', diagnostic='unsupported JavaScript lowering: eval'),
                         dict(protocol=1, phase='parse', status='throw', error_type='SyntaxError', stdout='')]
            def invoke(command, directory, phase, timeout, env, time_tool):
                self.assertEqual(command[2], 'preflight')
                return process('compile', stdout=json.dumps(preflight))
            with patch.object(r, 'harness_source', return_value=''), patch.object(r, 'adapter_blocker', return_value=None), \
                 patch.object(r, 'invoke', side_effect=invoke), \
                 patch.object(r, 'execute', return_value={'status': 'pass', 'mode': 'sloppy'}) as single:
                rows = r.execute_batch(suite, tasks, 'offscript', 10, tmp, {}, 'time')
            self.assertEqual({row['mode']: row['status'] for row in rows},
                             {'raw': 'pass', 'sloppy': 'pass', 'strict': 'unsupported-compiler'})
            self.assertEqual(single.call_count, 1)
            self.assertEqual(sum('preflight_process' in row for row in rows), 1)

    def test_failed_batch_is_split_and_timeout_falls_back(self):
        with tempfile.TemporaryDirectory() as tmp:
            suite = Path(tmp)
            tasks = []
            for i in range(8):
                path = f'built-ins/Array/example-{i}.js'
                file = suite / 'test' / path
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text('BAD;' if i == 0 else f'print({i});')
                e = entry(path=path, category='built-ins', scope='core', features=[], sha256=r.file_hash(file))
                tasks.append((e, 'sloppy', 'offscript'))
            def invoke(command, directory, phase, timeout, env, time_tool):
                inputs = json.loads(Path(command[3]).read_text())
                if command[2] == 'preflight':
                    values = [dict(protocol=1, phase='compile', status='pass', error_type=None, stdout='') for _ in inputs]
                    return process('compile', stdout=json.dumps(values))
                if any('BAD' in x['source'] for x in inputs):
                    return process('execute', code=1, stderr='OFFSCRIPT_TEST262_BATCH_COMPILE_ERROR\nerror: compile failure')
                values = [dict(protocol=1, phase='runtime', status='pass', error_type=None, stdout='') for _ in inputs]
                return process('execute', stdout=json.dumps(values))
            def single(suite, e, mode, *args):
                return {'status': 'unsupported-compiler' if e['path'].endswith('-0.js') else 'pass', 'path': e['path']}
            with patch.object(r, 'harness_source', return_value=''), patch.object(r, 'adapter_blocker', return_value=None), \
                 patch.object(r, 'invoke', side_effect=invoke), patch.object(r, 'execute', side_effect=single) as fallback:
                rows = r.execute_batch(suite, tasks, 'offscript', 10, tmp, {}, 'time')
            self.assertEqual(fallback.call_count, 2)
            self.assertEqual(sum('batch_size' in row for row in rows), 6)
            self.assertEqual(sum(row['status'] == 'unsupported-compiler' for row in rows), 1)
            self.assertEqual(sum(len(row.get('batch_attempts', [])) for row in rows), 3)

            def timeout_invoke(command, directory, phase, timeout, env, time_tool):
                inputs = json.loads(Path(command[3]).read_text())
                if command[2] == 'preflight':
                    return process('compile', stdout=json.dumps([dict(protocol=1, phase='compile', status='pass', error_type=None, stdout='') for _ in inputs]))
                return process('execute', timeout=True)
            with patch.object(r, 'harness_source', return_value=''), patch.object(r, 'adapter_blocker', return_value=None), \
                 patch.object(r, 'invoke', side_effect=timeout_invoke) as invoke_mock, patch.object(r, 'execute', side_effect=single) as fallback:
                rows = r.execute_batch(suite, tasks, 'offscript', 10, tmp, {}, 'time')
            self.assertEqual(fallback.call_count, 8)
            self.assertEqual(invoke_mock.call_count, 2)
            self.assertEqual(sum(len(row.get('batch_attempts', [])) for row in rows), 1)

            def execution_error(command, directory, phase, timeout, env, time_tool):
                if command[2] == 'preflight':
                    return timeout_invoke(command, directory, phase, timeout, env, time_tool)
                return process('execute', code=1, stderr='error: batch output exceeds limit')
            with patch.object(r, 'harness_source', return_value=''), patch.object(r, 'adapter_blocker', return_value=None), \
                 patch.object(r, 'invoke', side_effect=execution_error) as invoke_mock, patch.object(r, 'execute', side_effect=single) as fallback:
                r.execute_batch(suite, tasks, 'offscript', 10, tmp, {}, 'time')
            self.assertEqual(fallback.call_count, 8)
            self.assertEqual(invoke_mock.call_count, 2)

            with patch.object(r, 'harness_source', return_value=''), patch.object(r, 'adapter_blocker', return_value=None), \
                 patch.object(r, 'invoke', return_value=process('compile', stdout='not JSON')) as invoke_mock, \
                 patch.object(r, 'execute', side_effect=single) as fallback:
                rows = r.execute_batch(suite, tasks, 'offscript', 10, tmp, {}, 'time')
            self.assertEqual(fallback.call_count, 8)
            self.assertEqual(invoke_mock.call_count, 1)
            self.assertEqual(sum('preflight_process' in row for row in rows), 1)

    def test_parse_negative_that_parses_still_uses_individual_compiler(self):
        with tempfile.TemporaryDirectory() as tmp:
            suite = Path(tmp)
            path = 'built-ins/Array/example.js'
            file = suite / 'test' / path
            file.parent.mkdir(parents=True)
            file.write_text('print(1);')
            e = entry(path=path, category='built-ins', scope='core', features=[], sha256=r.file_hash(file),
                      negative={'phase': 'parse', 'type': 'SyntaxError'})
            value = dict(protocol=1, phase='compile', status='pass', error_type=None, stdout='')
            with patch.object(r, 'harness_source', return_value=''), patch.object(r, 'adapter_blocker', return_value=None), \
                 patch.object(r, 'invoke', return_value=process('compile', stdout=json.dumps([value]))), \
                 patch.object(r, 'execute', return_value={'status': 'unsupported-compiler'}) as fallback:
                rows = r.execute_batch(suite, [(e, 'sloppy', 'offscript')], 'offscript', 10, tmp, {}, 'time')
            self.assertEqual(fallback.call_count, 1)
            self.assertEqual(rows[0]['status'], 'unsupported-compiler')

    def test_batch_split_retry_budget_is_bounded(self):
        with tempfile.TemporaryDirectory() as tmp:
            suite = Path(tmp)
            path = 'built-ins/Array/example.js'
            file = suite / 'test' / path
            file.parent.mkdir(parents=True)
            file.write_text('print(1);')
            e = entry(path=path, category='built-ins', scope='core', features=[], sha256=r.file_hash(file))
            tasks = [(e, 'sloppy', 'offscript')] * 32
            def invoke(command, directory, phase, timeout, env, time_tool):
                inputs = json.loads(Path(command[3]).read_text())
                if command[2] == 'preflight':
                    return process('compile', stdout=json.dumps([dict(protocol=1, phase='compile', status='pass', error_type=None, stdout='') for _ in inputs]))
                return process('execute', code=1, stderr='OFFSCRIPT_TEST262_BATCH_COMPILE_ERROR\nerror: compile failure')
            with patch.object(r, 'harness_source', return_value=''), patch.object(r, 'adapter_blocker', return_value=None), \
                 patch.object(r, 'invoke', side_effect=invoke) as invocations, \
                 patch.object(r, 'execute', side_effect=lambda *args: {'status': 'pass'}) as fallback:
                rows = r.execute_batch(suite, tasks, 'offscript', 10, tmp, {}, 'time')
            self.assertEqual(invocations.call_count, 9)  # one preflight, at most eight attempts
            self.assertEqual(fallback.call_count, 32)
            self.assertEqual(sum(len(row.get('batch_attempts', [])) for row in rows), 8)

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
        self.assertIsNone(r.adapter_blocker(e, 'let = ;', '', 'offscript', True))
        value = {'protocol':1,'phase':'parse','status':'throw','error_type':'SyntaxError','stdout':''}
        self.assertEqual(r.classify_structured(process('compile', stdout=json.dumps(value)), e), 'pass')
        value.update(phase='compile',status='error')
        self.assertEqual(r.classify_structured(process('compile', stdout=json.dumps(value)), e), 'compiler-failure')

    def test_invalid_wasm_from_execute_is_a_compiler_failure(self):
        value = {'protocol': 1, 'phase': 'compile', 'status': 'error',
                 'error_type': None, 'diagnostic': 'WebAssembly validation failed', 'stdout': ''}
        result = process('execute', stdout=json.dumps(value))
        self.assertEqual(r.classify_structured(result, entry()), 'compiler-failure')
        self.assertEqual(r.classify_structured(result, entry(negative={'phase': 'runtime', 'type': 'TypeError'})), 'compiler-failure')
        value['status'] = 'pass'
        self.assertEqual(r.classify_structured(process('execute', stdout=json.dumps(value)), entry()), 'adapter-protocol-failure')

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
        self.assertEqual(r.classify_runtime(p, entry(), 'READY', 'offscript'), 'runtime-failure')
        p['stdout'] = ''
        self.assertEqual(r.classify_runtime(p, entry(), 'READY', 'offscript'), 'harness-setup-failure')

    def test_async_needs_one_success_and_no_failure(self):
        e = entry(); e['flags'] = ['async']
        for output, status in [('', 'fail-async-completion'),
                               (r.ASYNC_PASS + '\n', 'pass'),
                               ((r.ASYNC_PASS + '\n') * 2, 'fail-async-completion'),
                               (r.ASYNC_PASS + '\n' + r.ASYNC_FAIL + 'oops\n', 'fail-async')]:
            self.assertEqual(r.classify_runtime(process('execute', stdout=output), e, 'READY', 'offscript'), status)
        self.assertNotEqual(r.classify_runtime(process('execute', 1, stdout=r.ASYNC_PASS + '\n'), e, 'READY', 'offscript'), 'pass')

    def test_unsupported_adapter_cases_are_visible(self):
        for flags, source in [(['module'], ''), (['CanBlockIsTrue'], ''),
                              ([], '$262.createRealm()'), ([], '$262["evalScript"]("x")')]:
            e = entry(); e['flags'] = flags
            self.assertIsNotNone(r.adapter_blocker(e, source, '', 'offscript'))
        self.assertIsNone(r.adapter_blocker(entry(), '$262.global;', '', 'offscript'))
        self.assertIsNone(r.adapter_blocker(entry(), '', '$262.detachArrayBuffer(x)', 'offscript'))
        self.assertIsNotNone(r.adapter_blocker(entry(), '', '$262.detachArrayBuffer(x, key)', 'offscript'))

    def test_html_dda_is_available_only_to_the_structured_executor(self):
        self.assertIsNotNone(r.adapter_blocker(entry(), '$262.IsHTMLDDA', '', 'offscript'))
        self.assertIsNone(r.adapter_blocker(entry(), '$262.IsHTMLDDA', '', 'offscript', structured=True))
        self.assertIsNotNone(r.adapter_blocker(entry(), '$262.agent', '', 'offscript'))
        self.assertIsNone(r.adapter_blocker(entry(), '$262.IsHTMLDDA; $262.agent', '', 'offscript', structured=True))
        self.assertIsNotNone(r.adapter_blocker(entry(), '$262.IsHTMLDDA; $262.unknown', '', 'offscript', structured=True))

    def test_negative_runtime_not_guessed_from_error_message(self):
        e = entry(); e['negative'] = {'phase': 'runtime', 'type': 'TypeError'}
        self.assertIsNotNone(r.adapter_blocker(e, 'throw new TypeError()', '', 'offscript'))

    def test_raw_host_dependency_is_not_faked(self):
        e = entry(); e['flags'] = ['raw']
        self.assertIsNotNone(r.adapter_blocker(e, '$262.global;', '', 'offscript'))
        self.assertIsNotNone(r.adapter_blocker(e, 'print("x");', '', 'offscript'))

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
        rows = [{'engine': 'offscript', 'path': 'x', 'category': 'language/x', 'scope': 'core', 'mode': mode,
                 'negative': None, 'features': [], 'status': status} for mode, status in [('sloppy', 'pass'), ('strict', 'harness-blocked')]]
        summary = r.summarize(rows)['offscript']
        self.assertEqual(summary['files_all_selected_variants_pass'], 0)
        self.assertEqual(summary['variants'], 2)
        self.assertEqual(summary['statuses']['harness-blocked'], 1)

    def _reuse_fixture(self, root, flags=None, includes=None):
        old = root / 'old'; old.mkdir()
        snapshot = old / 'runner.py'; snapshot.write_bytes(Path(r.__file__).read_bytes())
        bootstrap = old / 'test262-bootstrap.js'
        bootstrap.write_bytes(Path(r.__file__).with_name('test262-bootstrap.js').read_bytes())
        executable = root / 'offscript'; executable.write_bytes(b'fake executable')
        selected = [{'path': 'language/identifier-resolution/example.js', 'sha256': 'test-hash',
                     'variants': ['sloppy'], 'scope': 'core', 'features': [],
                     'flags': flags or [], 'includes': includes or []}]
        row = {'path': selected[0]['path'], 'mode': 'sloppy', 'engine': 'offscript',
               'source_sha256': 'test-hash', 'status': 'pass', 'work_group': 'stale'}
        result_path = old / 'results.jsonl'; result_path.write_text(json.dumps(row) + '\n')
        helpers = {'assert.js': 'assert-hash', 'sta.js': 'sta-hash',
                   'doneprintHandle.js': 'done-hash', 'nested/helper.js': 'nested-hash'}
        report = {'complete': True, 'pin': r.PIN, 'settings': {'timeout': 60, 'adapter': 'structured',
                  'offscript': str(executable)}, 'hashes': {str(snapshot): r.file_hash(snapshot),
                  str(bootstrap): r.file_hash(bootstrap), str(executable): r.file_hash(executable)},
                  'adapter_sha256': r.adapter_hash(snapshot.read_text(), bootstrap.read_bytes()),
                  'adapter_bootstrap_sha256': r.file_hash(bootstrap), 'harness_hashes': helpers,
                  'results_sha256': r.file_hash(result_path)}
        (old / 'report.json').write_text(json.dumps(report))
        return old, executable, selected, helpers, report

    def test_reuse_checks_relevant_harness_and_refreshes_ownership(self):
        with tempfile.TemporaryDirectory() as directory:
            old, executable, selected, helpers, report = self._reuse_fixture(Path(directory),
                flags=['async'], includes=['nested/helper.js'])
            def reuse(current):
                return r.reuse_results(old, selected, ['offscript'], {'offscript': executable}, 60, {},
                                       'structured', current)
            rows = reuse(helpers)
            self.assertEqual(len(rows), 1)
            self.assertEqual(rows[0]['work_group'], '01-environment')
            self.assertEqual(rows[0]['reused_integrity'], 'sha256')
            for name in ['assert.js', 'sta.js', 'doneprintHandle.js', 'nested/helper.js']:
                with self.subTest(helper=name):
                    changed = dict(helpers); changed[name] = 'changed'
                    with self.assertRaisesRegex(ValueError, 'harness script'):
                        reuse(changed)
                    missing = dict(helpers); del missing[name]
                    with self.assertRaisesRegex(ValueError, 'harness script'):
                        reuse(missing)
            # Unused helpers do not affect execution of this result.
            extra = dict(helpers); extra['unrelated.js'] = 'new'
            self.assertEqual(len(reuse(extra)), 1)

    def test_reuse_rejects_a_different_compiler_configuration(self):
        with tempfile.TemporaryDirectory() as directory:
            old, executable, selected, helpers, report = self._reuse_fixture(Path(directory))
            reuse = lambda unoptimized: r.reuse_results(old, selected, ['offscript'], {'offscript': executable}, 60, {},
                                                         'structured', helpers, unoptimized)
            with self.assertRaisesRegex(ValueError, 'different compiler configuration'):
                reuse(True)
            report['settings']['unoptimized'] = True
            (old / 'report.json').write_text(json.dumps(report))
            self.assertEqual(len(reuse(True)), 1)
            with self.assertRaisesRegex(ValueError, 'different compiler configuration'):
                reuse(False)

    def test_inventory_cache_round_trip_and_first_publisher_wins(self):
        with tempfile.TemporaryDirectory() as directory:
            cache = Path(directory) / 'cache'
            self.assertIsNone(r.cached_inventory(cache))
            entries = [{'path': 'a.js', 'sha256': 'x', 'variants': ['strict']}]
            r.store_inventory(cache, entries, {'assert.js': 'h'})
            self.assertEqual(r.cached_inventory(cache), (entries, {'assert.js': 'h'}))
            r.store_inventory(cache, [], {})
            self.assertEqual(r.cached_inventory(cache), (entries, {'assert.js': 'h'}))
            self.assertEqual([p.name for p in cache.iterdir()], [r.inventory_cache_key()])

    def test_persistent_wasmtime_cache_uses_the_private_layout(self):
        with tempfile.TemporaryDirectory() as directory:
            with r.wasmtime_cache_environment({}, True, Path(directory)) as env:
                cache = Path(env['OFFSCRIPT_TEST262_CACHE_DIR'])
                parent = Path(env['OFFSCRIPT_TEST262_CACHE_PARENT'])
            self.assertEqual(cache.parent, parent)
            self.assertTrue(parent.name.startswith('offscript-test262-cache-root-'))
            self.assertTrue(cache.name.startswith('offscript-test262-cache-'))
            self.assertEqual([oct(p.stat().st_mode & 0o777) for p in (parent, cache)], ['0o700', '0o700'])
            # Unlike the per-run cache, the directory outlives the run.
            self.assertTrue(cache.is_dir())

    def test_reuse_rejects_changed_completed_result_rows(self):
        with tempfile.TemporaryDirectory() as directory:
            old, executable, selected, helpers, report = self._reuse_fixture(Path(directory))
            path = old / 'results.jsonl'; row = json.loads(path.read_text())
            row['status'] = 'runtime-failure'; path.write_text(json.dumps(row) + '\n')
            with self.assertRaisesRegex(ValueError, 'completed results changed'):
                r.reuse_results(old, selected, ['offscript'], {'offscript': executable}, 60, {},
                                'structured', helpers)

    def test_reuse_accepts_relocated_executable_only_when_hash_matches(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            old, executable, selected, helpers, report = self._reuse_fixture(root)
            relocated = root / 'relocated'; executable.rename(relocated)
            executable.symlink_to(relocated)
            rows = r.reuse_results(old, selected, ['offscript'], {'offscript': relocated}, 60, {},
                                   'structured', helpers)
            self.assertEqual(len(rows), 1)
            relocated.write_bytes(b'different executable')
            with self.assertRaisesRegex(ValueError, 'different executable'):
                r.reuse_results(old, selected, ['offscript'], {'offscript': relocated}, 60, {},
                                'structured', helpers)

    def test_reuse_authenticates_a_relocated_report_snapshot(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            old, executable, selected, helpers, report = self._reuse_fixture(root)
            report['settings']['output'] = str(old)
            (old / 'report.json').write_text(json.dumps(report))
            moved = root / 'downloaded' / 'shard'
            moved.parent.mkdir()
            shutil.move(str(old), str(moved))
            rows = r.reuse_results(moved, selected, ['offscript'], {'offscript': executable}, 60, {},
                                   'structured', helpers)
            self.assertEqual(len(rows), 1)
            self.assertEqual(progress.recorded_snapshot_hash(report, moved, 'runner.py'),
                             report['hashes'][str(old / 'runner.py')])
            (moved / 'runner.py').write_text('tampered')
            with self.assertRaisesRegex(ValueError, 'snapshot changed'):
                r.reuse_results(moved, selected, ['offscript'], {'offscript': executable}, 60, {},
                                'structured', helpers)

    def test_relocated_relative_snapshot_rejects_ambiguous_hashes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            old, executable, selected, helpers, report = self._reuse_fixture(root)
            report['settings']['output'] = 'reports/old'
            digest = report['hashes'].pop(str(old / 'runner.py'))
            report['hashes']['/original/reports/old/runner.py'] = digest
            bootstrap_digest = report['hashes'].pop(str(old / 'test262-bootstrap.js'))
            report['hashes']['/original/reports/old/test262-bootstrap.js'] = bootstrap_digest
            (old / 'report.json').write_text(json.dumps(report))
            self.assertEqual(len(r.reuse_results(old, selected, ['offscript'], {'offscript': executable},
                                                60, {}, 'structured', helpers)), 1)
            report['hashes']['/other/reports/old/runner.py'] = 'different'
            (old / 'report.json').write_text(json.dumps(report))
            with self.assertRaisesRegex(ValueError, 'ambiguous'):
                r.reuse_results(old, selected, ['offscript'], {'offscript': executable}, 60, {},
                                'structured', helpers)

    def test_progress_finds_recorded_hash_after_checkpoint_relocation(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory); original = root / 'offscript'; original.write_bytes(b'checkpoint')
            hashes = {str(original): progress.sha(original)}
            relocated = root / 'elsewhere'; original.rename(relocated); original.symlink_to(relocated)
            self.assertEqual(progress.snapshot_binary_hash(hashes, str(original)), hashes[str(original)])
            with self.assertRaisesRegex(ValueError, 'missing from report'):
                progress.snapshot_binary_hash({}, str(original))

    def test_reuse_legacy_harness_hashes_and_raw_modes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            old, executable, selected, helpers, report = self._reuse_fixture(root)
            del report['harness_hashes']; del report['results_sha256']
            harness = root / ('test262-' + r.PIN['revision']) / 'harness'
            for name in ['assert.js', 'sta.js']:
                report['hashes'][str(harness / name)] = helpers[name]
            (old / 'report.json').write_text(json.dumps(report))
            rows = r.reuse_results(old, selected, ['offscript'], {'offscript': executable}, 60, {},
                                   'structured', helpers)
            self.assertEqual(len(rows), 1)
            self.assertEqual(rows[0]['reused_integrity'], 'legacy-unhashed')
            selected[0]['includes'] = ['nested/helper.js']
            with self.assertRaisesRegex(ValueError, 'unverified harness script'):
                r.reuse_results(old, selected, ['offscript'], {'offscript': executable}, 60, {},
                                'structured', helpers)
            selected[0]['flags'] = ['raw']
            self.assertEqual(len(r.reuse_results(old, selected, ['offscript'], {'offscript': executable},
                                                 60, {}, 'structured', {})), 1)

    def test_reuse_preserves_unhashed_provenance_across_checksummed_reports(self):
        with tempfile.TemporaryDirectory() as directory:
            old, executable, selected, helpers, report = self._reuse_fixture(Path(directory))
            result_path = old / 'results.jsonl'
            row = json.loads(result_path.read_text()); row['reused_integrity'] = 'legacy-unhashed'
            result_path.write_text(json.dumps(row) + '\n')
            report['results_sha256'] = r.file_hash(result_path)
            (old / 'report.json').write_text(json.dumps(report))
            rows = r.reuse_results(old, selected, ['offscript'], {'offscript':executable}, 60, {},
                                   'structured', helpers)
            self.assertEqual(rows[0]['reused_integrity'], 'legacy-unhashed')

    def test_streamed_hash_matches_regular_sha256(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'large'; path.write_bytes(b'abc' * 800000)
            self.assertEqual(r.stream_file_hash(path), r.file_hash(path))

    def test_interrupted_reuse_discards_only_a_truncated_final_row(self):
        with tempfile.TemporaryDirectory() as directory:
            old, executable, selected, helpers, report = self._reuse_fixture(Path(directory))
            report['complete'] = False
            del report['results_sha256']
            (old / 'report.json').write_text(json.dumps(report))
            result_path = old / 'results.jsonl'
            result_path.write_text(result_path.read_text() + '{"path":"part')
            rows = r.reuse_results(old, selected, ['offscript'], {'offscript':executable}, 60, {},
                                   'structured', helpers)
            self.assertEqual(len(rows), 1)
            result_path.write_text(result_path.read_text() + '\n')
            with self.assertRaisesRegex(ValueError, 'invalid reused result row'):
                r.reuse_results(old, selected, ['offscript'], {'offscript':executable}, 60, {},
                                'structured', helpers)

    def test_interrupted_reuse_authenticates_checkpointed_prefix_only(self):
        with tempfile.TemporaryDirectory() as directory:
            old, executable, selected, helpers, report = self._reuse_fixture(Path(directory))
            path = old / 'results.jsonl'
            prefix = path.read_bytes()
            report['complete'] = False
            report['results_bytes'] = len(prefix)
            (old / 'report.json').write_text(json.dumps(report))
            # Complete and partial rows written after the report checkpoint
            # have no authenticated provenance and must not be reused.
            path.write_bytes(prefix + prefix + b'{"path":"partial')
            def reuse():
                return r.reuse_results(old, selected, ['offscript'], {'offscript': executable}, 60, {},
                                       'structured', helpers)
            rows = reuse()
            self.assertEqual(len(rows), 1)
            self.assertEqual(rows[0]['reused_integrity'], 'sha256')
            path.write_bytes(b'X' + prefix[1:] + prefix)
            with self.assertRaisesRegex(ValueError, 'results changed'):
                reuse()
            path.write_bytes(prefix[:-1])
            with self.assertRaisesRegex(ValueError, 'truncated results checkpoint'):
                reuse()
            path.write_bytes(prefix)
            report['results_bytes'] = len(prefix) - 1
            report['results_sha256'] = r.stream_prefix_hash(path, len(prefix) - 1)
            (old / 'report.json').write_text(json.dumps(report))
            with self.assertRaisesRegex(ValueError, 'row boundary'):
                reuse()

    def test_incremental_summary_handles_multiple_variants_and_engines(self):
        base = {'category':'language/x','scope':'core','features':[], 'negative':None}
        rows = [dict(base, engine='offscript', path='a', mode='sloppy', status='pass'),
                dict(base, engine='offscript', path='a', mode='strict', status='runtime-failure'),
                dict(base, engine='offscript', path='b', mode='sloppy', status='pass'),
                dict(base, engine='offscript', path='b', mode='strict', status='pass'),
                dict(base, engine='second', path='a', mode='sloppy', status='pass')]
        accumulator = r.SummaryAccumulator()
        for row in rows:
            accumulator.add(row)
        snapshot = accumulator.snapshot()
        self.assertEqual(snapshot, r.summarize(rows))
        self.assertEqual(snapshot['offscript']['variants'], 4)
        self.assertEqual(snapshot['offscript']['files'], 2)
        self.assertEqual(snapshot['offscript']['files_all_selected_variants_pass'], 1)
        self.assertEqual(snapshot['offscript']['statuses'], {'pass':3, 'runtime-failure':1})
        self.assertEqual(snapshot['second']['files_all_selected_variants_pass'], 1)

    def test_checkpoint_detects_mutated_results_and_tracks_helper_identity(self):
        spec = importlib.util.spec_from_file_location('progress', Path(__file__).with_name('test262-progress.py'))
        progress = importlib.util.module_from_spec(spec); spec.loader.exec_module(progress)
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory); out = root / 'out'; out.mkdir()
            progress.ROOT = root; progress.LEDGER = root / 'ledger.json'
            progress.MEASUREMENTS = root / 'progress'
            frozen = {'schema':1,'measurements':[{'id':'frozen','recorded_utc':'2026-01-01T00:00:00+00:00'}]}
            progress.LEDGER.write_text(json.dumps(frozen))
            for name, content in [('runner.py', 'runner'), ('pin.json', 'pin'),
                                  ('selection.json', json.dumps([{'path':'example.js','sha256':'source','variants':['sloppy']}]))]:
                (out / name).write_text(content)
            rows = out / 'results.jsonl'; rows.write_text(json.dumps({'path':'example.js','mode':'sloppy',
                'status':'pass','engine':'offscript','source_sha256':'source'}) + '\n')
            binary = root / 'offscript'; binary.write_text('binary')
            report = {'complete':True, 'engines':{'offscript':{'statuses':{'pass':1},'files':1,
                'variants':1,'files_all_selected_variants_pass':1,'breakdown':{'phase':{}}}},
                'hashes':{str(out / name): progress.sha(out / name) for name in ['runner.py','pin.json','selection.json']},
                'pin':{'revision':'pin'}, 'adapter_sha256':'adapter', 'harness_hashes':{'assert.js':'hash'},
                'settings':{'offscript':str(binary),'timeout':60,'adapter':'structured'},
                'results_sha256':progress.sha(rows)}
            report['hashes'][str(binary)] = progress.sha(binary)
            (out / 'report.json').write_text(json.dumps(report))
            progress.record(out, 'verified', False)
            saved = progress.measurements()[1]
            self.assertEqual(saved['result_integrity'], 'sha256')
            self.assertIn('harness', saved['series'])
            # New measurements are separate files; the frozen ledger is unchanged.
            self.assertEqual(json.loads(progress.LEDGER.read_text()), frozen)
            self.assertEqual(json.loads((progress.MEASUREMENTS / f'{saved["id"]}.json').read_text()), saved)
            with self.assertRaisesRegex(ValueError, 'already recorded'):
                progress.record(out, 'verified again', False)
            # Change the same-count row without updating the report checksum.
            rows.write_text(json.dumps({'path':'example.js','mode':'sloppy','status':'pass','changed':True,'engine':'offscript','source_sha256':'source'}) + '\n')
            with self.assertRaisesRegex(ValueError, 'changed report results'):
                progress.record(out, 'tampered', False)
            row = json.loads(rows.read_text()); row['reused_from'] = 'old'
            row['reused_integrity'] = 'legacy-unhashed'
            rows.write_text(json.dumps(row) + '\n')
            report['results_sha256'] = progress.sha(rows)
            report['reused_integrity'] = {'legacy-unhashed':1}
            (out / 'report.json').write_text(json.dumps(report))
            progress.record(out, 'legacy source', False)
            saved = progress.measurements()[-1]
            self.assertEqual(saved['result_integrity'], 'legacy-unhashed')
            self.assertEqual(len(list(progress.MEASUREMENTS.glob('*.json'))), 2)
            report['settings']['unoptimized'] = True
            (out / 'report.json').write_text(json.dumps(report))
            with self.assertRaisesRegex(ValueError, 'not shipping-configuration'):
                progress.record(out, 'unoptimized', False)

    def test_chart_combines_frozen_and_per_file_measurements_with_introducing_commits(self):
        spec = importlib.util.spec_from_file_location('progress', Path(__file__).with_name('test262-progress.py'))
        progress = importlib.util.module_from_spec(spec); spec.loader.exec_module(progress)
        def measurement(identifier, recorded, passed, protocol='structured'):
            return {'id':identifier, 'label':identifier, 'reference_only':False, 'recorded_utc':recorded,
                    'series':{'protocol':protocol,'timeout':90}, 'variants':4, 'statuses':{'pass':passed}}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            git = lambda *args: subprocess.run(['git', '-c', 'user.name=t', '-c', 'user.email=t@example.com',
                *args], cwd=root, check=True, capture_output=True, text=True).stdout.strip()
            progress.ROOT = root; progress.LEDGER = root / 'tests/ledger.json'
            progress.MEASUREMENTS = root / 'tests/progress'
            progress.LEDGER.parent.mkdir()
            git('init', '-q')
            progress.LEDGER.write_text(json.dumps({'schema':1, 'measurements':[
                measurement('frozen', '2026-01-01T00:00:00+00:00', 1, 'legacy')]}))
            git('add', '.'); git('commit', '-qm', 'frozen')
            frozen_commit = git('rev-parse', 'HEAD')
            progress.MEASUREMENTS.mkdir()
            # Recording order, not file names, orders the series.
            for identifier, recorded, passed in [('b-later', '2026-01-03T00:00:00+00:00', 3),
                                                 ('a-earlier', '2026-01-02T00:00:00+00:00', 2)]:
                (progress.MEASUREMENTS / f'{identifier}.json').write_text(
                    json.dumps(measurement(identifier, recorded, passed)))
            git('add', '.'); git('commit', '-qm', 'parallel')
            parallel_commit = git('rev-parse', 'HEAD')
            progress.chart(root / 'chart.svg')
            rendered = json.loads((root / 'chart.json').read_text())
            self.assertEqual([row['id'] for row in rendered], ['frozen', 'a-earlier', 'b-later'])
            self.assertEqual([row['introducing_commit'] for row in rendered],
                             [frozen_commit, parallel_commit, parallel_commit])

    def test_cluster_signatures_drop_test_specific_values_and_find_recorded_outcomes(self):
        spec = importlib.util.spec_from_file_location('clusters', Path(__file__).with_name('test262-clusters.py'))
        clusters = importlib.util.module_from_spec(spec); spec.loader.exec_module(clusters)
        def failure(error_type, message):
            return {'status':'runtime-failure', 'outcome':{'protocol':1, 'error_type':error_type, 'message':message}}
        first = failure('Test262Error', 'length is 1 Expected SameValue(«2», «1») to be true (Testing with Int8Array.)')
        second = failure('Test262Error', 'other text Expected SameValue(«"a"», «undefined») to be true')
        self.assertEqual(clusters.signature(first), clusters.signature(second))
        self.assertEqual(clusters.signature(failure('ReferenceError', 'Temporal')),
                         'runtime-failure: ReferenceError: Temporal')
        self.assertEqual(clusters.signature({'status':'runtime-failure', 'outcome':{'protocol':1, 'error_type':None}}),
                         'runtime-failure: non-error value: no message recorded')
        # An individual retry has no batch outcome; its last process reports it.
        retried = {'status':'unsupported-compiler', 'processes':[{'stdout':json.dumps({'protocol':1,
            'status':'error', 'diagnostic':'unsupported JavaScript lowering: eval at line 3, col 9'})}]}
        self.assertEqual(clusters.signature(retried), 'unsupported-compiler: unsupported JavaScript lowering: eval')
        crash = {'status':'compiler-crash', 'processes':[{'stdout':'', 'stderr':
            "thread 'main' (7) panicked at /registry/regress-0.10.5/src/codepointset.rs:141:17:\nassertion failed\n"}]}
        self.assertEqual(clusters.signature(crash), 'compiler-crash: codepointset.rs: assertion failed')
        trap = {'status':'runtime-crash', 'outcome':{'protocol':1, 'diagnostic':
            'wasm backtrace:\n 0: 0x1 - <unknown>!fs_test_case_3\n 1: 0x2 - <unknown>!init'}}
        self.assertEqual(clusters.signature(trap), 'runtime-crash: trap in unknown frame')
        trap['outcome']['diagnostic'] = 'wasm backtrace:\n 0: 0x1 - <unknown>!array_set_length\n 1: 0x2 - <unknown>!init'
        self.assertEqual(clusters.signature(trap), 'runtime-crash: trap in array_set_length')
        self.assertEqual(clusters.signature({'status':'timeout', 'processes':[{'stdout':json.dumps(
            {'protocol':1, 'status':'pass'})}]}), 'timeout')

    def test_adapter_fingerprint_ignores_scheduling_but_tracks_semantics(self):
        source = Path(r.__file__).read_text()
        self.assertEqual(r.adapter_hash(source), r.adapter_hash(source.replace("default=['offscript'])", "default=['quickjs'])")))
        self.assertNotEqual(r.adapter_hash(source), r.adapter_hash(source.replace("return 'fail-async'", "return 'pass'")))


class PerfGateTests(unittest.TestCase):
    def test_driver_replaces_the_timed_runner_with_fixed_iterations(self):
        for name in gate.ITERATIONS:
            source = (gate.ROOT / 'vendor/javascript-zoo/bench' / f'{name}.js').read_text()
            program = gate.driver(source, 7)
            start = source.rindex('BenchmarkSuite.RunSuites(')
            self.assertTrue(program.startswith(source[:start]), name)
            tail = program[start:]
            self.assertNotIn('RunSuites', tail)
            self.assertIn('BenchmarkSuite.ResetRNG();', tail)
            self.assertIn('__fsRun < 7;', tail)
            self.assertIn(gate.DRIVER_DONE, tail)
        self.assertEqual(set(gate.ITERATIONS), set(gate.zoo.BENCHMARKS))

    def test_cpu_lists_are_counted(self):
        self.assertEqual([gate.cpu_count(cpus) for cpus in ('2,3', '6', '4-7', '0,2-3')], [2, 1, 4, 3])

    def test_instruction_counts_are_parsed_or_rejected(self):
        self.assertEqual(gate.parse_instructions('# started\n\n1234567,,instructions:u,1000,100.00,,\n'), 1234567)
        self.assertIsNone(gate.parse_instructions('<not supported>,,instructions:u,0,100.00,,\n'))
        self.assertIsNone(gate.parse_instructions('<not counted>,,instructions:u,0,0.00,,\n'))
        self.assertIsNone(gate.parse_instructions(''))

    def test_missing_or_blocked_perf_fails_clearly(self):
        with patch.object(gate.shutil, 'which', return_value=None):
            with self.assertRaises(SystemExit) as raised:
                gate.require_perf('0')
        self.assertIn('perf is required', str(raised.exception))
        blocked = subprocess.CompletedProcess([], 255, '', 'Access to performance monitoring is limited')
        with patch.object(gate.shutil, 'which', return_value='/usr/bin/perf'), \
             patch.object(gate, 'perf_stat', return_value=(blocked, None)):
            with self.assertRaises(SystemExit) as raised:
                gate.require_perf('0')
        self.assertIn('perf_event_paranoid', str(raised.exception))

    def test_string_append_scaling_guard(self):
        program = gate.append_driver(1234)
        self.assertIn("i < 1234; i++) s += 'x'", program)
        self.assertIn(gate.DRIVER_DONE, program)
        budgets = {'instructions': 0.03, 'score': 0.15, 'identical_score': 0.15, 'compile': 0.2, 'size': 0.02,
                   'scaling': 4.5}
        def row(scaling):
            rows = gate.compare({'metrics': {}}, {'string-append': {'scaling': scaling}}, budgets)
            return {row[0]: row for row in rows}['string-append.scaling']
        self.assertFalse(row(4.1)[-1])  # linear, with measurement noise
        self.assertTrue(row(16.2)[-1])  # quadratic
        self.assertTrue(row(float('inf'))[-1])  # a run failed or timed out
        self.assertAlmostEqual(row(4.4)[3], 0.1)
        # Each size gets one cold compile followed by two measured runs.
        samples = [9000, 100, 100, 8000, 1100, 1100, 7000, 4300, 4300]
        with tempfile.TemporaryDirectory() as directory, \
             patch.object(gate, 'compile_program'), \
             patch.object(gate, 'run_driver', side_effect=samples):
            measured = gate.append_scaling('offscript', Path(directory), '0', 10, 2, {})
        self.assertEqual(measured['scaling'], 4.2)
        with tempfile.TemporaryDirectory() as directory, \
             patch.object(gate, 'compile_program'), \
             patch.object(gate, 'run_driver', side_effect=subprocess.TimeoutExpired('offscript', 1)):
            self.assertEqual(gate.append_scaling('offscript', Path(directory), '0', 10, 1, {})['scaling'], float('inf'))

    def test_instructions_gate_tightly_and_scores_loosely(self):
        budgets = {'instructions': 0.03, 'score': 0.15, 'identical_score': 0.15, 'compile': 0.2, 'size': 0.02,
                   'faults': 0.05, 'rss': 0.05}
        old = {'instructions': 1000, 'score': 100, 'compile_seconds': 1.0, 'wasm_bytes': 100, 'wasm_sha256': 'a'}
        baseline = {'metrics': {'richards': old}}
        def rows(**changes):
            entry = dict(old, compile_instructions=50, wasm_sha256='b', **changes)
            return {row[0]: row for row in gate.compare(baseline, {'richards': entry}, budgets)}
        result = rows(instructions=1040, score=90)
        self.assertTrue(result['richards.instructions'][-1])
        self.assertFalse(result['richards.score'][-1])
        self.assertNotIn('richards.compile_instructions', result)  # absent from the older recording
        self.assertFalse(rows(instructions=1020)['richards.instructions'][-1])
        self.assertTrue(rows(score=80)['richards.score'][-1])
        self.assertFalse(rows(instructions=900)['richards.instructions'][-1])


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
                engines = [('offscript', r.ROOT / 'target/release/offscript')]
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
