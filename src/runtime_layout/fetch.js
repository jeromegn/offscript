// A small Fetch server that trains the shared HTTP runtime's block order
// (fetch.rs). It exercises common language and web APIs on synthetic data. It
// is not a benchmark, and must not be tuned to one.
//
// Replies must not depend on time, randomness or earlier requests. A standard
// engine gives the reference: `node src/runtime_layout/fetch.js` prints every
// reply's digest and then the EXPECTED value of fetch.rs.
'use strict';

const ORIGIN = 'http://station.invalid';

class Fault extends Error {
  constructor(status, message, detail) {
    super(message);
    this.name = 'Fault';
    this.status = status;
    this.detail = detail;
  }
}

// Synthetic records from a small linear congruential generator.
let state = 7919;
const roll = n => ((state = (Math.imul(state, 1103515245) + 12345) & 0x7fffffff) >>> 12) % n;
const one = list => list[roll(list.length)];
const many = (n, make) => Array.from({ length: n }, (_, i) => make(i));
const vocabulary = 'amber Birch café delta <edge> fox & grid "quoted" it\'s 東京 naïve 42 🌙 pebble'.split(' ');
const say = n => many(n, () => one(vocabulary)).join(' ');
const regions = ['coast', 'forest', 'plain', 'ridge'];

