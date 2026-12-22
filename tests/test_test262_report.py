import hashlib
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch


SCRIPT = Path(__file__).resolve().parents[1] / 'scripts/test262-report.py'
SPEC = importlib.util.spec_from_file_location('test262_report', SCRIPT)
test262_report = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(test262_report)
RUNNER_SCRIPT = SCRIPT.with_name('test262.py')
sys.path.insert(0, str(RUNNER_SCRIPT.parent))
RUNNER_SPEC = importlib.util.spec_from_file_location('test262_runner', RUNNER_SCRIPT)
test262_runner = importlib.util.module_from_spec(RUNNER_SPEC)
RUNNER_SPEC.loader.exec_module(test262_runner)
PROGRESS_SCRIPT = SCRIPT.with_name('test262-progress.py')
PROGRESS_SPEC = importlib.util.spec_from_file_location('test262_progress', PROGRESS_SCRIPT)
test262_progress = importlib.util.module_from_spec(PROGRESS_SPEC)
PROGRESS_SPEC.loader.exec_module(test262_progress)


def digest(data):
    return hashlib.sha256(data).hexdigest()


class DetachHookAdapterTests(unittest.TestCase):
    def test_actual_pinned_detach_helper_is_allowed_without_relaxing_test_source(self):
        helper_path = Path(test262_runner.SUITE) / 'harness' / 'detachArrayBuffer.js'
        if not helper_path.is_file():
            self.skipTest('pinned Test262 suite is not extracted')
        entry = {'flags': [], 'negative': None, 'includes': ['detachArrayBuffer.js']}
        helper = helper_path.read_text()
        self.assertIsNone(test262_runner.adapter_blocker(entry, '', helper, 'offscript', structured=True))
        self.assertIn('aliases', test262_runner.adapter_blocker(
            entry, 'let detach = $262.detachArrayBuffer; detach(buffer, key);', helper, 'offscript', structured=True))
        self.assertIn('detach-key', test262_runner.adapter_blocker(
            entry, '$262.detachArrayBuffer(buffer, key);', helper, 'offscript', structured=True))

    def test_helper_is_detected_in_assembled_harness_before_later_includes(self):
        helper_path = Path(test262_runner.SUITE) / 'harness' / 'detachArrayBuffer.js'
        if not helper_path.is_file():
            self.skipTest('pinned Test262 suite is not extracted')
        with tempfile.TemporaryDirectory() as temporary:
            harness_dir = Path(temporary) / 'harness'
            harness_dir.mkdir()
            (harness_dir / 'assert.js').write_text('/* assert */')
            (harness_dir / 'sta.js').write_text('/* sta */')
            (harness_dir / 'detachArrayBuffer.js').write_bytes(helper_path.read_bytes())
            (harness_dir / 'later.js').write_text('/* later helper */')
            entry = {'flags': [], 'negative': None,
                     'includes': ['detachArrayBuffer.js', 'later.js']}
            assembled = test262_runner.harness_source(Path(temporary), entry)
            self.assertIn('/* later helper */', assembled)
            self.assertIsNone(test262_runner.adapter_blocker(
                entry, '', assembled, 'offscript', structured=True))

    def test_pinned_helper_text_participates_in_adapter_hash(self):
        source = RUNNER_SCRIPT.read_text()
        changed = source.replace(
            'No method available to detach an ArrayBuffer',
            'No detach operation is available', 1)
        self.assertNotEqual(test262_runner.adapter_hash(source),
                            test262_runner.adapter_hash(changed))


