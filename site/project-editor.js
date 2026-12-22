/* The full playground adds virtual files and run settings to the shared editor.
   All filenames, package names, source and results remain plain text. */
'use strict';
const executable = name => /\.(?:[mc]?[jt]s|[jt]sx)$/.test(name) &&
  !/\.d\.[mc]?ts$/.test(name) && !name.split('/').includes('node_modules');

// A shared URL can come from anywhere. Accept only project inputs, never
// internal editor state. Opening a link does not run code or install packages.
function readProject(text) {
  const invalid = () => { throw new Error('The project link is incomplete or invalid.'); };
  if (!text || text.length > 256 * 1024) invalid();
  let data;
  try { data = JSON.parse(text); } catch { invalid(); }
  const strings = obj => obj && typeof obj === 'object' && !Array.isArray(obj) &&
    Object.values(obj).every(value => typeof value === 'string');
  const {mode, files, entry, current = entry, upstream, argv = [], env = {}, dependencies = {}, request} = data || {};
  if (!['script', 'node', 'http'].includes(mode) || !strings(files) ||
      Object.keys(files).length > 32 || Object.values(files).some(code => code.length > 16384) ||
      typeof entry !== 'string' || !Object.hasOwn(files, entry) || !executable(entry) ||
      typeof current !== 'string' || !Object.hasOwn(files, current) ||
      !Array.isArray(argv) || !argv.every(arg => typeof arg === 'string') ||
      !strings(env) || !strings(dependencies)) invalid();
  if (upstream !== undefined && (typeof upstream !== 'string' || mode === 'script' ||
      upstream === entry || !Object.hasOwn(files, upstream) || !executable(upstream))) invalid();
  const project = {mode, files, entry, current, upstream, argv, env, dependencies};
  if (request !== undefined) {
    const {method, url, headers, body} = request || {};
    if (mode !== 'http' || typeof method !== 'string' || typeof url !== 'string' ||
        typeof body !== 'string' || !strings(headers)) invalid();
    project.request = {method, url, headers, body};
  }
  return project;
}

