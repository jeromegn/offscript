#!/usr/bin/env python3
"""Build the guide library and full playground with Python 3.11+."""

import argparse
import hashlib
import json
import re
from html import escape, unescape
from html.parser import HTMLParser
from pathlib import Path
from string import Template
from urllib.parse import urljoin, urlsplit

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / 'docs/guides'
SITE = ROOT / 'site'
OUTPUT = SITE / 'docs'

# Order here sets the library layout, sidebar and previous/next reading order.
SECTIONS = {
    'Get started': {
        'install': 'Install Offscript',
        'run': 'Run your first script',
        'repl': 'Inline code and the REPL',
        'playground': 'Try the browser playground',
        'upgrade': 'Upgrade the CLI',
    },
    'Language and packages': {
        'typescript': 'Check TypeScript',
        'modules': 'Import local modules',
        'packages': 'Use npm packages',
        'native-typescript': 'Native TypeScript subset',
    },
    'Node.js compatibility': {
        'node': 'Enable Node.js APIs',
        'arguments': 'Arguments and environment',
        'files': 'Read and write files',
        'sqlite': 'Query SQLite',
    },
    'Web APIs': {
        'web-apis': 'Built-in Web APIs',
        'fetch': 'Fetch data',
        'encoding': 'Encode and compress data',
    },
    'HTTP servers': {
        'serve': 'Serve your first request',
        'routing': 'Route requests',
        'json-api': 'Build a JSON API',
        'hono': 'Use Hono',
        'ssr': 'Render HTML with Preact',
        'http-streams': 'Stream a response',
        'workers': 'Workers and concurrency',
    },
    'Build and deploy': {
        'compile': 'Build a standalone executable',
        'compile-server': 'Package an HTTP server',
        'wasm': 'Compile to WebAssembly',
        'targets': 'Cross-compile for another platform',
        'containers': 'Run in a container',
        'vm': 'Run a KVM microVM',
    },
    'Performance': {
        'tiering': 'How tiering works',
        'linking': 'Choose a linking mode',
        'cache': 'Manage the code cache',
        'metrics': 'Inspect server metrics',
        'benchmarks': 'Reproduce the benchmarks',
    },
    'Embed in Rust': {
        'rust': 'Run JavaScript from Rust',
        'rust-typescript': 'Check TypeScript from Rust',
        'hosts': 'Implement a host',
        'sandboxes': 'Isolate code in sandboxes',
        'limits': 'Set resource limits',
        'security': 'Security and trust',
    },
    'Reference': {
        'cli': 'CLI commands and flags',
        'environment': 'Environment variables',
        'troubleshoot': 'Troubleshooting',
        'source-build': 'Build from source',
    },
}
PAGES = {slug: title for group in SECTIONS.values() for slug, title in group.items()}
INTRO = 'Start with a script, build a web service, or run JavaScript inside your Rust application.'
SEARCH = """<div class="search" role="search" hidden>
  <label class="vh" for="search">Search documentation</label>
  <input id="search" type="search" placeholder="Search docs" aria-controls="results" aria-keyshortcuts="/" autocomplete="off" spellcheck="false">
  <kbd aria-hidden="true">/</kbd>
  <div class="results" id="results" hidden><p role="status"></p></div>
</div>"""


def text(html):
    return ' '.join(unescape(re.sub(r'<[^>]+>', '', html)).split())


def slugify(s):
    return re.sub('[^a-z0-9]+', '-', s.lower()).strip('-')


def navigation(current=''):
    parts = []
    for i, (category, pages) in enumerate(SECTIONS.items(), 1):
        if current:
            parts.append(f'<section><h2>{escape(category)}</h2>')
        else:
            parts.append(f'<section class="collection" id="{slugify(category)}">'
                         f'<h2><span class="n">{i:02d}</span>{escape(category)}</h2>')
        links = []
        for slug, title in pages.items():
            selected = ' aria-current="page"' if current == slug else ''
            target = ('../' if current else '') + slug + '/'
            links.append(f'<li><a href="{target}"{selected}>{escape(title)}</a></li>')
        parts.append('<ul>' + ''.join(links) + '</ul></section>')
    return '\n'.join(parts)


