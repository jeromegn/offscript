// A small Node server that trains the shared runtime's block order (node.rs).
// It exercises common language, node:http and web APIs on synthetic data. It is
// not a benchmark, and must not be tuned to one.
import { AsyncLocalStorage } from 'node:async_hooks';
import { Buffer, isAscii, isUtf8 } from 'node:buffer';
import { createServer } from 'node:http';

class Fault extends Error {
  constructor(status, message, detail) {
    super(message);
    this.name = 'Fault';
    this.status = status;
    this.detail = detail;
  }
}

const scope = new AsyncLocalStorage();
const tenantScope = new AsyncLocalStorage();
const renderScope = new AsyncLocalStorage();
const currentTrace = () => scope.getStore()?.trace ?? 'none';
const currentContextTag = () =>
  `${scope.getStore()?.trace ?? 'none'}:${tenantScope.getStore()?.tenant ?? 'public'}:${renderScope.getStore()?.pass ?? 0}`;

// Escaped templates.
const entities = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
const escapeText = value => String(value).replace(/[&<>"']/g, c => entities[c]);

class Markup {
  constructor(source) { this.source = source; }
  toString() { return this.source; }
}
const flatten = value =>
  value === null || value === undefined || value === false ? ''
    : value instanceof Markup ? value.source
      : Array.isArray(value) ? value.map(flatten).join('')
        : escapeText(value);
const html = (strings, ...values) =>
  new Markup(strings.reduce((out, part, i) => out + flatten(values[i - 1]) + part));

const attributes = bag => new Markup(Object.entries(bag)
  .filter(([, value]) => value !== undefined && value !== false)
  .map(([name, value]) => value === true ? ' ' + name : ` ${name}="${escapeText(value)}"`).join(''));

const card = ({ title, text, open }) => html`
<details${attributes({ class: 'card', open, 'data-size': text.length })}><summary>${title}</summary>
${text.split('\n').map(line => html`<p>${line}</p>`)}</details>`;

const table = (heads, rows) => rows.length === 0 ? html`<p>Empty</p>` : html`
<table><thead><tr>${heads.map(head => html`<th>${head}</th>`)}</tr></thead>
<tbody>${rows.map((row, i) => html`<tr${attributes({ class: i % 2 ? 'odd' : 'even' })}>${row.map(cell => html`<td>${cell}</td>`)}</tr>`)}</tbody></table>`;

const page = ({ title, theme = 'plain', body }) => String(html`<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>${title}</title></head>
<body${attributes({ class: 'theme-' + theme })}>${body}</body></html>`);

// Synthetic shelf records from a small linear congruential generator.
let state = 7919;
const roll = n => (state = (Math.imul(state, 1103515245) + 12345) & 0x7fffffff) % n;
const pick = list => list[roll(list.length)];
const syllables = 'ba ke li mo nu ra se ti vo zu'.split(' ');
const word = n => Array.from({ length: n }, () => pick(syllables)).join('');

const areas = ['north', 'south', 'east', 'west'];
const marks = ['fragile', 'bulk', 'new', 'R&D', '<rare>', 'été'];

class Item {
  constructor(id) {
    this.id = id;
    this.label = word(2 + roll(2)) + ' ' + word(2);
    this.area = pick(areas);
    this.cents = 100 + roll(90000);
    this.marks = new Set([pick(marks), pick(marks)]);
    this.added = new Date(Date.UTC(2019, roll(60), 1 + roll(28), roll(24)));
    this.size = { width: 1 + roll(50), depth: 1 + roll(50) };
  }
  get price() { return (this.cents / 100).toFixed(2); }
  toJSON() {
    const { id, label, area, price, size } = this;
    return { id, label, area, price, marks: [...this.marks], added: this.added.toISOString(), size: { ...size } };
  }
}

const items = Array.from({ length: 96 }, (_, i) => new Item(i + 1));
const byId = new Map(items.map(item => [item.id, item]));

// Polymorphic plain-object shapes, prototype chains, collections and proxies.
class BaseRecord {
  constructor(id, title, flags) {
    this.kind = 'base';
    this.id = id;
    this.title = title;
    this.flags = flags;
  }
  get summary() { return `${this.kind}:${this.id}:${this.title}`; }
  describe(prefix) { return prefix + '#' + this.id + '=' + this.title; }
}
class TaggedRecord extends BaseRecord {
  constructor(id, title, flags, badge) {
    super(id, title, flags);
    this.kind = 'tagged';
    this.badge = badge;
  }
  describe(prefix) { return `${prefix}[${this.badge}]#${this.id}:${this.title}`; }
}

const catalogRecords = Array.from({ length: 24 }, (_, i) => {
  const id = i + 1;
  const flags = (id * 13) & 0x3f;
  switch (i % 6) {
    case 0: return { kind: 'doc', id, title: word(2), flags, meta: { rev: id }, describe(p) { return p + ':' + this.title; } };
    case 1: return { kind: 'asset', id, label: word(2), weight: id * 3, note: pick(marks), flags, describe(p) { return p + ':' + this.label; } };
    case 2: return { kind: 'route', id, path: '/' + word(2), status: 200, tags: [pick(areas), pick(marks)], flags, describe(p) { return p + ':' + this.path; } };
    case 3: return { kind: 'metric', id, name: word(2), score: id * 7, active: (id & 1) === 1, flags, describe(p) { return p + ':' + this.name; } };
    case 4: return new BaseRecord(id, word(2), flags);
    default: return new TaggedRecord(id, word(2), flags, pick(areas));
  }
});

// Small (3), medium (6 -> 4..7 indexed table), and larger (24) Maps and Sets.
const smallMap = new Map([['north', 1], ['south', 2], ['east', 3]]);
const smallSet = new Set(['alpha', 'beta', 'gamma']);
const mediumMap = new Map([
  ['slot_0', 10], ['slot_1', 20], ['slot_2', 30],
  ['slot_3', 40], ['slot_4', 50], ['slot_5', 60],
]);
const mediumSet = new Set(['north', 'south', 'east', 'west', 'bulk', 'new']);
const largeMap = new Map(catalogRecords.map(r => ['rec_' + r.id, r]));
const largeSet = new Set(catalogRecords.map(r => 'rec_' + r.id));

const scalarOps0 = [() => 1, () => 2, () => 3];
const scalarOps1 = [x => x + 1, x => x * 2, x => (x ^ 5) & 0xff];
const scalarOps2 = [(a, b) => a + b, (a, b) => (a | b) & 0x7f, (a, b) => a - b];
const scalarOps3 = [(a, b, c) => a + b + c, (a, b, c) => ((a & b) | c) >>> 0, (a, b, c) => a * 2 + b - c];
const polyAdd = (a, b) => a + b;
const polyBitAnd = (a, b) => a & b;
const checkHasOwn = Object.hasOwn;

function combineSpread(...parts) {
  let acc = 0;
  for (const part of parts) acc = (acc + (part | 0)) & 0x7fffffff;
  return acc;
}

function formatSpread(head, ...tail) {
  return head + ':' + tail.join('/');
}

const invalidUtf8Sample = Uint8Array.from([0xff, 0xfe, 0x80]);

// The same server through web-standard Request, Response, Headers and streams.
const encoder = new TextEncoder();
const reads = new WeakMap();

const settings = new Proxy({ separator: '|', limit: 40 }, {
  get: (target, key, self) => Reflect.has(target, key) ? Reflect.get(target, key, self) : `no ${String(key)}`,
});

async function* pieces(text) {
  for (let i = 0, end; i < text.length; i = end) {
    end = i + settings.limit;
    if (text.codePointAt(end - 1) > 0xffff) end++; // keep surrogate pairs together
    yield text.slice(i, end);
  }
}

async function respond(request) {
  const { pathname, searchParams } = new URL(request.url);
  const { message, repeat = 1, tags = [] } = await request.json();
  reads.set(request, tags.length);
  const headers = new Headers({ 'content-type': 'text/plain; charset=utf-8' });
  headers.append('x-tags', tags.map(encodeURIComponent).join(' '));
  headers.set('x-count', String(reads.get(request)));
  const channel = decodeURIComponent(pathname.split('/').at(-1));
  const text = Array(repeat).fill([channel, searchParams.get('mode') ?? settings.mode, message].join(settings.separator)).join('\n');
  const source = pieces(text);
  const stream = new ReadableStream({
    async pull(controller) {
      const { value, done } = await source.next();
      done ? controller.close() : controller.enqueue(encoder.encode(value));
    },
  });
  return new Response(stream, { status: 202, headers });
}

async function answer(ctx) {
  const headers = new Headers();
  for (const [name, value] of Object.entries(ctx.req.headers)) {
    if (name.startsWith('x-') || name === 'content-type') headers.set(name, value);
  }
  const response = await respond(new Request(ctx.address, { method: 'POST', headers, body: JSON.stringify(ctx.body) }));
  return { status: response.status, headers: Object.fromEntries(response.headers), chunks: drain(response.body.getReader()) };
}

async function* drain(reader) {
  for (;;) {
    const { value, done } = await reader.read();
    if (done) return;
    yield value;
  }
}

const orders = {
  label: (a, b) => a.label < b.label ? -1 : a.label > b.label ? 1 : a.id - b.id,
  price: (a, b) => a.cents - b.cents || a.id - b.id,
  added: (a, b) => a.added - b.added || a.id - b.id,
};
const whole = (text, fallback, low, high) => {
  const n = Number.parseInt(text ?? fallback, 10);
  if (Number.isNaN(n)) throw new Fault(422, 'expected a number', { got: text });
  return Math.min(high, Math.max(low, n));
};

function shelf({ params, query }) {
  const order = orders[query.get('order') ?? 'label'];
  if (!order) throw new Fault(422, 'unknown order', { choices: Object.keys(orders) });
  const marks = query.getAll('mark');
  const count = whole(query.get('count'), 8, 1, 24);
  const skip = whole(query.get('skip'), 0, 0, 1000);
  const found = items.filter(item => item.area === params.area && marks.every(mark => item.marks.has(mark)));
  const totals = found.reduce((sum, item) => {
    for (const mark of item.marks) sum[mark] = (sum[mark] ?? 0) + item.cents;
    return sum;
  }, {});
  return { json: { area: params.area, matched: found.length, totals, rows: found.sort(order).slice(skip, skip + count) } };
}

async function lookup(id) {
  await null;
  const item = byId.get(id);
  if (!item) throw new Fault(404, 'unknown item', { id });
  return item;
}

async function compare({ params }) {
  const ids = params.ids.split(',').map(Number);
  const settled = await Promise.allSettled(ids.map(lookup));
  const rows = settled.map((r, i) => r.status === 'fulfilled'
    ? { ...r.value.toJSON(), volume: r.value.size.width * r.value.size.depth }
    : { id: ids[i], missing: r.reason.message });
  return { json: { trace: currentTrace(), rows } };
}

function notice({ params, query, cookies }) {
  const count = whole(query.get('items'), 6, 0, 30);
  const chosen = items.slice(0, count);
  const body = [
    card({ title: params.title, text: query.get('text') ?? '', open: query.has('open') }),
    table(['label', 'price', 'marks'], chosen.map(i => [i.label, i.price, [...i.marks].join(', ')])),
  ];
  return { type: 'text/html', text: page({ title: params.title, theme: cookies.theme, body }) };
}

function tally({ body }) {
  if (!Array.isArray(body?.samples)) throw new Fault(422, 'samples must be a list');
  const groups = new Map();
  for (const { key, value, extra = null } of body.samples) {
    if (typeof value !== 'number') throw new Fault(422, 'bad sample', { key });
    let group = groups.get(key);
    if (!group) groups.set(key, group = { values: [], extras: new Set() });
    group.values.push(value);
    if (extra !== null) group.extras.add(extra);
  }
  const summary = {};
  for (const [key, { values, extras }] of [...groups].sort(([a], [b]) => a < b ? -1 : 1)) {
    values.sort((a, b) => a - b);
    const total = values.reduce((a, b) => a + b, 0);
    summary[key] = { count: values.length, total, low: values[0], high: values.at(-1),
      middle: values[values.length >> 1], extras: [...extras].sort() };
  }
  return { status: 201, json: { summary, options: { depth: 1, ...body.options } } };
}

const rules = {
  email: value => /^[^\s@]+@[^\s@]+\.[a-z]{2,}$/i.test(value),
  quantity: value => /^\d{1,4}$/.test(value) && Number(value) > 0,
  comment: value => value.length <= 200,
};
function submit({ body }) {
  if (!(body instanceof URLSearchParams)) throw new Fault(415, 'form expected');
  const values = Object.fromEntries(body);
  const rejected = Object.entries(rules).filter(([field, ok]) => !ok(values[field] ?? '')).map(([field]) => field);
  if (rejected.length) return { status: 422, json: { rejected, values } };
  const target = '/notice/' + encodeURIComponent(values.comment || 'saved') + '?' + new URLSearchParams({ items: values.quantity });
  return { status: 303, headers: { Location: target, 'Set-Cookie': ['draft=; Max-Age=0', 'last=' + encodeURIComponent(values.email)] }, text: '' };
}

function words({ body }) {
  const text = String(body).normalize('NFC');
  const counts = new Map();
  for (const [token] of text.toLowerCase().matchAll(/[\p{L}\p{N}]+/gu)) counts.set(token, (counts.get(token) ?? 0) + 1);
  const ranked = [...counts].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1));
  const lines = text.split(/\r?\n/);
  return { json: {
    lines: lines.length, distinct: counts.size, ranked,
    slug: text.slice(0, 60).toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, ''),
    padded: lines.map((line, i) => String(i + 1).padStart(3, '0') + ' ' + line.trim()),
    encoded: Buffer.from(text).toString('base64'), points: [...text].length,
  } };
}