function projectEditor({samples, editor, setCode, run, ready, draft}) {
  const get = id => document.getElementById('pg-' + id);
  const template = get('project').content;
  const part = id => template.getElementById('pg-' + id);
  const out = get('out').parentNode;
  document.querySelector('.pg-panes').before(part('tools'));
  const codeLabel = document.querySelector('label[for="pg-code"]');
  codeLabel.classList.add('vh');
  codeLabel.after(part('filebar'));
  get('edw').before(part('add'));
  out.before(part('request'));
  out.append(part('response'), part('changes'));

  const examples = [
    {
      name: 'Local modules',
      entry: 'main.ts',
      files: {
        'main.ts': `import { currency } from "./lib/format.ts";

const prices = [1250, 875, 300];
for (const price of prices) {
  console.log(currency(price));
}
`,
        'lib/format.ts': `export function currency(cents: number): string {
  return "$" + (cents / 100).toFixed(2);
}
`
      }
    },
    {
      name: 'Node.js · Files',
      mode: 'node',
      entry: 'tasks.ts',
      argv: ['tasks.json'],
      env: {TEAM: 'Design'},
      files: {
        'tasks.ts': `import { readFile, writeFile } from "node:fs/promises";

const path = process.argv[2] ?? "tasks.json";
const text = await readFile(path, "utf8");
const tasks = JSON.parse(text) as string[];
const team = process.env.TEAM ?? "Team";

console.log(team, "has", tasks.length, "tasks");
await writeFile("summary.txt", tasks.join("\\n"), "utf8");
`,
        'tasks.json': '["Design icon", "Test colors", "Publish"]\n'
      }
    },
    {
      name: 'npm · Slugify',
      entry: 'main.ts',
      dependencies: {slugify: '1.6.6'},
      files: {
        'main.ts': `import slugify from "slugify";

const title = "A Café in Montréal";
console.log(slugify(title, { lower: true }));
`
      }
    },
    {
      name: 'HTTP · JSON API',
      mode: 'http',
      entry: 'server.ts',
      request: {method: 'POST', url: '/hello', headers: {'Content-Type': 'application/json'}, body: '{"name":"Ada"}'},
      files: {
        'server.ts': `export default {
  async fetch(request: Request): Promise<Response> {
    if (new URL(request.url).pathname !== "/hello") {
      return new Response("Not found", { status: 404 });
    }
    if (request.method !== "POST") {
      return new Response("Use POST", { status: 405 });
    }
    const data = await request.json() as { name: string };
    return Response.json({ hello: data.name });
  },
};
`
      }
    },
    {
      name: 'HTTP · Hono',
      mode: 'http',
      entry: 'api.ts',
      dependencies: {hono: '4.13.24'},
      request: {url: '/users/42'},
      files: {
        'api.ts': `import { Hono } from "hono";

const app = new Hono();
app.get("/", (c) => c.text("Try /users/42"));
app.get("/users/:id", (c) => {
  return c.json({ id: c.req.param("id"), active: true });
});

export default app;
`
      }
    },
    {
      name: 'HTTP · Preact SSR',
      mode: 'http',
      entry: 'ssr.ts',
      dependencies: {preact: '10.29.8', 'preact-render-to-string': '6.8.3'},
      request: {url: '/?name=Offscript'},
      files: {
        'ssr.ts': `import { h } from "preact";
import { renderToString } from "preact-render-to-string";

export default {
  fetch(request: Request): Response {
    const url = new URL(request.url);
    const name = url.searchParams.get("name") ?? "world";
    const html = renderToString(h("h1", null, "Hello, " + name));
    return new Response(html, {
      headers: { "Content-Type": "text/html; charset=utf-8" },
    });
  },
};
`
      }
    }
  ];
  for (const project of examples) samples.push({name: project.name, project});
  if (typeof draft === 'string') samples.unshift({name: 'Custom script', source: draft});
  else if (draft?.entry && Object.hasOwn(draft.files || {}, draft.entry)) {
    samples.unshift({name: 'Imported project', project: draft});
  }

  const mode = get('mode');
  const files = get('files');
  const entry = get('entry');
  const upstream = get('upstream');
  const add = get('add');
  const filename = get('filename');
  const deps = get('deps');
  const method = get('method');
  const requestDetails = get('request-details');
  const fields = ['mode', 'entry', 'upstream', 'argv', 'env', 'deps', 'method', 'url', 'headers', 'body'];
  const controls = document.querySelectorAll('.pg-project :is(button,input,textarea,select)');
  const lines = (map, separator) =>
    Object.entries(map || {}).map(([key, value]) => key + separator + value).join('\n');
  let project;

  function panel(open) {
    for (const name of ['npm', 'args']) {
      const button = get(name);
      button.setAttribute('aria-expanded', name === open);
      document.getElementById(button.getAttribute('aria-controls')).hidden = name !== open;
    }
  }
  for (const name of ['npm', 'args']) {
    const button = get(name);
    button.onclick = () => panel(button.getAttribute('aria-expanded') === 'true' ? null : name);
  }

  function displayMode() {
    get('args').hidden = mode.value !== 'node';
    get('request').hidden = mode.value !== 'http';
    get('body-field').hidden = ['GET', 'HEAD'].includes(method.value);
    upstream.parentNode.hidden = mode.value === 'script' || entry.length < 2;
  }
  function showVersions(lock) {
    const versions = lines(lock, '@');
    get('lock').textContent = versions || (lock ? 'No npm packages used.' : 'Run the project to see package versions.');
    const n = versions ? Object.keys(lock).length : deps.value.split('\n').filter(line => line.trim()).length;
    get('count').textContent = n ? ' (' + n + ')' : '';
  }
  deps.oninput = () => showVersions();
  mode.onchange = () => { panel(); displayMode(); ready(); };
  entry.onchange = () => { updateUpstream(); ready(); };
  upstream.onchange = ready;
  method.onchange = displayMode;
  get('send').onclick = run;
  get('url').onkeydown = evt => { if (evt.key === 'Enter') run(); };

  function updateUpstream() {
    const current = upstream.value;
    upstream.replaceChildren(new Option('None', ''));
    for (const option of entry.options) {
      if (option.value === entry.value) continue;
      upstream.add(new Option(option.value, option.value, false, option.value === current));
    }
    upstream.parentNode.hidden = mode.value === 'script' || entry.length < 2;
  }

  // Keep the active entry out of the list of possible upstream handlers.
  function fileList(start, selected) {
    const names = Object.keys(project.files);
    files.replaceChildren();
    entry.replaceChildren();
    for (const name of names) {
      files.add(new Option(name, name));
      if (executable(name)) entry.add(new Option(name, name));
    }
    entry.value = start;
    updateUpstream();
    files.value = selected;
    files.disabled = names.length === 1;
    entry.parentNode.hidden = names.length < 2;
    get('file-count').textContent = names.length > 1 ? names.length + ' files' : '';
    get('remove').hidden = names.length < 2;
    get('new').hidden = names.length >= 32;
    openFile(selected);
  }
  function openFile(name) {
    project.current = name;
    codeLabel.textContent = 'Edit ' + name;
    const onlyEntry = entry.length === 1 && name === entry.value;
    get('remove').disabled = onlyEntry;
    get('remove').title = onlyEntry ? 'Keep one script as the entry file.' : 'Delete ' + name;
    setCode(project.files[name]);
  }
  function saveFile() {
    if (editor.value.length > 16384) {
      editor.setCustomValidity('Shorten this file to 16,384 characters before switching.');
      editor.reportValidity();
      editor.setCustomValidity('');
      return false;
    }
    project.files[project.current] = editor.value;
    return true;
  }
  files.onchange = () => {
    if (saveFile()) openFile(files.value);
    else files.value = project.current;
  };
  function addFile(open) {
    add.hidden = !open;
    get('new').setAttribute('aria-expanded', open);
    filename.value = '';
    filename.setCustomValidity('');
    if (open) filename.focus();
  }
  get('new').onclick = () => addFile(add.hidden);
  get('cancel').onclick = () => { addFile(false); get('new').focus(); };
  filename.oninput = () => filename.setCustomValidity('');
  filename.onkeydown = event => { if (event.key === 'Escape') get('cancel').click(); };
  add.onsubmit = event => {
    event.preventDefault();
    const name = filename.value.trim();
    if (Object.hasOwn(project.files, name)) filename.setCustomValidity('That file already exists.');
    else if (!name || /[\\:\x00-\x1f]/.test(name) || name.split('/').some(s => !s || s === '.' || s === '..')) {
      filename.setCustomValidity('Use a relative path such as lib/format.ts.');
    } else if (Object.keys(project.files).some(path => name.startsWith(path + '/') || path.startsWith(name + '/'))) {
      filename.setCustomValidity('A file and a folder cannot share the same path.');
    }
    if (!filename.reportValidity() || !saveFile()) return;
    project.files[name] = '';
    addFile(false);
    fileList(entry.value, name);
    editor.focus();
  };
  get('remove').onclick = () => {
    const name = files.value;
    const next = entry.value === name
      ? Object.keys(project.files).find(path => path !== name && executable(path)) : entry.value;
    if (!next || !window.confirm('Delete ' + name + ' from this project?')) return;
    delete project.files[name];
    fileList(next, next);
    editor.focus();
    ready();
  };

  // Drafts live only for this page view. Keep form fields verbatim so invalid
  // package or header edits aren't lost when switching between samples.
  function select(sample) {
    if (project) {
      saveFile();
      for (const field of fields) project.inputs[field] = get(field).value;
    }
    if (!sample.project) sample.project = {
      entry: 'main.ts', files: {'main.ts': sample.source ?? sample.code.join('\n') + '\n'}
    };
    project = sample.project;
    if (!project.inputs) {
      const request = project.request || {};
      project.inputs = {
        mode: project.mode || 'script', entry: project.entry, upstream: project.upstream || '',
        argv: (project.argv || []).join('\n'), env: lines(project.env, '='),
        deps: lines(project.dependencies, '@'), method: request.method || 'GET',
        url: request.url || '/', headers: lines(request.headers, ': '), body: request.body || ''
      };
      project.files = Object.assign(Object.create(null), project.files);
    }
    fileList(project.inputs.entry, project.current || project.inputs.entry);
    for (const field of fields) get(field).value = project.inputs[field];
    panel();
    addFile(false);
    displayMode();
    showVersions();
    requestDetails.open = !!(get('body').value || get('headers').value);
  }

  function pairs(id, separator, help) {
    const map = Object.create(null);
    for (const row of get(id).value.split('\n')) {
      const line = id === 'deps' ? row.trim() : row;
      if (!line.trim()) continue;
      const at = line.indexOf(separator, id === 'deps' ? 1 : 0);
      const key = (at < 0 ? line : line.slice(0, at)).trim();
      if (!key || (at < 0 && id !== 'deps')) {
        if (id === 'headers') requestDetails.open = true;
        else panel(id === 'deps' ? 'npm' : 'args');
        get(id).focus();
        throw new Error(help);
      }
      const value = at < 0 ? 'latest' : line.slice(at + 1);
      map[key] = id === 'env' ? value : value.trim();
    }
    return map;
  }
  // Prepare only the interpreter the initial example will use. A single
  // plain TypeScript script needs no bundler or project runtime.
  function plainScript() {
    return mode.value === 'script' && entry.value.endsWith('.ts') && files.length === 1 &&
      !deps.value.trim() && !/\b(?:import|export|require|await)\b/.test(editor.value);
  }
  function input() {
    if (!saveFile()) throw new Error('Use at most 16,384 characters per file.');
    const source = project.files[entry.value];
    if (!source?.trim()) throw new Error('Write some code in ' + entry.value + ' before running.');
    if (plainScript()) return source;
    const result = {
      mode: mode.value, entry: entry.value, files: project.files,
      dependencies: pairs('deps', '@')
    };
    if (mode.value !== 'script' && upstream.value) result.upstream = upstream.value;
    if (mode.value === 'node') {
      result.argv = get('argv').value.split('\n').filter(Boolean);
      result.env = pairs('env', '=', 'Enter one NAME=value per environment line.');
    } else if (mode.value === 'http') {
      result.request = {
        method: method.value, url: get('url').value.trim() || '/',
        headers: pairs('headers', ':', 'Each request header needs a name and a colon.'),
        body: get('body-field').hidden ? '' : get('body').value
      };
    }
    if (Object.values(project.files).reduce((n, text) => n + text.length, 0) > 131072) {
      throw new Error('Use at most 131,072 characters across project files.');
    }
    return result;
  }

  function output(result) {
    const {response, changes, lock} = result || {};
    if (result) showVersions(lock || {});
    const box = get('response');
    if (response || !box.hidden) {
      box.hidden = !response;
      get('http-status').textContent = response ? 'HTTP ' + response.status : '';
      get('http-headers').textContent = lines(response?.headers, ': ');
      get('http-body').textContent = response?.body || '';
    }
    const changed = Object.entries(changes || {});
    const container = get('changes');
    container.hidden = !changed.length;
    container.replaceChildren();
    for (const [name, content] of changed) {
      const detail = document.createElement('details');
      const title = document.createElement('summary');
      title.textContent = (content == null ? 'Deleted ' : 'Wrote ') + name;
      detail.append(title);
      if (content != null) {
        const body = document.createElement('pre');
        body.textContent = content;
        detail.append(body);
        detail.open = changed.length === 1;
      }
      container.append(detail);
    }
    out.scrollTop = 0;
  }
  let running;
  function busy(on) {
    if (running === on) return;
    running = on;
    for (const control of controls) control.disabled = on;
    if (!on && project) {
      files.disabled = files.length === 1;
      get('remove').disabled = entry.length === 1 && files.value === entry.value;
    }
    if (location.protocol === 'file:') get('send').disabled = true;
  }
  busy(false);
  return {select, input, output, busy, plainScript, isHTTP: () => mode.value === 'http'};
}
