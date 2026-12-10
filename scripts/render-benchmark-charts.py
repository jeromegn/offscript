#!/usr/bin/env python3
"""Render the SVG charts in docs/charts/ from the numbers in docs/benchmarks.md.

Pure standard library and deterministic: the same data always produces
byte-identical files. The data below is copied from the tables in
docs/benchmarks.md (Zoo, workloads, memory/start-up) and from
scripts/bench-http-node-compare.py's `report` medians (HTTP, --node-compat);
update both together.

    scripts/render-benchmark-charts.py            # writes docs/charts/*.svg
    scripts/render-benchmark-charts.py --check    # fails if a chart is stale

Every chart is a self-contained SVG on an opaque light card, so it reads the
same on GitHub's light and dark themes. Series keep one colour and one marker
shape everywhere (shape is the secondary encoding for colour-vision
deficiency); values are labelled directly, and each mark has a <title>.
"""
from __future__ import annotations

import argparse
import math
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / 'docs/charts'

# --- Data -------------------------------------------------------------------

ZOO_ENGINES = ['Offscript', 'QuickJS', 'Hermes', 'Node --jitless', 'Node (V8 JIT)']
ZOO = [  # Octane score, median of 3 (higher = faster)
    ('Richards', [3484, 1419, 1460, 1684, 68980]),
    ('DeltaBlue', [2233, 1276, 1902, 2748, 130471]),
    ('Crypto', [4241, 1458, 2313, 1853, 65239]),
    ('RayTrace', [6834, 2779, 3350, 6821, 174193]),
    ('NavierStokes', [8860, 3092, 2893, 3008, 61586]),
    ('Splay', [6927, 3830, 3602, 5857, 23298]),
    ('EarleyBoyer', [10849, 3143, 5625, 10017, 118375]),
    ('RegExp', [2000, 582, 841, 3840, 14518]),
    ('PdfJS', [12981, 5386, 6306, 11694, 58143]),
    ('Gameboy', [10792, 10872, 9701, 11906, 96591]),
    ('Box2D', [7739, 6036, 8664, 7155, 147772]),
    ('zlib', [3542, 2961, 2257, 3122, 151602]),
    ('Typescript', [37023, 19659, 26569, 33396, 78804]),
]

WL_ENGINES = ['Offscript', 'QuickJS', 'Hermes', 'Node --jitless', 'Node (V8 JIT)']
WORKLOADS = [  # (group, name, mean ms/iteration; None = not supported)
    ('Zoo kernels', 'zoo-richards', [1.00, 2.37, 1.63, 1.30, 0.10]),
    ('Zoo kernels', 'zoo-deltablue', [1.95, 4.93, 3.46, 2.46, 0.28]),
    ('Zoo kernels', 'zoo-crypto', [29.6, 81.1, 53.7, 69.3, 5.0]),
    ('Zoo kernels', 'zoo-raytrace', [11.6, 31.8, 27.4, 13.2, 2.4]),
    ('Zoo kernels', 'zoo-navier-stokes', [16.1, 48.0, 53.0, 51.7, 5.1]),
    ('Zoo kernels', 'zoo-splay', [0.99, 1.82, 2.23, 1.61, 0.46]),
    ('Parsers & tooling', 'tooling-acorn', [133, 345, 214, 147, 77]),
    ('Parsers & tooling', 'tooling-esprima', [175, 395, 257, 212, 109]),
    ('Parsers & tooling', 'tooling-marked', [33.9, 1607, None, 47.2, 39.2]),
    ('Application', 'app-vdom', [21.8, 66.0, 50.1, 26.2, 11.6]),
    ('Application', 'app-json', [37.8, 63.4, 50.9, 47.3, 42.2]),
    ('Application', 'app-async', [7.68, None, None, 5.23, 3.47]),
    ('Application', 'app-classes', [9.46, 13.9, None, 9.62, 3.31]),
    ('Micro & RegExp', 'micro-json-stringify', [2.26, 6.13, 5.35, 1.27, 1.05]),
    ('Micro & RegExp', 'micro-array-callbacks', [0.82, 2.72, 4.09, 1.37, 0.64]),
    ('Micro & RegExp', 'micro-int-math', [2.29, 1.71, 2.79, 1.35, 0.09]),
    ('Micro & RegExp', 'octane-regexp', [44.2, 156, 95.8, 22.3, 7.4]),
]

STARTUP = [  # console.log("ok"): (label, wall ms, peak RSS MiB), median of 20 processes
    ('Offscript compile --standalone', 7.5, 24.7),
    ('Offscript run (cached)', 8.5, 37.1),
    ('QuickJS', 2.2, 3.1),
    ('Hermes (.hbc)', 2.5, 3.9),
    ('Node --jitless', 21.6, 42.4),
    ('Node (V8 JIT)', 19.0, 45.0),
]
LOAD_RSS = [  # peak RSS MiB under load, same engine order as WL_ENGINES
    ('zoo-richards', [39.5, 3.5, 4.7, 44.1, 55.4]),
    ('zoo-navier-stokes', [42.7, 5.7, 14.6, 48.8, 59.4]),
    ('app-json', [86.5, 26.6, 21.8, 162, 188]),
    ('tooling-acorn', [125, 115, 38, 169, 199]),
    ('zoo-splay', [294, 144, 118, 362, 314]),
]
SMAPS_NOTE = ('Offscript cached run, /proc/PID/smaps_rollup: ~33 MiB RSS = 5.1 MiB Private_Dirty (GC heap, allocator, '
              'stacks) + ~28 MiB clean file-backed pages (binary 19.6, runtime .cwasm 8.3), reclaimable page cache.')