class Station {
  #secret;
  constructor(id) {
    this.id = id;
    this.name = say(2) + ' ' + id;
    this.region = one(regions);
    this.height = roll(40000) / 16;
    this.flags = new Set([one(vocabulary), one(vocabulary)]);
    this.opened = new Date(Date.UTC(1990, roll(300), 1 + roll(28), roll(24)));
    this.samples = many(8 + roll(24), () => (roll(2000) - 1000) / 8);
    if (id % 3 === 0) this.note = say(4); // a second object layout
    this.#secret = id * 7;
  }
  get mean() { return this.samples.reduce((sum, x) => sum + x, 0) / this.samples.length; }
  owns(key) { return this.#secret === key; }
  toJSON() {
    const { id, name, region, height, note = null } = this;
    return { id, name, region, height, note, flags: [...this.flags], opened: this.opened.toISOString(), mean: +this.mean.toFixed(3) };
  }
}
class Relay extends Station {
  constructor(id, target) { super(id); this.target = target; }
  toJSON() { return { ...super.toJSON(), target: this.target }; }
}
const stations = many(80, i => i % 5 === 4 ? new Relay(i + 1, 1 + roll(80)) : new Station(i + 1));
const byId = new Map(stations.map(station => [station.id, station]));

// Router: literal segments first, then one parameter per level.
const root = { next: Object.create(null), param: null, methods: null };
function route(method, pattern, ...steps) {
  let node = root;
  const names = [];
  for (const part of pattern.split('/').filter(Boolean)) {
    if (part[0] === ':') {
      names.push(part.slice(1));
      node = node.param ??= { next: Object.create(null), param: null, methods: null };
    } else node = node.next[part] ??= { next: Object.create(null), param: null, methods: null };
  }
  (node.methods ??= {})[method] = { names, steps };
}
function find(method, path) {
  const values = [];
  let node = root;
  for (const part of path.split('/')) {
    if (part === '') continue;
    if (part in node.next) node = node.next[part];
    else if (node.param) { node = node.param; values.push(decodeURIComponent(part)); }
    else throw new Fault(404, 'no such resource', { path });
  }
  if (!node.methods) throw new Fault(404, 'no such resource', { path });
  const found = node.methods[method === 'HEAD' ? 'GET' : method];
  if (!found) throw new Fault(405, 'method not allowed', { allow: Object.keys(node.methods).sort() });
  const params = {};
  found.names.forEach((name, i) => { params[name] = values[i]; });
  return { steps: found.steps, params };
}

class Context {
  #cookies;
  constructor(request) {
    this.request = request;
    this.url = new URL(request.url);
    this.headers = new Headers();
    this.params = undefined;
    this.store = new Map();
  }
  get query() { return this.url.searchParams; }
  get cookies() {
    if (this.#cookies) return this.#cookies;
    const jar = Object.create(null);
    for (const part of (this.request.headers.get('cookie') ?? '').split(';')) {
      const at = part.indexOf('=');
      if (at > 0) jar[part.slice(0, at).trim()] = decodeURIComponent(part.slice(at + 1).trim());
    }
    return this.#cookies = jar;
  }
  integer(name, fallback, low, high) {
    const text = this.query.get(name);
    if (text === null) return fallback;
    if (!/^-?\d+$/.test(text)) throw new Fault(422, 'expected an integer', { name, text });
    return Math.min(high, Math.max(low, Number.parseInt(text, 10)));
  }
  send(body, type, status = 200) {
    this.headers.set('content-type', type);
    return new Response(this.request.method === 'HEAD' ? null : body, { status, headers: this.headers });
  }
  json(value, status) { return this.send(JSON.stringify(value), 'application/json', status); }
  text(value, status) { return this.send(value, 'text/plain; charset=utf-8', status); }
}

const compose = steps => ctx => {
  const run = async i => i < steps.length ? steps[i](ctx, () => run(i + 1)) : undefined;
  return run(0);
};
const chains = new WeakMap();

async function guard(ctx, next) {
  try {
    return await next();
  } catch (error) {
    const known = error instanceof Fault;
    return ctx.json({ error: known ? error.message : 'unexpected', kind: error.name, ...(known && error.detail) }, known ? error.status : 500);
  }
}
async function annotate(ctx, next) {
  const language = (ctx.request.headers.get('accept-language') ?? 'en').split(',').map(entry => {
    const [tag, quality] = entry.trim().split(';q=');
    return { tag: tag.toLowerCase(), q: quality === undefined ? 1 : Number(quality) };
  }).filter(({ q }) => q > 0).sort((a, b) => b.q - a.q)[0]?.tag ?? 'en';
  ctx.store.set('language', language).set('visitor', ctx.cookies.visitor ?? 'guest');
  const response = await next();
  for (const [key, value] of ctx.store) response.headers.append('x-notes', key + '=' + encodeURIComponent(value));
  if (ctx.request.headers.has('x-trace')) response.headers.set('X-Trace', ctx.request.headers.get('X-TRACE'));
  return response;
}
async function dispatch(ctx) {
  const { steps, params } = find(ctx.request.method, ctx.url.pathname);
  ctx.params = params;
  let chain = chains.get(steps);
  if (!chain) chains.set(steps, chain = compose(steps));
  return chain(ctx);
}
const pipeline = compose([annotate, guard, dispatch]);
const handle = request => pipeline(new Context(request));

function fingerprint(text) {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 0x01000193);
  return '"' + (h >>> 0).toString(36) + '-' + text.length.toString(36) + '"';
}
async function tagged(ctx, next) {
  const response = await next();
  const text = await response.text();
  const tag = fingerprint(text);
  const headers = new Headers([...response.headers, ['etag', tag]]);
  return ctx.request.headers.get('if-none-match') === tag
    ? new Response(null, { status: 304, headers }) : new Response(text, { status: response.status, headers });
}
async function body(ctx, next) {
  const type = (ctx.request.headers.get('content-type') ?? '').split(';', 1)[0].trim();
  if (type === 'application/json') {
    try { ctx.body = await ctx.request.json(); }
    catch (error) {
      if (error instanceof SyntaxError) throw new Fault(400, 'malformed json');
      throw error;
    }
  } else if (type === 'application/x-www-form-urlencoded') ctx.body = new URLSearchParams(await ctx.request.text());
  else ctx.body = await ctx.request.text();
  return next();
}

const orders = {
  name: (a, b) => a.name < b.name ? -1 : a.name > b.name ? 1 : a.id - b.id,
  height: (a, b) => a.height - b.height || a.id - b.id,
  opened: (a, b) => b.opened - a.opened || a.id - b.id,
};
route('GET', '/hello', ctx => ctx.text('Hello, ' + (ctx.query.get('to') || 'world') + '!'));
route('GET', '/stations', tagged, ctx => {
  const order = orders[ctx.query.get('order') ?? 'name'];
  if (!order) throw new Fault(422, 'unknown order', { choices: Object.keys(orders) });
  const wanted = ctx.query.getAll('flag'), limit = ctx.integer('limit', 8, 1, 30), region = ctx.query.get('region');
  const found = stations.filter(s => (!region || s.region === region) && wanted.every(flag => s.flags.has(flag)));
  const totals = {};
  for (const { region, height } of found) totals[region] = (totals[region] ?? 0) + height;
  const next = new URL(ctx.url);
  next.searchParams.set('limit', limit * 2);
  return ctx.json({ matched: found.length, totals, rows: found.sort(order).slice(0, limit), next: next.pathname + next.search });
});
route('GET', '/stations/:id', async ctx => {
  const station = byId.get(Number(ctx.params.id));
  await null;
  if (!station) throw new Fault(404, 'unknown station', { id: ctx.params.id });
  return ctx.json({ ...station.toJSON(), relay: station instanceof Relay, key: station.owns(station.id * 7) });
});

// Typed arrays, numbers and formatting.
route('GET', '/stations/:id/series', ctx => {
  const { samples } = byId.get(Number(ctx.params.id)) ?? { samples: [] };
  const wide = Float64Array.from(samples), bytes = new Uint8Array(wide.length * 4), view = new DataView(bytes.buffer);
  let low = Infinity, high = -Infinity, check = 0;
  for (let i = 0; i < wide.length; i++) {
    view.setFloat32(i * 4, wide[i], true);
    if (wide[i] < low) low = wide[i];
    if (wide[i] > high) high = wide[i];
  }
  for (const byte of bytes) check = (check << 5) - check + byte | 0;
  const window = ctx.integer('window', 3, 1, 9), smooth = [];
  for (let i = window; i <= wide.length; i++) smooth.push(Math.round(wide.subarray(i - window, i).reduce((a, b) => a + b) / window * 100) / 100);
  const bins = new Array(6);
  for (const x of samples) { const at = Math.floor((x + 125) / 50); bins[at] = (bins[at] || 0) + 1; }
  return ctx.json({ low, high, check, smooth, bins, sorted: [...samples].sort((a, b) => a - b),
    texts: samples.slice(0, 6).map(x => [x.toFixed(2), String(x), Math.abs(x).toString(16), (x | 0).toString(2).padStart(9, '.')]),
    spread: Math.sqrt(samples.reduce((sum, x) => sum + x * x, 0) / (samples.length || 1)).toFixed(4) });
});

// Escaped HTML templates.
const entities = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
const escapeText = value => String(value).replace(/[&<>"']/g, c => entities[c]);
class Markup { constructor(source) { this.source = source; } toString() { return this.source; } }
const flatten = value => value === null || value === undefined || value === false ? ''
  : value instanceof Markup ? value.source : Array.isArray(value) ? value.map(flatten).join('') : escapeText(value);
const html = (strings, ...values) => new Markup(strings.reduce((out, part, i) => out + flatten(values[i - 1]) + part));
const attributes = bag => new Markup(Object.entries(bag).filter(([, value]) => value !== undefined && value !== false)
  .map(([name, value]) => value === true ? ' ' + name : ` ${name}="${escapeText(value)}"`).join(''));
route('GET', '/pages/:title', ctx => {
  const rows = stations.slice(0, ctx.integer('rows', 6, 0, 40)), { title } = ctx.params;
  return ctx.send(String(html`<!doctype html>
<html lang="${ctx.store.get('language')}"><head><title>${title}</title></head>
<body${attributes({ class: 'theme-' + (ctx.cookies.theme ?? 'plain'), hidden: ctx.query.has('hidden'), id: undefined })}>
<h1>${title.toUpperCase()}</h1>${(ctx.query.get('text') ?? '').split('\n').map(line => html`<p>${line}</p>`)}
${rows.length === 0 ? html`<p>Empty</p>` : html`<table>${rows.map((row, i) => html`<tr${attributes({ class: i % 2 ? 'odd' : 'even' })}><td>${row.name}</td><td>${row.height.toFixed(1)}</td><td>${[...row.flags].join(', ')}</td></tr>`)}</table>`}
</body></html>`), 'text/html; charset=utf-8');
});

// Nested JSON, dictionaries, sparse and mixed arrays.
route('POST', '/reports', body, ctx => {
  if (!Array.isArray(ctx.body?.entries)) throw new Fault(422, 'entries must be a list');
  const groups = new Map(), index = {};
  for (const { key, value, tags = [], extra } of ctx.body.entries) {
    if (typeof value !== 'number') throw new Fault(422, 'bad value', { key });
    let group = groups.get(key);
    if (!group) groups.set(key, group = { values: [], tags: new Set(), extras: [] });
    group.values.push(value);
    tags.forEach(tag => { group.tags.add(tag); (index[tag] ||= []).unshift(key); });
    if (extra) group.extras.push({ ...extra, seen: group.values.length });
  }
  const summary = Object.fromEntries([...groups].sort(([a], [b]) => a < b ? -1 : 1).map(([key, { values, tags, extras }]) => {
    values.sort((a, b) => a - b);
    return [key, { count: values.length, total: values.reduce((a, b) => a + b, 0), low: values[0], high: values.at(-1), tags: [...tags].sort(), extras }];
  }));
  for (const tag in index) if (index[tag].length < 2) delete index[tag];
  const merge = (a, b) => {
    const out = Array.isArray(a) ? a.slice() : { ...a };
    for (const key of Object.keys(b)) out[key] = typeof b[key] === 'object' && b[key] !== null && out[key] ? merge(out[key], b[key]) : b[key];
    return out;
  };
  const options = merge({ depth: 1, limits: { rows: 10, wide: false }, path: ['a', 'b'] }, ctx.body.options ?? {});
  const queue = [options], shape = [];
  while (queue.length) {
    const value = queue.shift();
    shape.push(value === null ? 'null' : typeof value);
    if (typeof value === 'object' && value) queue.push(...Object.values(value));
  }
  return ctx.json({ summary, index, options, shape: shape.join() }, 201);
});

// Forms, validation and redirects.
const rules = {
  email: value => /^[^\s@]+@[^\s@]+\.[a-z]{2,}$/i.test(value),
  quantity: value => /^\d{1,4}$/.test(value) && Number(value) > 0,
  comment: value => value.length <= 200,
};
route('POST', '/orders', body, ctx => {
  if (!(ctx.body instanceof URLSearchParams)) throw new Fault(415, 'form expected');
  const values = Object.fromEntries(ctx.body);
  const rejected = Object.entries(rules).filter(([field, ok]) => !ok(values[field] ?? '')).map(([field]) => field);
  if (rejected.length) return ctx.json({ rejected, values }, 422);
  ctx.headers.set('location', '/pages/' + encodeURIComponent(values.comment) + '?' + new URLSearchParams({ rows: values.quantity }));
  ctx.headers.append('set-cookie', 'draft=; Max-Age=0');
  ctx.headers.append('set-cookie', 'last=' + encodeURIComponent(values.email));
  return ctx.text(ctx.headers.get('location'), 303);
});

// Text, regular expressions and byte encodings.
route('POST', '/words', body, ctx => {
  const text = ctx.body.normalize('NFC'), counts = new Map();
  for (const [token] of text.toLowerCase().matchAll(/[\p{L}\p{N}]+/gu)) counts.set(token, (counts.get(token) ?? 0) + 1);
  const lines = text.split(/\r?\n/), bytes = new TextEncoder().encode(text);
  let hex = '';
  for (const byte of bytes.subarray(0, 48)) hex += byte.toString(16).padStart(2, '0');
  return ctx.json({
    lines: lines.length, ranked: [...counts].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1)),
    slug: text.slice(0, 60).toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, ''),
    padded: lines.map((line, i) => String(i + 1).padStart(3, '0') + ' ' + line.trim()),
    hex, size: bytes.length, points: [...text].length, encoded: btoa(String.fromCharCode(...bytes.subarray(0, 90))),
    same: new TextDecoder().decode(bytes) === text, vowels: text.replace(/(?<vowel>[aeiou])\w/gi, '$<vowel>_').lastIndexOf('_'),
  });
});