async function* rowsAsText(from, count) {
  for (let i = 0; i < count; i++) {
    const item = byId.get((from + i - 1) % items.length + 1);
    if (i % 4 === 3) await new Promise(resolve => setImmediate(resolve));
    yield `${item.id};${item.label.toUpperCase()};${item.price}\n`;
  }
}
const listing = ({ params, query }) => ({
  headers: { 'Content-Type': 'text/csv; charset=utf-8' },
  chunks: rowsAsText(whole(params.from, 1, 1, 96), whole(query.get('count'), 10, 1, 40)),
});

async function catalog({ params, query }) {
  const start = whole(query.get('start'), 0, 0, 18);
  const take = whole(query.get('take'), 6, 1, 12);
  const slice = catalogRecords.slice(start, start + take);
  const seed = whole(query.get('seed'), 3, 0, 31);

  return renderScope.run({ pass: 1, group: params.group }, async () => {
    const snap = AsyncLocalStorage.snapshot();
    await Promise.resolve();
    const ctxBefore = snap(() => currentContextTag());
    const exited = renderScope.exit(() => renderScope.getStore() === undefined);
    const ctxAfter = currentContextTag();

    // Polymorphic shapes, absent-chain misses, prototype getters, in / hasOwn,
    // enumerated + dynamic atomized string keys, method dispatch, scalar calls,
    // spread calls, and bitmask/mixed '+' operators.
    const dict = { keep_0: 1, keep_1: 2, drop_me: 3 };
    delete dict.drop_me;
    const nullMap = Object.create(null);
    nullMap.alpha = 11;
    nullMap.beta = 22;

    let score = 0;
    let keyChars = 0;
    let presentHits = 0;
    const described = [];
    const argsNum = [seed, take, start + 1];

    for (const rec of slice) {
      // Polymorphic present & absent optional properties (fs_read_compact_miss).
      const primary = rec.title ?? rec.label ?? rec.name ?? rec.path ?? '';
      const absent = rec.deprecated ?? rec.redirect ?? rec.fallback ?? rec.alias ?? '';
      const summary = rec.summary ?? '';
      if ('note' in rec) presentHits++;
      if ('deprecated' in rec) presentHits++;
      if ('summary' in rec) presentHits++;
      if (Object.hasOwn(rec, 'id')) presentHits++;
      if (Object.hasOwn(rec, 'missingOpt')) presentHits++;
      if (Object.prototype.hasOwnProperty.call(rec, 'flags')) presentHits++;
      if (checkHasOwn(rec, 'id')) presentHits++;
      if (rec.hasOwnProperty('kind')) presentHits++;

      // Dynamic & enumerated string keys (fs_enumerated_name, $String.$length_box).
      const copied = {};
      for (const k in rec) {
        keyChars += k.length;
        const v = rec[k];
        if (typeof v === 'string' || typeof v === 'number') copied[k] = v;
      }
      copied['dyn_' + (rec.id & 3)] = rec.id;
      const ownKeys = Object.keys(copied);
      for (const k of ownKeys) {
        keyChars += k.length;
        if (checkHasOwn(copied, k)) score += 1;
      }
      const dynHit = 'keep_' + (rec.id & 1);
      const dynMiss = 'miss_' + rec.id;
      score += (dict[dynHit] ?? 0) + (dict[dynMiss] ?? 0) + (nullMap[primary] ?? 0);

      // Polymorphic method dispatch & 0/1/2/3-arg scalar callbacks + spread calls.
      described.push(rec.describe(params.group));
      const idx = rec.id % 3;
      const a0 = scalarOps0[idx]();
      const a1 = scalarOps1[idx](rec.flags);
      const a2 = scalarOps2[idx](a1, seed);
      const a3 = scalarOps3[idx](a0, a2, rec.id);
      const spreadSum = combineSpread(...argsNum, a3);
      const maskCheck = (polyBitAnd(rec.flags, 0x0f) | (seed & 0x07)) ^ (polyBitAnd(rec.active, 1) << 1);
      const tagLen = polyAdd(polyAdd(primary, ':'), polyAdd(rec.id, score & 7)).length;
      score += (spreadSum + maskCheck + tagLen + absent.length + summary.length) & 0xffff;
    }

    // Collections across small (3), medium (6 -> 4..7 indexed), and large (24) tables.
    let colHits = 0;
    const scratchMap = new Map([['k_0', 1], ['k_1', 2], ['k_2', 3], ['k_3', 4], ['k_4', 5]]);
    const scratchSet = new Set(['s_0', 's_1', 's_2', 's_3', 's_4']);
    for (let i = 0; i < 6; i++) {
      const slotKey = 'slot_' + i;
      const missKey = 'absent_' + i;
      const recKey = 'rec_' + (1 + ((start + i) % 24));
      if (smallMap.has(areas[i % 4])) colHits += smallMap.get(areas[i % 4]) ?? 0;
      if (smallSet.has(i % 2 === 0 ? 'alpha' : 'missing')) colHits++;
      if (mediumMap.has(slotKey)) colHits += mediumMap.get(slotKey);
      if (mediumMap.has(missKey)) colHits++;
      if (mediumSet.has(areas[i % 4])) colHits++;
      if (mediumSet.has(missKey)) colHits++;
      if (largeMap.has(recKey)) colHits += largeMap.get(recKey).id;
      if (largeMap.has(missKey)) colHits++;
      if (largeSet.has(recKey)) colHits++;
      const sk = 'k_' + (i % 5);
      scratchMap.set(sk, (scratchMap.get(sk) ?? 0) + 1);
      if (scratchSet.has('s_' + (i % 5))) colHits++;
    }
    scratchMap.delete('k_4');
    scratchSet.delete('s_4');

    // Plain-target Proxy: both trapped (get/set/has/ownKeys) and trapless passthrough.
    const reactiveTarget = { count: seed, label: params.group, active: true, depth: take };
    let trapReads = 0;
    let trapWrites = 0;
    const reactive = new Proxy(reactiveTarget, {
      get(target, key, receiver) { trapReads++; return Reflect.get(target, key, receiver); },
      set(target, key, value, receiver) { trapWrites++; return Reflect.set(target, key, value, receiver); },
      has(target, key) { return Reflect.has(target, key); },
      ownKeys(target) { return Reflect.ownKeys(target); },
    });
    const passthrough = new Proxy({ count: seed + 1, label: params.group, depth: take }, {});
    const dynField = 'coun' + 't';
    reactive.count = reactive.count + 2;
    reactive[dynField] = reactive[dynField] + 1;
    passthrough.count = passthrough.count + 1;
    const proxyChecks = [
      'count' in reactive,
      'missing' in reactive,
      dynField in reactive,
      'count' in passthrough,
      'missing' in passthrough,
      Reflect.has(reactive, 'label'),
      Reflect.has(passthrough, 'depth'),
    ];
    const proxyKeys = Object.keys(reactive).length + Object.keys(passthrough).length;
    const proxyCopy = { ...reactive, ...passthrough };

    // Mixed '+' coercion, spread formatting, and Buffer checks (byteLength, indexOf, isUtf8, isAscii).
    const mixedLine = formatSpread(params.group, ...described.slice(0, 3)) + ':' + score + '+' + colHits;
    const buf = Buffer.from(mixedLine);
    const asciiBuf = Buffer.from('plain-ascii-' + seed);
    const sepAt = buf.indexOf(':');
    const missAt = buf.indexOf('@@@');

    return {
      json: {
        group: params.group,
        ctxBefore,
        exited,
        ctxAfter,
        score,
        keyChars,
        presentHits,
        colHits,
        proxy: {
          count: proxyCopy.count,
          trapReads,
          trapWrites,
          keys: proxyKeys,
          checks: proxyChecks,
        },
        buffer: {
          bytes: Buffer.byteLength(mixedLine),
          sepAt,
          missAt,
          utf8Ok: isUtf8(buf),
          utf8Bad: isUtf8(invalidUtf8Sample),
          asciiOk: isAscii(asciiBuf),
          asciiNo: isAscii(Buffer.from('café')),
        },
      },
    };
  });
}

