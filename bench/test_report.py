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
        # The charts show default `offscript serve` and `offscript run`. The
        # report also prints the whole-program and precompiled recordings.
        ssr = dict(re.findall(r'^SSR (\w+): (.*?)(?=^SSR |\Z)', tables['ssr'], re.M | re.S))
        self.assertEqual(set(ssr), {'tiered', 'whole', 'precompiled', 'node', 'bun', 'deno'})
        shown = [ssr[arm] for arm in ('tiered', 'node', 'bun', 'deno')]
        wasm = re.findall(r'^  (\w+): ([\d.]+)× startup ([\d.]+) ms peak RSS ([\d.]+) MiB', tables['wasm'], re.M)
        self.assertEqual([arm for arm, *_ in wasm], ['compiled', 'run', 'javy', 'starling', 'nightmonkey'])
        expected = {
            'http-ssr': [re.match(r'(\d+) req/s', rows)[1] for rows in shown]
                        + re.findall(r'First 250 ms [^:]+: (\d+)', ssr['tiered']),
            'http-standalone': re.findall(r'(\d+) req/s', tables['standalone']),
            'http-hono': re.findall(r'Hono /\w+: (\d+) req/s', ''.join(shown)),
            'javascript': re.findall(r'([\d.]+)×', tables['zoo'] + tables['fixed']),
            'wasm-engines': [value for arm, *values in wasm if arm != 'compiled' for value in values],
            'executable-size': re.findall(r'([\d.]+) MiB', tables['sizes']),
            'sandbox-memory': re.findall(r'→ ([\d.]+) MiB', tables['tenants']),
        }
        self.assertCountEqual([name for name, _ in charts], expected.keys())
        for name, article in charts:
            with self.subTest(chart=name):
                self.assertCountEqual(re.findall(r'--v:([\d.]+)', article), expected[name])
                # No bar may be longer than its axis.
                for rows in article.split('class="rows" style="--max:')[1:]:
                    longest = max(map(float, re.findall(r'--v:([\d.]+)', rows)))
                    self.assertLessEqual(longest, float(re.match(r'[\d.]+', rows)[0]))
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

        standard = json.loads(report.TEST262.read_text())['standard']
        passed, total = standard['passed'], standard['variants']
        # Only a complete pass may round to 100%.
        rate = '100%' if passed == total else f'{min(passed / total, .9999):.2%}'
        self.assertIn(f'{rate} {passed:,} of {total:,} test variants', text)
        meter = [int(re.search(rf'\.meter \.{name}\{{flex:(\d+)', site)[1]) for name in ('ok', 'no')]
        self.assertEqual(meter, [passed, total - passed])
        proof = site.split('id="ecosystem"', 1)[1].split('</section>', 1)[0]
        self.assertIn(f'{passed:,} / {total:,} passed', proof)
        self.assertIn(f'{standard["files"]:,} test files', proof)

        rss = {engine: (round(float(total)), per) for engine, total, per in re.findall(
            r'Event processing (\w+): RSS [\d.]+ → ([\d.]+) MiB.*? ([\d.]+) MiB per additional', tables['tenants'])}
        self.assertIn(f'+{rss["offscript"][1]} MiB {rss["offscript"][0]} MiB for 100 isolated stores', text)
        self.assertIn(f'{rss["bun"][0]} MiB in Bun, {rss["node"][0]} MiB in Node.js', text)

        rate = {arm: int(value) for arm, value in re.findall(r'SSR (\w+): (\d+) req/s', tables['ssr'])}
        first = re.search(r'SSR tiered:.*?First response: ([\d.]+) ms', tables['ssr'], re.S)[1]
        self.assertIn(f'{rate["tiered"]:,} req/s Within 2% of Node.js', text)
        self.assertLessEqual(1 - rate['tiered'] / rate['node'], 0.02)
        self.assertIn(f'First response {first} ms from a cold start', text)
        javy = re.search(r'^  run: ([\d.]+)×', tables['wasm'], re.M)[1]
        self.assertIn(f'from a cold start. {javy}× Javy in Wasm engine tests.', text)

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

    def test_ssr_shows_default_serve_and_peers(self):
        runs = report.launches(json.loads(report.SUITES['ssr'].read_text())['runs'], 'arm', 'restart')
        site = (Path(__file__).resolve().parents[1] / 'site/index.html').read_text()
        chart = site.split('id="http-ssr"', 1)[1].split('</article>', 1)[0]
        cold, warm = runs['tiered', False], runs['tiered', True]
        engines = {'tiered': 'Offscript', 'node': 'Node.js 26.13', 'bun': 'Bun 1.3', 'deno': 'Deno 2.9'}
        steady = {arm: [rate for run in runs[arm, False] for rate in run['rps'][-2:]] for arm in engines}
        rate = {arm: median(rates) for arm, rates in steady.items()}

        def row(label, rates):
            middle = median(rates)
            return (f'Range {min(rates):,.0f}–{max(rates):,.0f} req/s', label, f'{middle:.0f}', f'{middle:,.0f}')
        # Offscript's first 250 ms, then every server from fastest to slowest.
        expected = [row('Empty cache', [run['rps'][0] for run in cold]),
                    row('Populated cache', [run['rps'][0] for run in warm])]
        expected += [row(engines[arm], steady[arm]) for arm in sorted(engines, key=rate.get, reverse=True)]
        rows = re.findall(r'data-d="(.*?)"><span class="l">(.*?)</span>.*?--v:([\d.]+).*?class="v">(.*?)</span>', chart)
        self.assertEqual(rows, expected)

        # First responses are text, not bars. A restart reuses the cache of its first launch.
        first = [f"{median(run['first_ms'] for run in launches):.1f}" for launches in (cold, warm)]
        self.assertEqual(re.findall(r'<dt>([\d.]+)<small> ms</small></dt><dd>(.*?)</dd>', chart),
                         [(first[0], 'Empty cache'), (first[1], 'Populated cache')])
        self.assertEqual(len(re.findall(r'[\d.]+<small> ms', chart)), 2)
        self.assertNotRegex(chart, 'Whole program|Precompiled|Default tiering')

        lead = site.split('id="bench-title"', 1)[1].split('</p>', 1)[0]
        lead = ' '.join(re.sub(r'<[^>]+>', ' ', lead).split())
        self.assertIn(f'offscript serve sent its first response in {first[0]} ms.', lead)
        self.assertIn('within 2% of Node.js and ahead of Bun', lead)
        self.assertLessEqual(1 - rate['tiered'] / rate['node'], 0.02)
        self.assertGreater(rate['tiered'], rate['bun'])
        self.assertIn(f"Deno served {rate['deno'] / rate['tiered'] - 1:.0%} more requests", lead)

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
            # Fastest first.
            expected.sort(key=lambda row: int(row[2]), reverse=True)
            self.assertEqual(rows, expected)
            if route == '/fixed':
                slowest, fastest = int(expected[-1][2]), int(expected[0][2])
                close = re.search(r'The four plaintext rates are within (\d+)% of each other', chart)[1]
                self.assertLessEqual(fastest / slowest - 1, int(close) / 100)
        # The text names the build of these suites and of the others.
        lead = site.split('id="bench-title"', 1)[1].split('</p>', 1)[0]
        for recording in (report.RECORDED, report.STANDALONE):
            self.assertIn(f'>{recording.name}</code>', lead)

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
        # The recording also holds `offscript compile` output. The site shows `offscript run`.
        labels = {
            'run': 'Offscript', 'starling': 'StarlingMonkey Default',
            'nightmonkey': 'StarlingMonkey NightMonkey AOT', 'javy': 'Javy',
        }
        site = (Path(__file__).resolve().parents[1] / 'site/index.html').read_text()
        article = site.split('id="wasm-engines"', 1)[1].split('</article>', 1)[0]
        groups = article.split('<div class="grp">')[1:]
        self.assertEqual(len(groups), 3)
        self.assertIn('>Four configurations<', article)
        self.assertNotIn('offscript compile', article)
        for group, values, unit in zip(groups, (rates, startup, rss), ('×', ' ms', ' MiB')):
            rows = re.findall(r'class="l">(.*?)</span>.*?--v:([\d.]+).*?class="v">(.*?)</span>', group)
            actual = [(re.sub(r'<[^>]+>', '', label), width, text) for label, width, text in rows]
            # Each chart lists the best result first.
            expected = []
            for key in sorted(labels, key=values.get, reverse=unit == '×'):
                value = f'{values[key]:.1f}' if unit == ' MiB' else f'{values[key]:.2f}'
                expected.append((labels[key], value, value + unit))
            self.assertEqual(actual, expected)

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