// Streams, generators and binary bodies.
async function* listing(from, count) {
  for (let i = 0; i < count; i++) {
    const station = byId.get((from + i) % stations.length + 1);
    if (i % 4 === 3) await Promise.resolve();
    yield `${station.id};${station.name.toUpperCase()};${station.mean.toFixed(2)}\n`;
  }
}
route('GET', '/listing/:from', ctx => {
  const rows = listing(Number(ctx.params.from), ctx.integer('count', 10, 1, 40)), encoder = new TextEncoder();
  return ctx.send(new ReadableStream({
    async pull(controller) {
      const { value, done } = await rows.next();
      done ? controller.close() : controller.enqueue(encoder.encode(value));
    },
  }), 'text/csv; charset=utf-8');
});
route('POST', '/mirror', async ctx => {
  const bytes = new Uint8Array(await ctx.request.arrayBuffer());
  return ctx.send(ctx.query.has('reverse') ? bytes.reverse() : bytes, 'application/octet-stream');
});

// Timers, races, and requests to another server, which fetch.rs answers.
const sleep = (ms, value) => new Promise(resolve => setTimeout(resolve, ms, value));
route('GET', '/later/:count', async ctx => {
  const waits = many(Number(ctx.params.count), i => sleep((i * 7) % 5, i));
  const first = await Promise.race([...waits, sleep(50, 'late')]);
  const settled = await Promise.allSettled([...waits, Promise.reject(new Fault(400, 'no'))]);
  return ctx.json({ first, settled: settled.map(s => s.status === 'fulfilled' ? s.value : s.reason.message) });
});
route('POST', '/gather', body, async ctx => {
  const replies = await Promise.all(ctx.body.map(async ({ name, value }, i) => {
    const response = await fetch('http://upstream.invalid/' + encodeURIComponent(name), i % 2
      ? { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ value }) } : undefined);
    return { ok: response.ok, method: response.headers.get('x-method'), text: await response.text() };
  }));
  return ctx.json(replies);
});