async function streamPage({ params, query }) {
  const count = whole(params.count, 16, 1, 80);
  const wide = query.has('wide');
  const tag = currentContextTag();
  const body = new ReadableStream({
    start(controller) {
      controller.enqueue(encoder.encode(`<!doctype html><html><body data-ctx="${escapeText(tag)}">`));
      for (let i = 0; i < count; i++) {
        const item = byId.get((i % items.length) + 1);
        const pad = wide ? ' '.repeat(480) : '';
        controller.enqueue(
          encoder.encode(`<section data-id="${item.id}"><h2>${escapeText(item.label)}</h2><p>${item.price}${pad}</p></section>`),
        );
      }
      controller.enqueue(encoder.encode('</body></html>'));
      controller.close();
    },
  });
  return {
    headers: { 'Content-Type': 'text/html; charset=utf-8' },
    stream: body,
  };
}

const routes = [
  ['GET', '/shelves/:area', shelf],
  ['GET', '/compare/:ids', compare],
  ['GET', '/notice/:title', notice],
  ['POST', '/tally', tally],
  ['POST', '/submit', submit],
  ['POST', '/words', words],
  ['GET', '/listing/:from', listing],
  ['POST', '/relay/:channel', answer],
  ['GET', '/catalog/:group', catalog],
  ['GET', '/stream/:count', streamPage],
  ['GET', '/plan', () => ({ json: plan })],
];