# HTTP: medians of 3 reps from scripts/bench-http-node-compare.py report.
# (route, Offscript, Node) with RPS, p50/p99/max ms, idle/peak RSS MiB.
HTTP = {
    (1, '/fixed', 32): {'off': {'rps': 65621.1, 'p50_ms': 0.471, 'p99_ms': 0.811, 'max_ms': 3.74, 'idle_rss_mib': 34.6, 'peak_rss_mib': 36.2}, 'node': {'rps': 128302.1, 'p50_ms': 0.229, 'p99_ms': 0.468, 'max_ms': 5.496, 'idle_rss_mib': 78.0, 'peak_rss_mib': 84.7}},
    (1, '/fixed', 128): {'off': {'rps': 70194.1, 'p50_ms': 1.742, 'p99_ms': 2.819, 'max_ms': 25.67, 'idle_rss_mib': 34.6, 'peak_rss_mib': 38.3}, 'node': {'rps': 124452.7, 'p50_ms': 0.992, 'p99_ms': 1.6, 'max_ms': 32.471, 'idle_rss_mib': 78.0, 'peak_rss_mib': 94.4}},
    (1, '/headers', 32): {'off': {'rps': 63734.1, 'p50_ms': 0.483, 'p99_ms': 0.861, 'max_ms': 2.177, 'idle_rss_mib': 35.0, 'peak_rss_mib': 36.2}, 'node': {'rps': 121684.8, 'p50_ms': 0.243, 'p99_ms': 0.496, 'max_ms': 7.885, 'idle_rss_mib': 77.6, 'peak_rss_mib': 85.4}},
    (1, '/headers', 128): {'off': {'rps': 69690.0, 'p50_ms': 1.75, 'p99_ms': 2.861, 'max_ms': 28.353, 'idle_rss_mib': 35.0, 'peak_rss_mib': 38.6}, 'node': {'rps': 118560.2, 'p50_ms': 1.033, 'p99_ms': 1.998, 'max_ms': 33.482, 'idle_rss_mib': 77.6, 'peak_rss_mib': 95.5}},
    (1, '/json', 32): {'off': {'rps': 35289.6, 'p50_ms': 0.869, 'p99_ms': 1.582, 'max_ms': 4.541, 'idle_rss_mib': 35.9, 'peak_rss_mib': 36.6}, 'node': {'rps': 87839.2, 'p50_ms': 0.323, 'p99_ms': 0.672, 'max_ms': 15.627, 'idle_rss_mib': 79.4, 'peak_rss_mib': 89.6}},
    (1, '/json', 128): {'off': {'rps': 37156.1, 'p50_ms': 3.515, 'p99_ms': 5.485, 'max_ms': 33.728, 'idle_rss_mib': 35.9, 'peak_rss_mib': 39.4}, 'node': {'rps': 87589.8, 'p50_ms': 1.373, 'p99_ms': 3.565, 'max_ms': 29.287, 'idle_rss_mib': 79.4, 'peak_rss_mib': 101.5}},
    (4, '/fixed', 32): {'off': {'rps': 186891.7, 'p50_ms': 0.165, 'p99_ms': 0.377, 'max_ms': 5.427, 'idle_rss_mib': 41.4, 'peak_rss_mib': 45.3}, 'node': {'rps': 289099.0, 'p50_ms': 0.098, 'p99_ms': 0.286, 'max_ms': 9.323, 'idle_rss_mib': 319.6, 'peak_rss_mib': 396.2}},
    (4, '/fixed', 128): {'off': {'rps': 186235.0, 'p50_ms': 0.672, 'p99_ms': 1.506, 'max_ms': 22.687, 'idle_rss_mib': 41.4, 'peak_rss_mib': 49.4}, 'node': {'rps': 283675.1, 'p50_ms': 0.397, 'p99_ms': 1.571, 'max_ms': 38.374, 'idle_rss_mib': 319.6, 'peak_rss_mib': 400.0}},
    (4, '/headers', 32): {'off': {'rps': 181727.5, 'p50_ms': 0.168, 'p99_ms': 0.423, 'max_ms': 3.928, 'idle_rss_mib': 41.3, 'peak_rss_mib': 45.5}, 'node': {'rps': 330576.5, 'p50_ms': 0.086, 'p99_ms': 0.256, 'max_ms': 7.935, 'idle_rss_mib': 319.7, 'peak_rss_mib': 394.5}},
    (4, '/headers', 128): {'off': {'rps': 190349.6, 'p50_ms': 0.667, 'p99_ms': 1.318, 'max_ms': 25.687, 'idle_rss_mib': 41.3, 'peak_rss_mib': 49.3}, 'node': {'rps': 330619.9, 'p50_ms': 0.348, 'p99_ms': 0.971, 'max_ms': 36.957, 'idle_rss_mib': 319.7, 'peak_rss_mib': 402.0}},
    (4, '/json', 32): {'off': {'rps': 91648.1, 'p50_ms': 0.296, 'p99_ms': 1.1, 'max_ms': 5.473, 'idle_rss_mib': 41.3, 'peak_rss_mib': 45.3}, 'node': {'rps': 212753.5, 'p50_ms': 0.13, 'p99_ms': 0.455, 'max_ms': 8.125, 'idle_rss_mib': 321.9, 'peak_rss_mib': 409.4}},
    (4, '/json', 128): {'off': {'rps': 108504.9, 'p50_ms': 1.027, 'p99_ms': 3.505, 'max_ms': 26.446, 'idle_rss_mib': 41.3, 'peak_rss_mib': 49.8}, 'node': {'rps': 222037.4, 'p50_ms': 0.505, 'p99_ms': 1.831, 'max_ms': 42.432, 'idle_rss_mib': 321.9, 'peak_rss_mib': 415.3}},
}
NODE_COMPAT = {
    'api': {'off': {'rps': 14847.6, 'p50_ms': 1.315, 'p99_ms': 18.388, 'max_ms': 32.851, 'peak_rss_mib': 143.5, 'elapsed_ms': 336.754}, 'node': {'rps': 45050.2, 'p50_ms': 0.379, 'p99_ms': 6.642, 'max_ms': 10.263, 'peak_rss_mib': 115.5, 'elapsed_ms': 110.987}, 'node_tcp': {'rps': 8142.2, 'p50_ms': 2.748, 'p99_ms': 19.037, 'max_ms': 25.072, 'peak_rss_mib': 185.5, 'elapsed_ms': 614.088}},
    'mw': {'off': {'rps': 7132.4, 'p50_ms': 5.475, 'p99_ms': 7.417, 'max_ms': 8.382, 'peak_rss_mib': 78.1, 'elapsed_ms': 701.028}, 'node': {'rps': 5788.4, 'p50_ms': 4.765, 'p99_ms': 15.075, 'max_ms': 20.043, 'peak_rss_mib': 151.0, 'elapsed_ms': 863.804}, 'node_tcp': {'rps': 2426.4, 'p50_ms': 16.001, 'p99_ms': 41.346, 'max_ms': 41.677, 'peak_rss_mib': 194.9, 'elapsed_ms': 2060.655}},
    'soak500': {'off': {'rps': 1647.7, 'p50_ms': 27.094, 'p99_ms': 39.064, 'max_ms': 39.792, 'peak_rss_mib': 93.1, 'elapsed_ms': 303.447}, 'node': {'rps': 1729.7, 'p50_ms': 24.253, 'p99_ms': 45.832, 'max_ms': 48.665, 'peak_rss_mib': 117.9, 'elapsed_ms': 289.067}, 'node_tcp': {'rps': 873.8, 'p50_ms': 42.926, 'p99_ms': 130.367, 'max_ms': 132.129, 'peak_rss_mib': 142.1, 'elapsed_ms': 572.198}},
    'soak5000': {'off': {'rps': 1696.4, 'p50_ms': 28.427, 'p99_ms': 35.11, 'max_ms': 38.598, 'peak_rss_mib': 99.4, 'elapsed_ms': 2947.414}, 'node': {'rps': 2938.3, 'p50_ms': 11.119, 'p99_ms': 45.22, 'max_ms': 50.346, 'peak_rss_mib': 170.5, 'elapsed_ms': 1701.691}, 'node_tcp': {'rps': 1703.7, 'p50_ms': 21.26, 'p99_ms': 66.018, 'max_ms': 124.254, 'peak_rss_mib': 207.1, 'elapsed_ms': 2934.762}},
}