def library():
    return f"""<header class="library-head">
  <div>
    <p class="eyebrow label"><span class="sq"></span>Offscript <span class="sep"></span> Docs</p>
    <h1>Documentation</h1>
    <p class="lede">{INTRO}</p>
  </div>
  {SEARCH}
</header>
<section class="paths" aria-label="Learning paths">
  <a class="path" href="install/">
    <span class="label">01 / Quickstart</span>
    <h2>Run a script <span aria-hidden="true">↗</span></h2>
    <p>Install the CLI and run a checked TypeScript file from your terminal.</p>
  </a>
  <a class="path" href="serve/">
    <span class="label">02 / HTTP</span>
    <h2>Build a JSON API <span aria-hidden="true">↗</span></h2>
    <p>Start a server, route requests and validate a JSON body.</p>
  </a>
  <a class="path" href="rust/">
    <span class="label">03 / Rust SDK</span>
    <h2>Embed Offscript <span aria-hidden="true">↗</span></h2>
    <p>Run scripts in separate sandboxes and choose which APIs each can use.</p>
  </a>
</section>
<div class="library">
{navigation()}
</div>"""


def pager(slug):
    order = list(PAGES)
    i = order.index(slug)
    prev = order[i-1] if i else ''
    after = order[i+1] if i+1 < len(order) else ''
    links = []
    for rel, label, target in [('prev', '← Previous', prev), ('next', 'Next →', after)]:
        href = f'../{target}/' if target else '../'
        title = PAGES.get(target, 'All guides')
        links.append(f'<a href="{href}" rel="{rel}"><span class="label">{label}</span>'
                     f'<strong>{escape(title)}</strong></a>')
    return '<nav class="pager" aria-label="Reading order">' + ''.join(links) + '</nav>'


def guide(category, slug, body):
    sections = []

    def heading(match):
        custom_id, markup = match.groups()
        name = text(markup)
        anchor = custom_id or slugify(name)
        sections.append(f'<a href="#{anchor}">{escape(name)}</a>')
        return (f'<h2 id="{anchor}">{markup}<a class="hash" href="#{anchor}" '
                f'aria-label="Link to {escape(name)}">#</a></h2>')

    body = re.sub(r'<h2(?: id="([a-z0-9-]+)")?>(.*?)</h2>', heading, body, flags=re.S)
    body = body.replace('<table>', '<div class="table"><table>').replace('</table>', '</table></div>')
    if not sections:
        raise ValueError(f'{slug} needs section headings')
    return f"""<div class="reader">
  <aside class="sidebar">
    {SEARCH}
    <details open class="browse">
      <summary>All guides</summary>
      <nav aria-label="Guides">
        <a href="../">Documentation</a>
        {navigation(slug)}
      </nav>
    </details>
  </aside>
  <article class="guide" id="guide" data-guide="{slug}" tabindex="-1">
    <header>
      <p class="crumb label"><a href="../">Docs</a> / <a href="../#{slugify(category)}">{escape(category)}</a></p>
      <h1>{escape(PAGES[slug])}</h1>
    </header>
    <div class="body">
{body}
    </div>
    {pager(slug)}
  </article>
  <nav class="on-page" aria-label="On this page">
    <p class="label">On this page</p>
    {''.join(sections)}
  </nav>
</div>"""


def playground(home):
    # Both editors use the same accessible controls and keyboard bindings.
    start = '<!-- Shared playground controls -->'
    stop = '<!-- End playground controls -->'
    controls = home[home.index(start) + len(start):home.index(stop)].rstrip()
    project = (SOURCE / 'project.tmpl').read_text().strip()
    return f"""<section class="pg" id="playground" aria-labelledby="pg-title" data-state="idle" data-full>
      <div class="pg-head">
        <div class="pg-intro">
          <h1 id="pg-title">Playground</h1>
          <p>Code runs in this tab. Run can send package names and versions to npm.</p>
        </div>{controls}
      {project}
      <div class="pg-foot">
        <p>Each run starts with a fresh heap and virtual files. HTTP requests stay in the playground. Runs stop after 30 seconds or 64 KiB of output.</p>
        <a class="text-link" href="../docs/playground/">How it works and what’s timed →</a>
      </div>
    </section>"""