// Middleware chain, routing, body decoding and response writing.
class Context {
  #cookies;
  #address;
  constructor(req, res) {
    this.req = req;
    this.res = res;
    this.method = req.method;
    this.params = {};
    this.notes = new Map();
    this.body = undefined;
  }
  get address() {
    return this.#address ??= new URL(this.req.url, 'http://' + (this.req.headers.host || 'localhost'));
  }
  get query() { return this.address.searchParams; }
  get cookies() {
    if (this.#cookies) return this.#cookies;
    const jar = Object.create(null);
    for (const part of (this.req.headers.cookie ?? '').split(';')) {
      const at = part.indexOf('=');
      if (at > 0) jar[part.slice(0, at).trim()] = decodeURIComponent(part.slice(at + 1).trim());
    }
    return this.#cookies = jar;
  }
}

const compose = steps => ctx => {
  const step = async i => i < steps.length ? steps[i](ctx, () => step(i + 1)) : undefined;
  return step(0);
};

const compiled = routes.map(([method, pattern, handler]) => {
  const names = [];
  const source = pattern.replace(/:(\w+)/g, (_, name) => (names.push(name), '([^/]+)'));
  return { method, names, handler, test: new RegExp('^' + source + '/?$') };
});

function fingerprint(text) {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 0x01000193);
  return '"' + (h >>> 0).toString(36) + '-' + text.length.toString(36) + '"';
}