# --- SVG helpers -----------------------------------------------------------

BG = '#ffffff'
BORDER = '#d8d5c8'
INK = '#1d1d1b'
INK2 = '#5c5c57'
GRID = '#e8e6de'
REF = '#1d1d1b'
FONT = "system-ui, -apple-system, 'Segoe UI', Helvetica, Arial, sans-serif"
MONO = "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace"
SERIES = {  # colour, marker
    'Offscript': ('#257de0', 'circle'),
    'Node --jitless': ('#f47230', 'square'),
    'Node.js 26': ('#f47230', 'square'),
    'Hermes': ('#00a383', 'diamond'),
    'Node (V8 JIT)': ('#55554f', 'triangle'),
    'QuickJS': ('#1d1d1b', 'ref'),
    'QuickJS ': ('#1d1d1b', 'hollow'),  # QuickJS as a plotted series, not the 1.0x reference
}


def esc(s):
    return str(s).replace('&', '&amp;').replace('<', '&lt;').replace('>', '&gt;').replace('"', '&quot;')


def num(x):
    """Compact deterministic coordinate."""
    s = f'{x:.1f}'
    return s[:-2] if s.endswith('.0') else s


class Svg:
    def __init__(self, width, height, title, subtitle=None):
        self.w, self.h = width, height
        self.parts = []
        self.title = title
        self.text(24, 34, title, size=17, weight=700)
        if subtitle:
            self.text(24, 54, subtitle, size=12.5, fill=INK2)

    def add(self, s):
        self.parts.append(s)

    def text(self, x, y, s, size=12, fill=INK, anchor='start', weight=400, mono=False, title=None):
        family = MONO if mono else FONT
        t = f'<title>{esc(title)}</title>' if title else ''
        self.add(f'<text x="{num(x)}" y="{num(y)}" font-family="{family}" font-size="{size}" '
                 f'font-weight="{weight}" fill="{fill}" text-anchor="{anchor}">{t}{esc(s)}</text>')

    def line(self, x1, y1, x2, y2, stroke=GRID, width=1, dash=None):
        d = f' stroke-dasharray="{dash}"' if dash else ''
        self.add(f'<line x1="{num(x1)}" y1="{num(y1)}" x2="{num(x2)}" y2="{num(y2)}" stroke="{stroke}" '
                 f'stroke-width="{width}"{d}/>')

    def rect(self, x, y, w, h, fill, title=None, rx=0, stroke=None):
        t = f'<title>{esc(title)}</title>' if title else ''
        s = f' stroke="{stroke}"' if stroke else ''
        self.add(f'<rect x="{num(x)}" y="{num(y)}" width="{num(max(w, 0))}" height="{num(h)}" rx="{rx}" '
                 f'fill="{fill}"{s}>{t}</rect>')

    def marker(self, kind, x, y, color, r=5.5, title=None):
        t = f'<title>{esc(title)}</title>' if title else ''
        ring = f'stroke="{BG}" stroke-width="1.5"'
        if kind == 'circle':
            self.add(f'<circle cx="{num(x)}" cy="{num(y)}" r="{num(r)}" fill="{color}" {ring}>{t}</circle>')
        elif kind == 'square':
            a = r * 0.9
            self.add(f'<rect x="{num(x - a)}" y="{num(y - a)}" width="{num(2 * a)}" height="{num(2 * a)}" '
                     f'fill="{color}" {ring}>{t}</rect>')
        elif kind == 'diamond':
            a = r * 1.25
            self.add(f'<path d="M{num(x)} {num(y - a)}L{num(x + a)} {num(y)}L{num(x)} {num(y + a)}'
                     f'L{num(x - a)} {num(y)}Z" fill="{color}" {ring}>{t}</path>')
        elif kind == 'triangle':
            a = r * 1.2
            self.add(f'<path d="M{num(x)} {num(y - a)}L{num(x + a)} {num(y + a * 0.8)}L{num(x - a)} '
                     f'{num(y + a * 0.8)}Z" fill="none" stroke="{color}" stroke-width="2">{t}</path>')
        elif kind == 'hollow':
            self.add(f'<circle cx="{num(x)}" cy="{num(y)}" r="4.5" fill="none" stroke="{color}" '
                     f'stroke-width="2">{t}</circle>')
        elif kind == 'ref':
            self.add(f'<line x1="{num(x)}" y1="{num(y - 7)}" x2="{num(x)}" y2="{num(y + 7)}" stroke="{color}" '
                     f'stroke-width="2.5" stroke-dasharray="4 2">{t}</line>')

    def legend(self, x, y, names, labels=None):
        for i, name in enumerate(names):
            color, kind = SERIES[name]
            self.marker(kind, x + 6, y - 4, color)
            label = (labels or {}).get(name, name)
            self.text(x + 16, y, label, size=12)
            x += 26 + 6.6 * len(label)
        return x

    def render(self):
        head = (f'<svg xmlns="http://www.w3.org/2000/svg" width="{self.w}" height="{self.h}" '
                f'viewBox="0 0 {self.w} {self.h}" role="img" aria-label="{esc(self.title)}">\n'
                f'<title>{esc(self.title)}</title>\n'
                f'<rect x="0.5" y="0.5" width="{self.w - 1}" height="{self.h - 1}" rx="10" fill="{BG}" '
                f'stroke="{BORDER}"/>\n')
        return head + '\n'.join(self.parts) + '\n</svg>\n'