// The requests to replay, with the status each must get. Every kind has the
// same share. Do not weight them by a measurement.
const plan = [];
function add(method, path, status = 200, type, body) {
  const headers = [
    ['accept', '*/*'], ['accept-language', one(['en', 'fr;q=0.4, de', 'pt-BR,pt;q=0.8,en;q=0.2'])],
    ['cookie', `visitor=${encodeURIComponent(say(1))}; theme=${one(['dark', 'light', 'plain'])}`],
  ];
  if (plan.length % 2) headers.push(['x-trace', 'trace-' + plan.length]);
  if (type) headers.push(['content-type', type]);
  plan.push({ method, path, headers, body, status });
}
for (let i = 0; i < 8; i++) {
  add('GET', i % 2 ? '/hello' : '/hello?to=' + encodeURIComponent(say(2)));
  const query = new URLSearchParams({ order: one(['name', 'height', 'opened']), limit: 1 + roll(30) });
  if (i % 2) query.set('region', one(regions));
  if (i % 4 === 2) query.append('flag', one(vocabulary));
  add(i === 7 ? 'HEAD' : 'GET', '/stations?' + query);
  add('GET', '/stations/' + (1 + roll(80)));
  add('GET', `/stations/${1 + roll(80)}/series?window=${1 + roll(9)}`);
  add('GET', `/pages/${encodeURIComponent(say(3))}?${new URLSearchParams({ rows: roll(41), text: many(3, () => say(2 + roll(12))).join('\n') })}`);
  add('POST', '/reports', 201, 'application/json', JSON.stringify({
    entries: many(1 + roll(40), j => ({ key: one(vocabulary), value: roll(8000) / 4 - 500, ...(j % 3 === 0 && { tags: say(2).split(' ') }), ...(j % 5 === 0 && { extra: { at: j, label: say(1) } }) })),
    options: { limits: { wide: i % 2 === 0 }, path: ['c'], label: say(2), none: null },
  }));
  add('POST', '/orders', i % 4 === 3 ? 422 : 303, 'application/x-www-form-urlencoded', String(new URLSearchParams({
    email: i % 4 === 3 ? 'nobody' : `user${i}@example.org`, quantity: 1 + roll(30), comment: say(4) })));
  add('POST', '/words', 200, 'text/plain; charset=utf-8', many(1 + roll(8), () => say(1 + roll(25))).join('\n'));
  add('GET', `/listing/${roll(80)}?count=${1 + roll(40)}`);
  add('POST', i % 2 ? '/mirror?reverse' : '/mirror', 200, 'application/octet-stream', 'mirror '.repeat([3, 400, 5000, 20000][i % 4]));
  add('GET', '/later/' + (1 + roll(6)));
  add('POST', '/gather', 200, 'application/json', JSON.stringify(many(1 + roll(4), j => ({ name: say(2), value: j }))));
  [() => add('GET', '/absent/' + i, 404), () => add('GET', '/stations?limit=zz', 422),
    () => add('GET', '/reports', 405), () => add('POST', '/reports', 400, 'application/json', '{"entries": [')][i % 4]();
}
route('GET', '/plan', ctx => ctx.json(plan));