async function faults(ctx, next) {
  try {
    return await next();
  } catch (error) {
    const known = error instanceof Fault;
    return {
      status: known ? error.status : 500,
      json: { error: known ? error.message : 'unexpected', kind: error.name, ...(known && error.detail) },
    };
  }
}

async function annotate(ctx, next) {
  ctx.res.setHeader('X-Trace', ctx.req.headers['x-trace'] ?? 'none');
  const reply = await next();
  ctx.notes.set('visitor', ctx.cookies.visitor ?? 'guest');
  ctx.res.setHeader('X-Notes', [...ctx.notes].map(([k, v]) => k + '=' + encodeURIComponent(v)).join(','));
  return reply;
}

async function negotiate(ctx, next) {
  const wanted = (ctx.req.headers['accept-language'] ?? 'en').split(',').map(entry => {
    const [tag, ...options] = entry.trim().split(';');
    const quality = options.find(o => o.trim().startsWith('q='));
    return { tag: tag.toLowerCase(), q: quality ? Number.parseFloat(quality.trim().slice(2)) : 1 };
  }).filter(({ q }) => q > 0).sort((a, b) => b.q - a.q);
  ctx.notes.set('language', wanted.length ? wanted[0].tag : 'en');
  return next();
}

async function decode(ctx, next) {
  if (ctx.method === 'POST') {
    const parts = [];
    let size = 0;
    for await (const part of ctx.req) {
      if ((size += part.length) > 65536) throw new Fault(413, 'body too large');
      parts.push(part);
    }
    const text = Buffer.concat(parts).toString('utf8');
    const type = (ctx.req.headers['content-type'] ?? '').split(';', 1)[0].trim();
    if (type === 'application/json') {
      try { ctx.body = JSON.parse(text); }
      catch { throw new Fault(400, 'malformed json', { size }); }
    } else if (type === 'application/x-www-form-urlencoded') ctx.body = new URLSearchParams(text);
    else ctx.body = text;
  }
  return next();
}