class LogAxis:
    def __init__(self, lo, hi, x0, x1):
        self.lo, self.hi, self.x0, self.x1 = lo, hi, x0, x1

    def __call__(self, v):
        return self.x0 + (math.log(v) - math.log(self.lo)) / (math.log(self.hi) - math.log(self.lo)) * (self.x1 - self.x0)


class LinAxis:
    def __init__(self, hi, x0, x1):
        self.hi, self.x0, self.x1 = hi, x0, x1

    def __call__(self, v):
        return self.x0 + v / self.hi * (self.x1 - self.x0)


def fmt_ratio(v):
    return f'{v:.2f}×' if v < 10 else f'{v:.1f}×'


def geomean(xs):
    return math.exp(sum(math.log(x) for x in xs) / len(xs))


def ratio_dot_plot(svg, rows, series, ticks, lo, hi, x0, x1, y0, row_h, label_col, ref_label, value_series,
                   groups=None):
    """Rows of per-engine ratios on a log axis with a dashed 1.0x reference.

    rows: [(label, {series: ratio or None}, note)]; value_series is labelled.
    """
    ax = LogAxis(lo, hi, x0, x1)
    y_end = y0 + row_h * len(rows) + (len(set(groups)) - 1) * 14 if groups else y0 + row_h * len(rows)
    for t in ticks:
        x = ax(t)
        svg.line(x, y0 - 6, x, y_end, stroke=GRID)
        svg.text(x, y_end + 16, fmt_tick(t), size=11, fill=INK2, anchor='middle')
    svg.line(ax(1), y0 - 14, ax(1), y_end + 2, stroke=REF, width=1.6, dash='5 3')
    svg.text(ax(1), y0 - 18, ref_label, size=11, weight=600, anchor='middle')
    y = y0
    prev_group = None
    for i, (label, vals, note) in enumerate(rows):
        if groups:
            if prev_group is not None and groups[i] != prev_group:
                y += 14
            if groups[i] != prev_group:
                svg.text(label_col - 6, y + 2, groups[i].upper(), size=10, fill=INK2, weight=700, anchor='start')
                y += 14
            prev_group = groups[i]
        cy = y + row_h / 2
        if i % 2 == 0:
            svg.rect(label_col - 10, y, x1 - label_col + 120, row_h, '#f6f5f0')
        bold = 700 if label.startswith('Geomean') else 400
        svg.text(x0 - 12, cy + 4, label, size=12, anchor='end', weight=bold, mono=not bold == 700)
        present = [(s, v) for s, v in vals.items() if v is not None]
        if present:
            xs = [ax(min(max(v, lo), hi)) for _, v in present]
            svg.line(min(xs), cy, max(xs), cy, stroke='#b9b7ad', width=2)
        for s in series:
            v = vals.get(s)
            if v is None:
                continue
            color, kind = SERIES[s]
            svg.marker(kind, ax(min(max(v, lo), hi)), cy, color, title=f'{label}: {s} {fmt_ratio(v)}')
        v = vals.get(value_series)
        if v is not None:
            svg.text(x1 + 14, cy + 4, fmt_ratio(v), size=12, weight=700, mono=True)
        if note:
            svg.text(x1 + 70, cy + 4, note, size=11, fill=INK2)
        y += row_h
    return y_end