// Replay the plan from a timer, without the transport. fetch.rs uses this to
// run the program in the interpreter, which only gets the first requests of a
// real server. The last timer's delay reports success.
async function rehearse(rounds, seen) {
  for (const [i, { method, path, headers, body, status }] of plan.entries()) {
    if (path === '/gather') continue; // fetch() needs an incoming request
    const response = await handle(new Request(ORIGIN + path, { method, headers, body }));
    const text = await response.text();
    if (response.status !== status || (seen[i] ??= text) !== text) throw new Error(`${method} ${path}: ${response.status} ${text}`);
  }
  setTimeout(rounds > 1 ? practise : () => {}, rounds > 1 ? 0 : 86400000, rounds - 1, seen);
}
const practise = (rounds, seen) => { rehearse(rounds, seen).catch(error => console.log('rehearsal: ' + error)); };

if (typeof serve === 'function') {
  setTimeout(practise, 0, 40, []);
  serve(handle);
} else (async () => {
  // The reference run. Digest status, content type and body as fetch.rs does.
  globalThis.fetch = async (url, { method = 'GET', body = '' } = {}) =>
    new Response(`${method} ${url} ${body}`, { headers: { 'x-method': method } });
  const encoder = new TextEncoder();
  const fnv = (h, bytes) => { for (const byte of bytes) h = Math.imul(h ^ byte, 0x01000193); return h; };
  let total = 0x811c9dc5;
  for (const { method, path, headers, body, status } of plan) {
    const response = await handle(new Request(ORIGIN + path, { method, headers, body }));
    if (response.status !== status) throw new Error(`${method} ${path}: ${response.status} ${await response.text()}`);
    const head = encoder.encode(`${response.status} ${response.headers.get('content-type')}\n`);
    const digest = fnv(fnv(0x811c9dc5, head), new Uint8Array(await response.arrayBuffer())) >>> 0;
    console.log(digest.toString(16).padStart(8, '0'), method, path);
    total = fnv(total, encoder.encode(digest.toString(16).padStart(8, '0')));
  }
  console.log('EXPECTED: 0x' + (total >>> 0).toString(16).padStart(8, '0'));
})();
