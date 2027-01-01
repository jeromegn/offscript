"""Offline checks for the published charts. Run with python3 bench/test_report.py."""
import io
import json
import re
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from statistics import median

if __package__:
    from . import report
else:
    import report


def summary(path):
    output = io.StringIO()
    with redirect_stdout(output):
        report.report(path)
    return output.getvalue().replace(',', '')


class ReportTests(unittest.TestCase):
    def test_type_hints_chart_matches_recorded_samples(self):
        recording = json.loads(report.TYPE_HINTS.read_text())
        site = (Path(__file__).resolve().parents[1] / 'site/index.html').read_text()
        section = site.split('id="typescript"', 1)[1].split('</section>', 1)[0]
        order = ['typescript', 'typescript_without_hints', 'javascript']
        times = [median(recording['samples_ms'][key]) for key in order]
        self.assertEqual(re.findall(r'--v:(\d+)', section), list(map(str, times)))
        self.assertEqual(re.findall(r'class="v">(\d+) ms', section), list(map(str, times)))
        # Compare the same checked source under the two compiler settings.
        self.assertIn('--no-type-hints', section)
        text = re.sub(r'<[^>]+>', ' ', section)
        self.assertIn(f'{1 - times[0] / times[1]:.0%} less time', ' '.join(text.split()))

    def test_site_charts_match_recorded_samples(self):
        site = (Path(__file__).resolve().parents[1] / 'site/index.html').read_text()
        section = site.split('id="benchmarks"', 1)[1].split('</main>', 1)[0]
        charts = re.findall(r'<article\b[^>]*\bid="([^"]+)"[^>]*>(.*?)</article>', section, re.S)
        tables = {name: summary(path) for name, path in report.SUITES.items()}
        ssr = tables['ssr']
        expected = {
            'http-ssr': re.findall(r'(?:First response|First 250 ms [^:]+|SSR \w+): ([\d.]+)', ssr),
            'http-standalone': re.findall(r'(\d+) req/s', tables['standalone']),
            'http-hono': re.findall(r'Hono /\w+: (\d+) req/s', ssr),
            'javascript': re.findall(r'([\d.]+)×', tables['zoo'] + tables['fixed']),
            'wasm-engines': re.findall(r'([\d.]+)(?=×| ms| MiB)', tables['wasm']),
            'executable-size': re.findall(r'([\d.]+) MiB', tables['sizes']),
            'sandbox-memory': re.findall(r'→ ([\d.]+) MiB', tables['tenants']),
        }
        self.assertCountEqual([name for name, _ in charts], expected.keys())
        for name, article in charts:
            with self.subTest(chart=name):
                self.assertCountEqual(re.findall(r'--v:([\d.]+)', article), expected[name])
        self.assertIn('17 shared', tables['zoo'])
        self.assertIn('39 shared', tables['fixed'])

    def test_hero_results_match_recorded_samples(self):
        # The first screen repeats four results. Keep them equal to the charts.
        site = (Path(__file__).resolve().parents[1] / 'site/index.html').read_text()
        band = site.split('class="facts"', 1)[1].split('</ul>', 1)[0]
        links = re.findall(r'class="fact" href="#([^"]+)"', band)
        self.assertEqual(links, ['ecosystem', 'sandbox-memory', 'http-ssr', 'executable-size'])
        for target in links:
            self.assertEqual(site.count(f' id="{target}"'), 1, target)
        text = ' '.join(re.sub(r'<[^>]+>', ' ', band).replace('&nbsp;', ' ').split())
        tables = {name: summary(report.SUITES[name]) for name in ('ssr', 'tenants', 'wasm', 'sizes')}

        passed, missed = (int(re.search(rf'\.meter \.{name}\{{flex:(\d+)', site)[1]) for name in ('ok', 'no'))
        self.assertIn(f'{passed / (passed + missed):.2%} {passed:,} of {passed + missed:,} test variants', text)

        rss = {engine: (round(float(total)), per) for engine, total, per in re.findall(
            r'Event processing (\w+): RSS [\d.]+ → ([\d.]+) MiB.*? ([\d.]+) MiB per additional', tables['tenants'])}
        self.assertIn(f'+{rss["offscript"][1]} MiB {rss["offscript"][0]} MiB for 100 isolated stores', text)
        self.assertIn(f'{rss["bun"][0]} MiB in Bun, {rss["node"][0]} MiB in Node.js', text)

        rate = {arm: int(value) for arm, value in re.findall(r'SSR (\w+): (\d+) req/s', tables['ssr'])}
        first = re.search(r'SSR tiered:.*?First response: ([\d.]+) ms', tables['ssr'], re.S)[1]
        self.assertIn(f'{rate["tiered"]:,} req/s Within 2% of Node.js', text)
        self.assertLessEqual(1 - rate['tiered'] / rate['node'], 0.02)
        self.assertIn(f'First response {first} ms from a cold start', text)
        javy = re.search(r'compiled: ([\d.]+)×', tables['wasm'])[1]
        self.assertIn(f'Precompiled, {javy}× Javy', text)

        hello = re.search(r'Executable hello: ([\d.]+) MiB', tables['sizes'])[1]
        self.assertIn(f'{hello} MiB One static binary for a TypeScript greeting', text)

    def test_executable_size_labels(self):
        sizes = json.loads(report.SUITES['sizes'].read_text())['executable_bytes']
        site = (Path(__file__).resolve().parents[1] / 'site/index.html').read_text()
        article = site.split('id="executable-size"', 1)[1].split('</article>', 1)[0]
        rows = re.findall(r'data-d="(.*?)"><span class="l">(.*?)</span>.*?--v:([\d.]+).*?class="v">(.*?)</span>', article)
        expected = []
        for key, label in [('hello', 'TypeScript greeting'), ('http', 'Plaintext and JSON server'),
                           ('catalog', 'Hono and Preact catalog'), ('node', 'CLI with Node.js APIs')]:
            mib = f'{sizes[key] / 2**20:.1f}'
            expected.append((f'{sizes[key]:,} bytes', label, mib, f'{mib} MiB'))
        self.assertEqual(rows, expected)

    def test_standalone_rates_latency_and_memory(self):
        site = (Path(__file__).resolve().parents[1] / 'site/index.html').read_text()
        chart = site.split('id="http-standalone"', 1)[1].split('</article>', 1)[0]
        groups = chart.split('<div class="grp">')[1:]
        samples = json.loads(report.SUITES['standalone'].read_text())
        runs = report.launches(samples, 'route', 'arm')
        engines = {'offscript': 'Offscript', 'node': 'Node.js 26.13', 'bun': 'Bun 1.3', 'deno': 'Deno 2.9'}
        for group, route in zip(groups, ('/fixed', '/json'), strict=True):
            self.assertIn(route, group)
            rows = re.findall(r'data-d="(.*?)"><span class="l">(.*?)</span>.*?--v:([\d.]+).*?class="v">(.*?)</span>', group)
            expected = []
            for key, label in engines.items():
                records = runs[route, key]
                rate = median(r['rps'] for r in records)
                p99 = median(r['p99_ms'] for r in records)
                rss = median(r['peak_rss_mib'] for r in records)
                expected.append((f'p99 {p99:.2f} ms · {rss:.1f} MiB peak RSS',
                                 label, f'{rate:.0f}', f'{rate:,.0f}'))
            self.assertCountEqual(rows, expected)

    def test_incomplete_standalone_results_are_rejected(self):
        rows = json.loads(report.SUITES['standalone'].read_text())
        with self.assertRaisesRegex(ValueError, 'missing standalone route'):
            report.standalone([r for r in rows if r['route'] == '/fixed'])
        with self.assertRaisesRegex(ValueError, 'invalid executable byte count'):
            report.executable_sizes({'hello': 0})

    def test_wasm_engine_labels_and_samples(self):
        data = json.loads(report.WASM_ENGINES.read_text())
        shared, matched, rates, startup, rss = report.wasm_metrics(data)
        self.assertEqual(set(data['workloads']) - set(shared), {'app-number'})
        self.assertEqual(len(shared), 13)
        self.assertEqual({k: len(v) for k, v in matched.items()},
                         {'javy': 13, 'starling': 14, 'nightmonkey': 14})
        labels = {
            'compiled': 'Offscript Precompiled', 'run': 'Offscript Default tiering',
            'starling': 'StarlingMonkey Default', 'nightmonkey': 'StarlingMonkey NightMonkey AOT',
            'javy': 'Javy',
        }
        site = (Path(__file__).resolve().parents[1] / 'site/index.html').read_text()
        article = site.split('id="wasm-engines"', 1)[1].split('</article>', 1)[0]
        groups = article.split('<div class="grp">')[1:]
        self.assertEqual(len(groups), 3)
        for group, values, unit in zip(groups, (rates, startup, rss), ('×', ' ms', ' MiB')):
            rows = re.findall(r'class="l">(.*?)</span>.*?--v:([\d.]+).*?class="v">(.*?)</span>', group)
            self.assertEqual(len(rows), len(labels))
            actual = {re.sub(r'<[^>]+>', '', label): (width, text) for label, width, text in rows}
            for key, value in values.items():
                expected = f'{value:.1f}' if unit == ' MiB' else f'{value:.2f}'
                self.assertEqual(actual[labels[key]], (expected, expected + unit))

    def test_jsonl_and_archived_samples_agree(self):
        with tempfile.TemporaryDirectory() as directory:
            for name in ('ssr', 'standalone', 'tenants'):
                recording = report.SUITES[name]
                data = json.loads(recording.read_text())
                rows = data['runs'] if name == 'ssr' else data
                path = Path(directory) / f'{name}.jsonl'
                path.write_text(''.join(json.dumps(r) + '\n' for r in rows))
                self.assertEqual(summary(recording), summary(path))
                with path.open('a') as stream:
                    print(json.dumps(rows[0]), file=stream)
                with self.assertRaisesRegex(ValueError, 'expected launches'):
                    summary(path)

    def test_mismatched_outputs_are_rejected(self):
        data = json.loads((report.RECORDED / 'fixed.json').read_text())
        case = data['common_verified_workloads'][0]
        data['workloads'][case]['offscript']['digest'] = 'unexpected'
        with self.assertRaisesRegex(ValueError, 'inconsistent output'):
            report.fixed(data['workloads'])


if __name__ == '__main__':
    unittest.main()