class ProgressBootstrapProvenanceTests(unittest.TestCase):
    def test_corrupt_bootstrap_snapshot_is_rejected_but_legacy_report_is_allowed(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            bootstrap = directory / 'test262-bootstrap.js'
            bootstrap.write_bytes(b'corrupted bootstrap')
            report = {
                'settings': {'output': '/old/run'},
                'hashes': {'/old/run/test262-bootstrap.js': digest(b'expected bootstrap')},
                'adapter_bootstrap_sha256': digest(b'expected bootstrap'),
            }
            with self.assertRaisesRegex(ValueError, 'changed report input'):
                test262_progress.verify_adapter_bootstrap(report, directory)
            test262_progress.verify_adapter_bootstrap({'hashes': {}}, directory)

    def test_only_unkeyed_detachment_hook_is_supported(self):
        entry = {'flags': [], 'negative': None}
        self.assertIsNone(test262_runner.adapter_blocker(
            entry, '$262.detachArrayBuffer(buffer);', '', 'offscript', structured=True))
        self.assertIn('detach-key', test262_runner.adapter_blocker(
            entry, '$262.detachArrayBuffer(buffer, key);', '', 'offscript', structured=True))
        self.assertIn('aliases', test262_runner.adapter_blocker(
            entry, 'let detach = $262.detachArrayBuffer; detach(buffer, key);', '', 'offscript', structured=True))
        self.assertIn('complex', test262_runner.adapter_blocker(
            entry, '$262.detachArrayBuffer(getBuffer());', '', 'offscript', structured=True))

    def test_reuse_rejects_an_old_bootstrap_even_when_its_snapshot_hash_matches(self):
        with tempfile.TemporaryDirectory() as temporary:
            previous = Path(temporary)
            runner = RUNNER_SCRIPT.read_bytes()
            old_bootstrap = RUNNER_SCRIPT.with_name('test262-bootstrap.js').read_bytes() + b'\n// old semantics\n'
            (previous / 'runner.py').write_bytes(runner)
            (previous / 'test262-bootstrap.js').write_bytes(old_bootstrap)
            settings = {'output': str(previous), 'timeout': 90, 'adapter': 'structured'}
            report = {
                'settings': settings,
                'hashes': {
                    str(previous / 'runner.py'): digest(runner),
                    str(previous / 'test262-bootstrap.js'): digest(old_bootstrap),
                },
                'adapter_sha256': test262_runner.adapter_hash(runner.decode(), old_bootstrap),
            }
            (previous / 'report.json').write_text(json.dumps(report))
            with self.assertRaisesRegex(ValueError, 'different adapter implementation'):
                list(test262_runner.iter_reuse_results(
                    previous, [], [], {}, 90, {}, adapter='structured', current_harness={}))


class ReportFixture:
    def __init__(self, root):
        self.root = Path(root)
        self.manifest = self.root / 'manifest'
        self.manifest.mkdir()
        self.shards_root = self.root / 'shards'
        self.shards_root.mkdir()
        self.pin = {
            'revision': 'abc123',
            'archive_sha256': 'archive-hash',
            'monkeyYaml_sha256': 'yaml-hash',
            'parseTestRecord_sha256': 'parser-hash',
        }
        self.adapter = 'adapter-hash'
        self.harness = {'assert.js': 'assert-hash'}
        self.binary = self.root / 'offscript'
        self.binary.write_bytes(b'one shared profile binary')
        self.binary_hash = digest(self.binary.read_bytes())
        self.provenance = self.root / 'provenance.json'
        self.provenance.write_text(json.dumps({
            'source_revision': 'source-commit',
            'binary_sha256': self.binary_hash,
            'profile': 'test262',
            'rust_toolchain': '1.100.0',
        }))
        self.entries = self.make_entries()
        self.write_manifest()
        self.shard_dirs = [self.write_shard(index) for index in range(2)]

    @staticmethod
    def make_entries():
        entries = []
        counts = [0, 0]
        candidate = 0
        while min(counts) < 2:
            path = f'language/sample-{candidate}.js'
            bucket = test262_report.variant_shard(path, 2)
            if counts[bucket] < 2:
                entries.append({
                    'path': path,
                    'sha256': digest(path.encode()),
                    'category': 'language/sample',
                    'scope': 'core',
                    'flags': [],
                    'features': [],
                    'negative': None,
                    'variants': ['sloppy'],
                })
                counts[bucket] += 1
            candidate += 1
        return sorted(entries, key=lambda item: item['path'])

    def write_snapshot(self, directory, output, name, data):
        path = directory / name
        if name.endswith('.json'):
            path.write_text(json.dumps(data, sort_keys=True) + '\n')
        else:
            path.write_bytes(data)
        return f'{output}/{name}', digest(path.read_bytes())

    def write_manifest(self):
        settings = {
            'output': '/old/run/test262-manifest',
            'inventory_only': True,
            'engines': ['offscript'],
            'adapter': 'structured',
            'scopes': ['core'],
            'sample_per_group': 1,
            'seed': 'seed-v1',
            'timeout': 90.0,
            'group': [],
            'path': [],
            'jobs': 2,
        }
        hashes = {}
        for name, content in [
            ('runner.py', b'runner-v1'),
            ('test262-bootstrap.js', b'bootstrap-v1'),
            ('pin.json', json.dumps(self.pin, sort_keys=True).encode() + b'\n'),
            ('test262_groups.py', b'groups-v1'),
            ('inventory.jsonl', b'{"path":"sample"}\n'),
            ('selection.json', json.dumps(self.entries, sort_keys=True).encode() + b'\n'),
        ]:
            (self.manifest / name).write_bytes(content)
            hashes[f"{settings['output']}/{name}"] = digest(content)
        report = {
            'complete': True,
            'pin': self.pin,
            'settings': settings,
            'hashes': hashes,
            'adapter_sha256': self.adapter,
            'adapter_bootstrap_sha256': digest(b'bootstrap-v1'),
            'harness_hashes': self.harness,
            'selected_files': len(self.entries),
            'selected_variants_per_engine': len(self.entries),
            'inventory_metadata_errors': [],
        }
        (self.manifest / 'report.json').write_text(json.dumps(report))

    def write_shard(self, index):
        directory = self.shards_root / f'shard-{index}'
        directory.mkdir()
        output = f'/old/run/shard-{index}'
        selection = [entry for entry in self.entries
                     if test262_report.variant_shard(entry['path'], 2) == index]
        rows = [{
            'path': entry['path'],
            'mode': mode,
            'engine': 'offscript',
            'source_sha256': entry['sha256'],
            'scope': entry['scope'],
            'negative': entry['negative'],
            'status': 'pass',
        } for entry in selection for mode in entry['variants']]
        results = b''.join(json.dumps(row, sort_keys=True).encode() + b'\n' for row in rows)
        (directory / 'results.jsonl').write_bytes(results)
        hashes = {}
        for name, content in [
            ('runner.py', b'runner-v1'),
            ('test262-bootstrap.js', b'bootstrap-v1'),
            ('pin.json', json.dumps(self.pin, sort_keys=True).encode() + b'\n'),
            ('test262_groups.py', b'groups-v1'),
            ('selection.json', json.dumps(selection, sort_keys=True).encode() + b'\n'),
        ]:
            (directory / name).write_bytes(content)
            hashes[f'{output}/{name}'] = digest(content)
        hashes[f'{output}/inventory.jsonl'] = digest(b'{"path":"sample"}\n')
        hashes['/old/run/bin/offscript'] = self.binary_hash
        report = {
            'complete': True,
            'pin': self.pin,
            'settings': {
                'output': output,
                'inventory_only': False,
                'engines': ['offscript'],
                'adapter': 'structured',
                'scopes': ['core'],
                'sample_per_group': 1,
                'seed': 'seed-v1',
                'timeout': 90.0,
                'group': [],
                'path': [],
                'jobs': 2,
                'shard_count': 2,
                'shard_index': index,
                'offscript': '/old/run/bin/offscript',
            },
            'hashes': hashes,
            'adapter_sha256': self.adapter,
            'adapter_bootstrap_sha256': digest(b'bootstrap-v1'),
            'harness_hashes': self.harness,
            'selected_files': len(selection),
            'selected_variants_per_engine': len(rows),
            'results_sha256': digest(results),
            'engines': {'offscript': {
                'variants': len(rows),
                'statuses': {'pass': len(rows)},
            }},
        }
        (directory / 'report.json').write_text(json.dumps(report))
        return directory

    def aggregate(self, shards=None):
        output = self.root / 'aggregate.json'
        markdown = self.root / 'aggregate.md'
        report = test262_report.aggregate(
            self.manifest,
            self.shard_dirs if shards is None else shards,
            self.provenance,
            self.binary,
            'source-commit',
            2,
            output,
            markdown,
        )
        return report, markdown.read_text()


class Test262ReportTests(unittest.TestCase):
    def test_complete_shards_are_aggregated_and_relocated_snapshots_verified(self):
        with tempfile.TemporaryDirectory() as temporary:
            fixture = ReportFixture(temporary)
            report, markdown = fixture.aggregate()
            self.assertTrue(report['complete'])
            self.assertEqual(report['expected_variants'], 4)
            self.assertEqual(report['observed_variants'], 4)
            self.assertEqual(report['statuses'], {'pass': 4})
            self.assertIn('COMPLETE', markdown)

    def test_zero_sampling_labels_only_selected_tests_when_manifest_is_scoped(self):
        with tempfile.TemporaryDirectory() as temporary:
            fixture = ReportFixture(temporary)
            manifest_report_path = fixture.manifest / 'report.json'
            manifest_report = json.loads(manifest_report_path.read_text())
            manifest_report['settings']['path'] = ['test/language/selected']
            manifest_report['settings']['sample_per_group'] = 0
            manifest_report_path.write_text(json.dumps(manifest_report))

            _, markdown = fixture.aggregate()

            self.assertIn('**Selection:** all selected tests (no sampling).', markdown)
            self.assertNotIn('full pinned inventory', markdown)

    def test_missing_shard_is_incomplete_and_missing_variants_are_not_passes(self):
        with tempfile.TemporaryDirectory() as temporary:
            fixture = ReportFixture(temporary)
            only_one = [fixture.shard_dirs[0]]
            report, markdown = fixture.aggregate(only_one)
            self.assertFalse(report['complete'])
            self.assertEqual(report['missing_shards'], [1])
            self.assertEqual(report['observed_variants'], 2)
            self.assertEqual(report['missing_variants'], 2)
            self.assertIn('INCOMPLETE', markdown)


class PreparedManifestTests(unittest.TestCase):
    def make_manifest(self, root):
        root = Path(root)
        groups_path = RUNNER_SCRIPT.with_name('test262_groups.py')
        snapshots = {
            'runner.py': RUNNER_SCRIPT.read_bytes(),
            'test262-bootstrap.js': RUNNER_SCRIPT.with_name('test262-bootstrap.js').read_bytes(),
            'pin.json': test262_runner.PIN_PATH.read_bytes(),
            'test262_groups.py': groups_path.read_bytes(),
            'inventory.jsonl': b'{"path":"language/example.js"}\n',
        }
        selection = [{
            'path': 'language/example.js', 'sha256': digest(b'example'),
            'category': 'language/example', 'scope': 'core', 'flags': [],
            'features': [], 'includes': [], 'negative': None,
            'variants': ['sloppy'], 'work_group': 'other',
        }]
        (root / 'selection.json').write_text(json.dumps(selection, sort_keys=True) + '\n')
        hashes = {}
        for name, content in snapshots.items():
            (root / name).write_bytes(content)
            hashes[str(root / name)] = digest(content)
        hashes[str(root / 'selection.json')] = digest((root / 'selection.json').read_bytes())
        settings = {
            'inventory_only': True, 'engines': ['offscript'], 'adapter': 'structured',
            'scopes': ['core'], 'sample_per_group': 1, 'seed': 'seed-v1',
            'timeout': 90.0, 'group': [], 'path': [], 'jobs': 2,
            'shard_count': 1, 'shard_index': 0,
        }
        report = {
            'complete': True, 'pin': test262_runner.PIN, 'settings': settings,
            'hashes': hashes, 'adapter_sha256': test262_runner.adapter_hash(
                RUNNER_SCRIPT.read_text(), snapshots['test262-bootstrap.js']),
            'adapter_bootstrap_sha256': digest(snapshots['test262-bootstrap.js']),
            'inventory_files': 1, 'inventory_scopes': {'core': 1},
            'inventory_metadata_errors': [], 'selected_files': 1,
            'selected_variants_per_engine': 1,
        }
        (root / 'report.json').write_text(json.dumps(report))
        return settings

    def test_prepared_manifest_loads_without_metadata_inventory(self):
        with tempfile.TemporaryDirectory() as temporary:
            settings = self.make_manifest(temporary)
            args = type('Args', (), settings)()
            report, selection = test262_runner.load_prepared_manifest(temporary, args)
            self.assertTrue(report['complete'])
            self.assertEqual([entry['path'] for entry in selection], ['language/example.js'])

    def test_prepared_manifest_rejects_corrupt_inventory_and_setting_mismatch(self):
        with tempfile.TemporaryDirectory() as temporary:
            settings = self.make_manifest(temporary)
            args = type('Args', (), settings)()
            (Path(temporary) / 'inventory.jsonl').write_text('corrupt')
            with self.assertRaisesRegex(ValueError, 'inventory.jsonl checksum mismatch'):
                test262_runner.load_prepared_manifest(temporary, args)

    def test_prepared_manifest_rejects_changed_bootstrap_snapshot(self):
        with tempfile.TemporaryDirectory() as temporary:
            settings = self.make_manifest(temporary)
            (Path(temporary) / 'test262-bootstrap.js').write_bytes(b'old bootstrap')
            args = type('Args', (), settings)()
            with self.assertRaisesRegex(ValueError, 'test262-bootstrap.js checksum mismatch'):
                test262_runner.load_prepared_manifest(temporary, args)
        with tempfile.TemporaryDirectory() as temporary:
            settings = self.make_manifest(temporary)
            args = type('Args', (), {**settings, 'seed': 'other-seed'})()
            with self.assertRaisesRegex(ValueError, 'setting mismatch for seed'):
                test262_runner.load_prepared_manifest(temporary, args)
        with tempfile.TemporaryDirectory() as temporary:
            settings = self.make_manifest(temporary)
            report_path = Path(temporary) / 'report.json'
            report = json.loads(report_path.read_text())
            report['settings']['shard_count'] = 2
            report_path.write_text(json.dumps(report))
            args = type('Args', (), settings)()
            with self.assertRaisesRegex(ValueError, 'complete unsharded selection'):
                test262_runner.load_prepared_manifest(temporary, args)

    def test_selected_source_hash_is_checked(self):
        with tempfile.TemporaryDirectory() as temporary:
            suite = Path(temporary) / 'suite'
            source = suite / 'test' / 'language' / 'example.js'
            source.parent.mkdir(parents=True)
            source.write_bytes(b'example')
            entry = {'path': 'language/example.js', 'sha256': digest(b'example')}
            test262_runner.verify_selected_sources(suite, [entry])
            source.write_bytes(b'tampered')
            with self.assertRaisesRegex(ValueError, 'source checksum mismatch'):
                test262_runner.verify_selected_sources(suite, [entry])


class Test262ReportIntegrityTests(unittest.TestCase):
    def test_changed_shard_bootstrap_is_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            fixture = ReportFixture(temporary)
            (fixture.shard_dirs[0] / 'test262-bootstrap.js').write_bytes(b'changed bootstrap')
            report, _ = fixture.aggregate()
            self.assertFalse(report['complete'])
            self.assertEqual(report['missing_shards'], [0])
            self.assertTrue(any('test262-bootstrap.js checksum mismatch' in error for error in report['errors']))

    def test_corrupt_completed_results_are_rejected_as_a_missing_shard(self):
        with tempfile.TemporaryDirectory() as temporary:
            fixture = ReportFixture(temporary)
            shard = fixture.shard_dirs[0]
            with (shard / 'results.jsonl').open('ab') as output:
                output.write(b'{corrupt}\n')
            report, _ = fixture.aggregate()
            self.assertFalse(report['complete'])
            self.assertEqual(report['missing_shards'], [0])
            self.assertTrue(any('checksum mismatch' in error for error in report['errors']))

    def test_comparison_rejects_changed_archive_digest_and_harness(self):
        base = {
            'complete': True,
            'test262_revision': 'pin-revision',
            'archive_sha256': 'archive-a',
            'selection_sha256': 'selection',
            'adapter_sha256': 'adapter',
            'harness_hashes': {'assert.js': 'harness-a'},
            'timeout': 90,
            'scopes': ['core'],
            'sample_per_group': 1,
            'seed': 'seed',
            'statuses': {'pass': 1},
        }
        baseline = dict(base)
        self.assertTrue(test262_report.compare_reports(base, baseline)['comparable'])
        for field, changed in [('archive_sha256', 'archive-b'),
                               ('adapter_bootstrap_sha256', 'bootstrap-b'),
                               ('harness_hashes', {'assert.js': 'harness-b'})]:
            current = dict(base)
            current[field] = changed
            comparison = test262_report.compare_reports(current, baseline)
            self.assertFalse(comparison['comparable'])
            self.assertIn(field, comparison['reason'])

    def test_manifest_cannot_claim_quickjs_rows_are_offscript(self):
        with tempfile.TemporaryDirectory() as temporary:
            fixture = ReportFixture(temporary)
            report_path = fixture.manifest / 'report.json'
            report = json.loads(report_path.read_text())
            report['settings']['engines'] = ['quickjs']
            report_path.write_text(json.dumps(report))
            with self.assertRaisesRegex(ValueError, 'Offscript only'):
                test262_report.validate_manifest(fixture.manifest)

    def test_file_all_pass_count_scales_by_variant_rows(self):
        selection = [
            {'path': f'language/many-{index}.js', 'variants': ['sloppy', 'strict']}
            for index in range(5000)
        ]
        observed = {
            (entry['path'], mode): {'status': 'pass'}
            for entry in selection for mode in entry['variants']
        }
        self.assertEqual(
            test262_report.count_files_with_all_pass(observed, selection), 5000)
        observed[(selection[17]['path'], 'strict')] = {'status': 'runtime-failure'}
        self.assertEqual(
            test262_report.count_files_with_all_pass(observed, selection), 4999)


class Test262CacheRunnerTests(unittest.TestCase):
    def test_cache_is_off_by_default_even_if_internal_vars_are_inherited(self):
        inherited = {
            'OFFSCRIPT_TEST262_CACHE_DIR': '/untrusted/cache',
            'OFFSCRIPT_TEST262_CACHE_PARENT': '/untrusted',
            'OFFSCRIPT_TEST262_CACHE_FAILURE': 'spoofed',
        }
        with test262_runner.wasmtime_cache_environment(inherited, False) as env:
            self.assertNotIn('OFFSCRIPT_TEST262_CACHE_DIR', env)
            self.assertNotIn('OFFSCRIPT_TEST262_CACHE_PARENT', env)
            self.assertNotIn('OFFSCRIPT_TEST262_CACHE_FAILURE', env)

    def test_opt_in_cache_is_private_temporary_and_removed_on_exit(self):
        with tempfile.TemporaryDirectory() as parent:
            with patch.dict(os.environ, {'RUNNER_TEMP': parent}):
                with test262_runner.wasmtime_cache_environment({}, True) as env:
                    cache = Path(env['OFFSCRIPT_TEST262_CACHE_DIR'])
                    trusted_parent = Path(env['OFFSCRIPT_TEST262_CACHE_PARENT'])
                    self.assertEqual(trusted_parent.parent, Path(parent).resolve())
                    self.assertEqual(cache.parent, trusted_parent)
                    self.assertEqual(trusted_parent.stat().st_mode & 0o777, 0o700)
                    self.assertTrue(cache.name.startswith('offscript-test262-cache-'))
                    self.assertEqual(cache.stat().st_mode & 0o777, 0o700)
                    self.assertEqual(list(cache.iterdir()), [])
                self.assertFalse(cache.exists())

    def test_cache_directory_setup_failure_falls_back_to_uncached_environment(self):
        with tempfile.TemporaryDirectory() as temporary:
            invalid_parent = Path(temporary) / 'missing'
            with patch.dict(os.environ, {'RUNNER_TEMP': str(invalid_parent)}):
                with test262_runner.wasmtime_cache_environment({}, True) as env:
                    self.assertNotIn('OFFSCRIPT_TEST262_CACHE_DIR', env)
                    self.assertNotIn('OFFSCRIPT_TEST262_CACHE_PARENT', env)
                    self.assertEqual(
                        env['OFFSCRIPT_TEST262_CACHE_FAILURE'],
                        'runner could not create private cache directory')


if __name__ == '__main__':
    unittest.main()