async function route(ctx) {
  const path = ctx.address.pathname;
  let allowed;
  for (const { method, names, handler, test } of compiled) {
    const match = test.exec(path);
    if (!match) continue;
    if (method !== (ctx.method === 'HEAD' ? 'GET' : ctx.method)) { (allowed ??= new Set()).add(method); continue; }
    names.forEach((name, i) => { ctx.params[name] = decodeURIComponent(match[i + 1]); });
    return handler(ctx);
  }
  if (allowed) throw new Fault(405, 'method not allowed', { allow: [...allowed] });
  throw new Fault(404, 'no such resource', { path });
}

async function send(ctx, reply) {
  const { res } = ctx;
  res.statusCode = reply.status ?? 200;
  for (const [name, value] of Object.entries(reply.headers ?? {})) res.setHeader(name, value);
  if (reply.stream) {
    await reply.stream.pipeTo(new WritableStream({
      write(chunk) { res.write(chunk); },
      close() { res.end(); },
    }));
    return;
  }
  if (reply.chunks) {
    for await (const chunk of reply.chunks) res.write(chunk);
    return res.end();
  }
  const isJson = reply.json !== undefined;
  const text = isJson ? JSON.stringify(reply.json) : reply.text;
  const type = isJson ? 'application/json' : reply.type ?? 'text/plain';
  const tag = fingerprint(text);
  res.setHeader('ETag', tag);
  if (res.statusCode === 200 && ctx.req.headers['if-none-match'] === tag) {
    res.statusCode = 304;
    return res.end();
  }
  res.setHeader('Content-Type', type + '; charset=utf-8');
  res.setHeader('Content-Length', Buffer.byteLength(text));
  ctx.method === 'HEAD' ? res.end() : res.end(text);
}

