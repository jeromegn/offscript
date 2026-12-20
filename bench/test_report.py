"""Offline checks for the published charts. Run with python3 bench/test_report.py."""
import io
import json
import re
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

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
    def test_site_charts_match_recorded_samples(self):
        site = (Path(__file__).resolve().parents[1] / 'site/index.html').read_text()
        section = site.split('id="benchmarks"', 1)[1].split('id="ecosystem"', 1)[0]
        charts = re.findall(r'<article class="chart .*?</article>', section, re.S)
        self.assertEqual(len(charts), 5)
        tables = {s: summary(report.RECORDED / f'{s}.json') for s in report.SUITES}
        ssr = tables['ssr']
        expected = [
            re.findall(r'(?:First response|First 250 ms [^:]+|SSR \w+): ([\d.]+)', ssr),
            re.findall(r'(\d+) req/s', tables['standalone']),
            re.findall(r'Hono /\w+: (\d+) req/s', ssr),
            re.findall(r'([\d.]+)×', tables['zoo'] + tables['fixed']),
            re.findall(r'→ ([\d.]+) MiB', tables['tenants']),
        ]
        for article, values in zip(charts, expected):
            with self.subTest(chart=re.search(r'<h3>(.*?)</h3>', article)[1]):
                self.assertCountEqual(re.findall(r'--v:([\d.]+)', article), values)
        self.assertIn('17 shared', tables['zoo'])
        self.assertIn('39 shared', tables['fixed'])

    def test_jsonl_and_archived_samples_agree(self):
        with tempfile.TemporaryDirectory() as directory:
            for name in ('ssr', 'standalone', 'tenants'):
                recording = report.RECORDED / f'{name}.json'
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
