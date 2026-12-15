#!/usr/bin/env python3
"""Fetch classic YouTube script sets for an inert embedding replay, outside git.

HTML scripts retain document order. The two logged network-loaded bundles are
appended explicitly, not claimed to reproduce the browser's dynamic schedule.
No cookies or authenticated browser state are used.
"""
import argparse
import hashlib
from html.parser import HTMLParser
import json
import os
from pathlib import Path
import urllib.parse
import urllib.request
# Shared bench inputs, probes and tools; override with $OFFSCRIPT_AGENT_ROOT.
AGENT_ROOT = Path(os.environ.get('OFFSCRIPT_AGENT_ROOT') or '/data/ferro-agents')

LATE = 'https://www.youtube.com/s/_/ytmainappweb/_/js/k=ytmainappweb.base_module_set.en_US.ZzR_EvnPqzg.es5.O/am=AAAAAAQAAAIAKQE/d=1/exm=base/ed=1/br=1/rs=AGKMywGBD8wTeJdOJcVlvLT5-jipnfewKA/m=late,app'
PLAYER = 'https://www.youtube.com/s/player/4a1e575f/player_ias.vflset/en_US/base.js'


class Scripts(HTMLParser):
    def __init__(self):
        super().__init__(); self.items = []; self.current = None

    def handle_starttag(self, tag, attrs):
        if tag == 'script': self.current = [dict(attrs), []]

    def handle_data(self, data):
        if self.current is not None: self.current[1].append(data)

    def handle_endtag(self, tag):
        if tag == 'script' and self.current is not None:
            self.items.append(self.current); self.current = None


def fetch(url):
    request = urllib.request.Request(url, headers={'User-Agent': 'Mozilla/5.0'})
    return urllib.request.urlopen(request, timeout=60).read().decode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, default=Path('/tmp/offscript-lazy-youtube'))
    parser.add_argument('--watch', default='L_cFOvcab7k')
    parser.add_argument('--search', default='offscript')
    args = parser.parse_args()
    root = args.output.resolve(); root.mkdir(parents=True, exist_ok=True)
    supplements = []
    for name, url in [('late-app.js', LATE), ('player.js', PLAYER)]:
        path = root/name; path.write_text(fetch(url)); supplements.append((path, url))
    for name, url in [('home', 'https://www.youtube.com/'),
                      ('results', 'https://www.youtube.com/results?search_query='+urllib.parse.quote(args.search)),
                      ('watch', 'https://www.youtube.com/watch?v='+urllib.parse.quote(args.watch))]:
        out = root/name; out.mkdir(exist_ok=True)
        html = fetch(url); (out/'page.html').write_text(html)
        scripts = Scripts(); scripts.feed(html)
        # The corpus path is host-specific; accept the shared fixture under
        # $OFFSCRIPT_AGENT_ROOT only when present, else require a shim beside output.
        shim = AGENT_ROOT / 'bench/youtube/dom-shim.js'
        if not shim.is_file(): shim = root/'dom-shim.js'
        paths = [str(shim.resolve())]
        records = []
        for index, (attrs, chunks) in enumerate(scripts.items):
            if attrs.get('type', '').lower() not in ['', 'text/javascript', 'application/javascript']: continue
            source_url = urllib.parse.urljoin(url, attrs['src']) if 'src' in attrs else None
            source = fetch(source_url) if source_url else ''.join(chunks)
            if not source.strip(): continue
            path = out/f'{index:02}.js'; path.write_text(source); paths.append(str(path))
            records.append({'path': str(path), 'url': source_url, 'schedule': 'document',
                            'sha256': hashlib.sha256(source.encode()).hexdigest()})
        for path, source_url in supplements:
            paths.append(str(path)); records.append({'path': str(path), 'url': source_url,
                'schedule': 'logged supplemental bundle appended for replay', 'sha256': hashlib.sha256(path.read_bytes()).hexdigest()})
        digest = out/'digest.js'
        digest.write_text('print("BENCH "+JSON.stringify({digest:[typeof ytcfg,typeof yt,typeof ytplayer,typeof ytInitialData,typeof _yt_player].join(",")}));')
        paths.append(str(digest))
        (out/'replay-parts.json').write_text(json.dumps(paths, indent=2)+'\n')
        (out/'sources.json').write_text(json.dumps({'url': url, 'sources': records}, indent=2)+'\n')
        print(out/'replay-parts.json')


if __name__ == '__main__': main()