def fmt_tick(t):
    return (f'{t:g}×')


# --- Charts ----------------------------------------------------------------

def zoo_chart():
    series = ['Offscript', 'Node --jitless', 'Hermes']
    rows = []
    for name, s in ZOO:
        q = s[1]
        rows.append((name, {'Offscript': s[0] / q, 'Hermes': s[2] / q, 'Node --jitless': s[3] / q}, None))
    gm = [geomean([s[i] for _, s in ZOO]) for i in range(5)]
    rows.append(('Geomean (13)', {'Offscript': gm[0] / gm[1], 'Hermes': gm[2] / gm[1],
                                  'Node --jitless': gm[3] / gm[1]}, None))
    row_h = 26
    svg = Svg(860, 140 + row_h * len(rows) + 92, 'JavaScript Zoo / Octane: score relative to QuickJS',
              'Higher = faster. Log scale; dashed line = QuickJS (1.0×). Median of 3, CPU 2, same input bytes.')
    svg.legend(24, 84, series + ['QuickJS'], {'QuickJS': 'QuickJS = 1.0× (dashed)'})
    svg.text(836, 84, 'Offscript ×', size=11, fill=INK2, anchor='end')
    y_end = ratio_dot_plot(svg, rows, series, [0.5, 1, 2, 4, 8], 0.4, 8, 170, 730, 120, row_h, 30,
                           '1.0× QuickJS', 'Offscript')
    jit = gm[4] / gm[1]
    by = y_end + 36
    svg.rect(24, by, 812, 40, '#f1efe6', rx=6)
    svg.text(36, by + 17, f'Off scale: Node.js with its V8 JIT (Sparkplug/Maglev/TurboFan) scores {jit:.1f}× QuickJS '
             f'geomean ({gm[4] / gm[0]:.1f}× Offscript).', size=12, weight=600)
    svg.text(36, by + 32, 'Offscript compiles ahead of time with no runtime JIT; the comparison set is the interpreters, '
             'including V8 Ignition (--jitless).', size=11, fill=INK2)
    return svg