const pipeline = compose([annotate, faults, negotiate, decode, route]);

function dispatch(req, res) {
  return scope.run({ trace: req.headers['x-trace'] ?? 'none' }, () =>
    tenantScope.run({ tenant: req.headers['accept-language'] ?? 'en' }, async () => {
      const ctx = new Context(req, res);
      try {
        await send(ctx, await pipeline(ctx));
      } catch {
        if (!res.headersSent) res.statusCode = 500;
        res.end();
      }
    }),
  );
}

// The requests to replay, with the status each must get. Every kind has the
// same share. Do not weight them by a measurement.
const plan = [];
const draw = n => (roll(0x7fffffff) >>> 12) % n; // The low bits repeat quickly.
const one = list => list[draw(list.length)];
const vocabulary = 'amber Birch café delta <edge> fox & grid "quoted" it\'s 東京 naïve 42 🌙 pebble'.split(' ');
const say = n => Array.from({ length: n }, () => one(vocabulary)).join(' ');
const many = (n, make) => Array.from({ length: n }, (_, i) => make(i));

function add(method, path, status = 200, type, body) {
  const headers = {
    'accept-language': one(['en', 'fr;q=0.4, de', 'pt-BR,pt;q=0.8,en;q=0.2']),
    cookie: `visitor=${encodeURIComponent(say(1))}; theme=${one(['dark', 'light', 'plain'])}`,
    'x-trace': 'trace-' + plan.length,
  };
  if (type) headers['content-type'] = type;
  const step = { method, path, headers, body, status };
  plan.push(step);
  return step;
}