def build():
    template = Template((SOURCE / 'page.tmpl').read_text())
    layout = '<script>\n' + (SOURCE / 'layout.js').read_text() + '</script>'

    # Keep markup and its styles and scripts in sync across deploys.
    def asset(name):
        revision = hashlib.sha256((SITE / name).read_bytes()).hexdigest()[:12]
        return f'{name}?v={revision}'

    base_style = asset('base.css')
    runner = asset('runner.js')
    docs_script = asset('docs/docs.js')
    docs_style = asset('docs/docs.css')

    # The homepage is hand-written. Only refresh the shared stylesheet URL.
    home, count = re.subn(r'href="base\.css(?:\?v=[a-f0-9]+)?"', f'href="{base_style}"',
                          (SITE / 'index.html').read_text())
    if count != 1:
        raise ValueError('Expected a single base.css link in site/index.html')

    def page(title, description, content, slug=''):
        root, docs = ('../../', '../') if slug else ('../', './')
        scripts = [docs + 'search.js', root + docs_script]
        if 'data-run' in content:
            scripts.insert(0, root + runner)
        current = 'location' if slug else 'page'
        return template.substitute(
            title=escape(title), description=escape(description), root=root, docs=docs,
            path='docs/' + (slug + '/' if slug else ''), skip='guide' if slug else 'main',
            docs_active=f' aria-current="{current}"', play_active='', content=content,
            layout=layout, base_style=base_style, stylesheet=root + docs_style,
            scripts='\n'.join(f'<script src="{s}"></script>' for s in scripts))

    output = {
        'index.html': home,
        'docs/index.html': page('Documentation', INTRO, library()),
        # Keep bookmarks to the original Rust isolation guide working.
        'docs/tenants/index.html': """<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>Offscript sandboxes</title>
<link rel="canonical" href="https://offscript.run/docs/sandboxes/">
<meta http-equiv="refresh" content="0;url=../sandboxes/">
<a href="../sandboxes/">Isolate code in sandboxes</a>
</html>
""",
        'playground/index.html': template.substitute(
            title='Playground', description='Check and run TypeScript in the Offscript interpreter in your browser.',
            root='../', docs='../docs/', path='playground/', skip='main', docs_active='',
            play_active=' aria-current="page"', content=playground(home), layout='',
            base_style=base_style, stylesheet='../' + asset('playground.css'),
            scripts='\n'.join(f'<script src="../{s}"></script>' for s in
                              [runner, asset('project-editor.js'), asset('playground.js')])),
    }
    entries = []
    sources = {p.stem for p in SOURCE.glob('*.html')}
    if sources != PAGES.keys():
        raise ValueError(f'Mismatch between guides and navigation: {sources ^ PAGES.keys()}')
    for category, pages in SECTIONS.items():
        for slug, title in pages.items():
            body = (SOURCE / f'{slug}.html').read_text().strip()
            intro = re.match(r'<p>(.*?)</p>', body, re.S)
            if not intro:
                raise ValueError(f'{slug} must start with an introductory paragraph')
            output[f'docs/{slug}/index.html'] = page(title, text(intro[1]), guide(category, slug, body), slug)
            # Include command flags and example identifiers in the local search index.
            words = re.findall(r'[\w./-]+', text(body).lower())
            entries.append([slug, title, category, ' '.join(dict.fromkeys(words))])
    output['docs/search.js'] = '// Generated by scripts/build-docs.py\nconst guideIndex = [\n' + \
        ',\n'.join(json.dumps(e, ensure_ascii=False) for e in entries) + '\n];\n'
    return output


class Links(HTMLParser):
    def __init__(self, name, source):
        super().__init__()
        self.name = name
        self.ids = set()
        self.targets = set()
        self.feed(source)
        self.close()

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if 'id' in attrs:
            if attrs['id'] in self.ids:
                raise ValueError(f"{self.name} contains duplicate id={attrs['id']}")
            self.ids.add(attrs['id'])
        for key in ('href', 'src'):
            if key in attrs:
                self.targets.add(attrs[key])


def validate(output):
    pages = {}
    for path, source in output.items():
        if path.endswith('index.html'):
            url = '/' + path.removesuffix('index.html')
            pages[url] = Links(url, source)
    assets = {'/' + key for key in output if not key.endswith('index.html')}
    for url, page in pages.items():
        for link in page.targets:
            target = urlsplit(urljoin(url, link))
            if target.scheme or target.netloc:
                continue
            if target.path in pages:
                if not target.fragment or target.fragment in pages[target.path].ids:
                    continue
            elif target.path in assets or (SITE / target.path.lstrip('/')).is_file():
                continue
            raise ValueError(f'Broken link on {url} to {link}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true', help='Verify the checked-in files without writing')
    args = parser.parse_args()
    output = build()
    validate(output)
    stale = [p for p in OUTPUT.glob('*/index.html') if str(p.relative_to(SITE)) not in output]
    for path, source in output.items():
        file = SITE / path
        if not file.exists() or file.read_text() != source:
            if args.check:
                stale.append(file)
            else:
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text(source)
    if stale:
        raise SystemExit('Run python3 scripts/build-docs.py and remove obsolete guide pages:\n' +
                         '\n'.join(str(p.relative_to(ROOT)) for p in stale))
    print(f'Checked {len(PAGES)} guides in {len(SECTIONS)} categories and all local links.')


if __name__ == '__main__':
    main()