def workloads_chart():
    series = ['Offscript', 'Node --jitless', 'Hermes', 'Node (V8 JIT)']
    idx = {e: i for i, e in enumerate(WL_ENGINES)}
    rows, groups = [], []
    for group, name, t in WORKLOADS:
        q = t[1]
        if q is None:
            # No point on a QuickJS-relative axis; the data table has the times.
            rows.append((name, {s: None for s in series}, 'QuickJS: no queueMicrotask'))
        else:
            vals = {s: (q / t[idx[s]] if t[idx[s]] is not None else None) for s in series}
            note = 'Hermes: unsupported syntax' if t[idx['Hermes']] is None else None
            rows.append((name, vals, note))
        groups.append(group)
    # Geomean over the 16 workloads with a QuickJS baseline, per engine on its own supported set.
    gvals = {}
    for s in series:
        xs = [r[1][s] for r in rows if r[1].get(s) is not None]
        gvals[s] = geomean(xs)
    rows.append(('Geomean', gvals, 'over supported workloads'))
    groups.append('Summary')
    row_h = 24
    svg = Svg(940, 150 + row_h * len(rows) + 14 * 9 + 60, '17 application & tooling workloads: speedup vs QuickJS',
              'Higher = faster. QuickJS time ÷ engine time per iteration, log scale; dashed line = QuickJS. '
              'Median of 5, CPU 2.')
    svg.legend(24, 84, series + ['QuickJS'], {'QuickJS': 'QuickJS = 1.0×'})
    svg.text(916, 84, 'Offscript ×', size=11, fill=INK2, anchor='end')
    ratio_dot_plot(svg, rows, series, [0.5, 1, 2, 4, 8, 16, 32], 0.5, 50, 200, 690, 122, row_h, 30,
                   '1.0× QuickJS', 'Offscript', groups=groups)
    return svg


def bar_pair_panel(svg, x0, y0, w, title, cats, values, unit, fmt, names=('Offscript', 'Node.js 26'), hi=None,
                   note=None):
    """Horizontal paired bars, one pair per category, linear axis from 0."""
    svg.text(x0, y0, title, size=13.5, weight=700)
    if note:
        svg.text(x0, y0 + 16, note, size=11, fill=INK2)
    top = y0 + (30 if note else 16)
    label_w = 118
    vmax = hi or max(v for pair in values for v in pair if v is not None) * 1.18
    ax = LinAxis(vmax, x0 + label_w, x0 + w - 8)
    bar_h, gap, group_gap = 11, 2, 12
    y = top
    ticks = nice_ticks(vmax)
    height = len(cats) * (2 * bar_h + gap + group_gap)
    for t in ticks:
        svg.line(ax(t), top - 4, ax(t), top + height - group_gap + 4, stroke=GRID)
        svg.text(ax(t), top + height - group_gap + 18, fmt_axis(t), size=10.5, fill=INK2, anchor='middle')
    svg.text(x0 + w - 8, top + height - group_gap + 32, unit, size=10.5, fill=INK2, anchor='end')
    for cat, pair in zip(cats, values):
        svg.text(x0 + label_w - 8, y + bar_h + 5, cat, size=11.5, anchor='end', mono=True)
        for k, name in enumerate(names):
            v = pair[k]
            color = SERIES[name][0]
            by = y + k * (bar_h + gap)
            if v is None:
                continue
            svg.rect(ax(0), by, ax(v) - ax(0), bar_h, color, rx=2, title=f'{cat}: {name} {fmt(v)} {unit}')
            svg.text(ax(v) + 5, by + bar_h - 1.5, fmt(v), size=10.5, mono=True, fill=INK)
        y += 2 * bar_h + gap + group_gap
    svg.line(ax(0), top - 4, ax(0), top + height - group_gap + 4, stroke=INK2)
    return top + height - group_gap + 36


def nice_ticks(vmax, n=4):
    raw = vmax / n
    mag = 10 ** math.floor(math.log10(raw))
    step = min((m * mag for m in (1, 2, 2.5, 5, 10) if m * mag >= raw), default=mag * 10)
    out, t = [], 0.0
    while t <= vmax * 1.0001:
        out.append(round(t, 10))
        t += step
    return out


def fmt_axis(t):
    if t >= 1000:
        return f'{t / 1000:g}k'
    return f'{t:g}'


def fmt_int(v):
    return f'{v / 1000:.1f}k' if v >= 1000 else f'{v:.0f}'


def fmt_ms(v):
    return f'{v:.2f}' if v < 10 else f'{v:.1f}' if v < 100 else f'{v:.0f}'


def latency_panel(svg, x0, y0, w, title, cats, data, note=None, lo=0.05, hi=100, ticks=(0.1, 1, 10, 100)):
    """Per category and runtime: p50 -> p99 -> max as markers on one connecting line, log axis."""
    svg.text(x0, y0, title, size=13.5, weight=700)
    if note:
        svg.text(x0, y0 + 16, note, size=11, fill=INK2)
    top = y0 + (30 if note else 16)
    label_w = 118
    ax = LogAxis(lo, hi, x0 + label_w, x0 + w - 40)
    row_h, group_gap = 15, 10
    height = len(cats) * (2 * row_h + group_gap)
    for t in ticks:
        svg.line(ax(t), top - 4, ax(t), top + height - group_gap + 4, stroke=GRID)
        svg.text(ax(t), top + height - group_gap + 18, f'{t:g}', size=10.5, fill=INK2, anchor='middle')
    svg.text(x0 + w - 8, top + height - group_gap + 32, 'ms (log)', size=10.5, fill=INK2, anchor='end')
    y = top
    for cat, pair in zip(cats, data):
        svg.text(x0 + label_w - 8, y + row_h + 4, cat, size=11.5, anchor='end', mono=True)
        for k, name in enumerate(('Offscript', 'Node.js 26')):
            p50, p99, mx = pair[k]
            color, kind = SERIES[name]
            cy = y + k * row_h + row_h / 2
            svg.line(ax(p50), cy, ax(mx), cy, stroke=color, width=2)
            svg.marker(kind, ax(p50), cy, color, r=4.5, title=f'{cat} {name} p50 {fmt_ms(p50)} ms')
            svg.add(f'<circle cx="{num(ax(p99))}" cy="{num(cy)}" r="4" fill="{BG}" stroke="{color}" '
                    f'stroke-width="2"><title>{esc(f"{cat} {name} p99 {fmt_ms(p99)} ms")}</title></circle>')
            svg.line(ax(mx), cy - 5, ax(mx), cy + 5, stroke=color, width=2.5)
            svg.text(ax(mx) + 5, cy + 3.5, fmt_ms(p99) + ' / ' + fmt_ms(mx), size=9.5, mono=True, fill=INK2)
        y += 2 * row_h + group_gap
    return top + height - group_gap + 36