for (let i = 0; i < 16; i++) {
  const area = one(areas);
  const query = new URLSearchParams({ order: one(['label', 'price', 'added']), count: 1 + draw(24) });
  if (i % 3 === 0) query.set('mark', one(['R&D', 'été', '<rare>', 'bulk']));
  const path = `/shelves/${area}?${query}`;
  add(i % 8 === 7 ? 'HEAD' : 'GET', path);
  if (i % 8 !== 7) add('GET', path, 304).headers['if-none-match'] = fingerprint(JSON.stringify(shelf({ params: { area }, query }).json));

  add('GET', '/compare/' + many(1 + draw(8), () => 1 + draw(110)).join(','));

  const text = many(3, () => say(2 + draw(19))).join('\n');
  add('GET', `/notice/${encodeURIComponent(say(3))}?${new URLSearchParams({ items: draw(31), text })}`);

  const samples = many(1 + draw(50), () => ({ key: one(vocabulary), value: draw(9500) - 500, ...(draw(5) < 2 && { extra: say(1) }) }));
  add('POST', '/tally', 201, 'application/json', JSON.stringify({ samples, options: { depth: i, label: say(2) } }));

  const valid = i % 4 !== 3;
  add('POST', '/submit', valid ? 303 : 422, 'application/x-www-form-urlencoded', String(new URLSearchParams({
    email: valid ? `user${i}@example.org` : 'nobody', quantity: 1 + draw(30), comment: say(4) })));

  add('POST', '/words', 200, 'text/plain; charset=utf-8', many(1 + draw(8), () => say(1 + draw(25))).join('\n'));

  add('GET', `/listing/${1 + draw(96)}?count=${1 + draw(40)}`);

  add('POST', `/relay/${encodeURIComponent(say(2))}${i % 2 ? '?mode=direct' : ''}`, 202, 'application/json',
    JSON.stringify({ message: say(1 + draw(30)), repeat: 1 + draw(6), tags: many(i % 4, () => say(1)) }));

  add('GET', `/catalog/${one(areas)}?start=${draw(12)}&take=${4 + draw(8)}&seed=${draw(30)}`);

  add('GET', i % 4 === 0 ? `/stream/${64 + draw(16)}?wide=1` : `/stream/${12 + draw(16)}`);

  [() => add('GET', '/absent/' + i, 404), () => add('GET', '/shelves/north?count=zz', 422),
    () => add('GET', '/tally', 405), () => add('POST', '/tally', 400, 'application/json', '{"samples": [')][i % 4]();
}

createServer(dispatch).listen(0);