def http_chart():
    cats = [c for c in HTTP_ORDER]
    width = 980
    svg = Svg(width, 1060, 'HTTP server & --node-compat vs Node.js 26',
              'Offscript (blue) vs Node.js v26.13.0 (orange), identical handlers and checked responses. '
              'Median of 3 runs.')
    svg.legend(24, 82, ['Offscript', 'Node.js 26'], {'Node.js 26': 'Node.js 26 (node:http)'})
    col_w = (width - 72) / 2
    # Row 1: TCP throughput, 1 worker and 4 workers.
    one = [HTTP[(1, p, 128)] for p in cats]
    four = [HTTP[(4, p, 128)] for p in cats]
    labels = [HTTP_LABEL[p] for p in cats]
    y1 = bar_pair_panel(svg, 24, 116, col_w, 'TCP throughput, 1 worker (req/s)', labels,
                        [(o['off']['rps'], o['node']['rps']) for o in one], 'req/s, higher = better', fmt_int,
                        note='CPU 2; 128 connections, 5 s; load from CPUs 6,7')
    bar_pair_panel(svg, 48 + col_w, 116, col_w, 'TCP throughput, 4 workers (req/s)', labels,
                   [(o['off']['rps'], o['node']['rps']) for o in four], 'req/s, higher = better', fmt_int,
                   note='CPUs 2-5; Node: node:cluster; 3 load clients, CPUs 6-11')
    # Row 2: latency, 1 worker.
    y2 = latency_panel(svg, 24, y1 + 8, col_w, 'TCP latency, 1 worker, 128 connections', labels,
                       [((o['off']['p50_ms'], o['off']['p99_ms'], o['off']['max_ms']),
                         (o['node']['p50_ms'], o['node']['p99_ms'], o['node']['max_ms'])) for o in one],
                       note='filled = p50, ring = p99, bar = max; labels p99 / max ms', lo=0.5, hi=100,
                       ticks=(0.5, 1, 10, 100))
    # Row 2 right: memory.
    mem_cats, mem_vals = [], []
    for w in (1, 4):
        o = HTTP[(w, '/json', 128)]
        name = '1 worker' if w == 1 else '4 workers'
        mem_cats += [name + ' idle', name + ' peak']
        mem_vals += [(o['off']['idle_rss_mib'], o['node']['idle_rss_mib']),
                     (o['off']['peak_rss_mib'], o['node']['peak_rss_mib'])]
    y2b = bar_pair_panel(svg, 48 + col_w, y1 + 8, col_w, 'Server RSS, POST /json (MiB)', mem_cats, mem_vals,
                   'MiB, lower = better', lambda v: f'{v:.0f}',
                   note='idle = after start-up, before load; peak = VmHWM after load (all processes)')
    # Row 3: --node-compat.
    nc = [NODE_COMPAT[r] for r in NC_ORDER]
    nlabels = [NC_LABEL[r] for r in NC_ORDER]
    y2 = max(y2, y2b)
    y3 = bar_pair_panel(svg, 24, y2 + 16, col_w, '--node-compat, identical node:* code (req/s)', nlabels,
                        [(o['off']['rps'], o['node']['rps']) for o in nc], 'req/s, higher = better', fmt_int,
                        note='CPU 2, 50 in flight; Server#handleFetch vs Node in-process dispatch')
    bar_pair_panel(svg, 48 + col_w, y2 + 16, col_w, '--node-compat process peak RSS (MiB)', nlabels,
                   [(o['off']['peak_rss_mib'], o['node']['peak_rss_mib']) for o in nc], 'MiB, lower = better',
                   lambda v: f'{v:.0f}', note='whole process, wait4 ru_maxrss')
    y4 = latency_panel(svg, 24, y3 + 8, width - 48, '--node-compat request latency (dispatch to last body byte)',
                       nlabels, [((o['off']['p50_ms'], o['off']['p99_ms'], o['off']['max_ms']),
                                  (o['node']['p50_ms'], o['node']['p99_ms'], o['node']['max_ms'])) for o in nc],
                       note='filled = p50, ring = p99, bar = max; labels p99 / max ms; 50 requests in flight',
                       lo=0.2, hi=100, ticks=(0.2, 1, 10, 100))
    svg.h = int(y4 + 10)
    return svg


def memory_chart():
    width = 980
    svg = Svg(width, 700, 'Memory footprint & start-up',
              'console.log("ok"): median of 20 processes on CPU 2. Peak RSS from wait4. Lower = better.')
    names = [s[0] for s in STARTUP]
    colors = ['#257de0', '#257de0', '#1d1d1b', '#00a383', '#f47230', '#55554f']
    col_w = (width - 72) / 2

    def single(x0, y0, title, vals, unit, fmt):
        svg.text(x0, y0, title, size=13.5, weight=700)
        label_w = 210
        ax = LinAxis(max(vals) * 1.2, x0 + label_w, x0 + col_w - 10)
        top = y0 + 16
        bar_h, gap = 16, 8
        h = len(vals) * (bar_h + gap)
        for t in nice_ticks(max(vals) * 1.2):
            svg.line(ax(t), top - 4, ax(t), top + h, stroke=GRID)
            svg.text(ax(t), top + h + 14, f'{t:g}', size=10.5, fill=INK2, anchor='middle')
        svg.text(x0 + col_w - 10, top + h + 28, unit, size=10.5, fill=INK2, anchor='end')
        for i, (n, v) in enumerate(zip(names, vals)):
            y = top + i * (bar_h + gap)
            svg.text(x0 + label_w - 8, y + 12, n, size=11.5, anchor='end')
            svg.rect(ax(0), y, ax(v) - ax(0), bar_h, colors[i], rx=2, title=f'{n}: {fmt(v)} {unit}')
            svg.text(ax(v) + 5, y + 12, fmt(v), size=11, mono=True)
        svg.line(ax(0), top - 4, ax(0), top + h, stroke=INK2)
        return top + h + 40

    y = single(24, 92, 'Start-up wall time (ms)', [s[1] for s in STARTUP], 'ms', lambda v: f'{v:g}')
    single(48 + col_w, 92, 'Start-up peak RSS (MiB)', [s[2] for s in STARTUP], 'MiB', lambda v: f'{v:g}')
    svg.text(24, y, SMAPS_NOTE, size=11, fill=INK2)
    y += 34
    # Peak RSS under load: dot plot, log axis.
    series = ['Offscript', 'Node --jitless', 'Hermes', 'Node (V8 JIT)', 'QuickJS ']
    svg.text(24, y, 'Peak RSS under load (MiB, log scale)', size=13.5, weight=700)
    svg.legend(330, y, series)
    ax = LogAxis(2, 500, 200, width - 120)
    top = y + 22
    row_h = 30
    h = row_h * len(LOAD_RSS)
    for t in (2, 5, 10, 20, 50, 100, 200, 500):
        svg.line(ax(t), top - 4, ax(t), top + h, stroke=GRID)
        svg.text(ax(t), top + h + 14, f'{t:g}', size=10.5, fill=INK2, anchor='middle')
    svg.text(width - 120, top + h + 28, 'MiB (log), lower = better', size=10.5, fill=INK2, anchor='end')
    order = {e: i for i, e in enumerate(WL_ENGINES)}
    for i, (name, vals) in enumerate(LOAD_RSS):
        cy = top + i * row_h + row_h / 2
        if i % 2 == 0:
            svg.rect(30, top + i * row_h, width - 60, row_h, '#f6f5f0')
        svg.text(188, cy + 4, name, size=12, anchor='end', mono=True)
        xs = [ax(v) for v in vals]
        svg.line(min(xs), cy, max(xs), cy, stroke='#b9b7ad', width=2)
        for s in series:
            v = vals[order[s.strip()]]
            color, kind = SERIES[s]
            svg.marker(kind, ax(v), cy, color, title=f'{name}: {s.strip()} {v:g} MiB')
        svg.text(width - 106, cy + 4, f'{vals[0]:g} MiB', size=12, weight=700, mono=True)
    svg.text(width - 36, top - 8, 'Offscript', size=11, fill=INK2, anchor='end')
    svg.h = int(top + h + 44)
    return svg


HTTP_ORDER = ['/fixed', '/headers', '/json']
HTTP_LABEL = {'/fixed': 'GET /fixed', '/headers': 'GET /headers', '/json': 'POST /json'}
NC_ORDER = ['api', 'mw', 'soak500', 'soak5000']
NC_LABEL = {'api': 'JSON API', 'mw': 'middleware+gzip', 'soak500': 'soak 500 req', 'soak5000': 'soak 5,000 req'}


def charts():
    out = {'zoo-octane.svg': zoo_chart(), 'js-workloads.svg': workloads_chart(),
           'memory-startup.svg': memory_chart()}
    if HTTP and NODE_COMPAT:
        out['http-vs-node.svg'] = http_chart()
    return {k: v.render() for k, v in out.items()}


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument('--check', action='store_true', help='fail if any chart differs from the rendered output')
    args = p.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    stale = []
    for name, text in charts().items():
        path = OUT / name
        if args.check:
            if not path.exists() or path.read_text() != text:
                stale.append(name)
        else:
            path.write_text(text)
            print(f'wrote {path.relative_to(ROOT)}')
    if stale:
        print('stale: ' + ', '.join(stale), file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
