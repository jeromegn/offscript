// Server-side rendering without dependencies: a small router, an h()/vnode
// tree and renderToString with escaping, in the shape of a Hono + Preact SSR
// page. Used to compare `offscript serve` with `offscript vm serve` on the
// KVM and offscript_ring backends (docs/unikernel-cpl3-ring.md).
//
//   GET /ssr?category=compute   rendered catalog page with per-item work
//   GET /ssr?category=NAME      rendered catalog page for one category
//   GET /api/items              JSON

function h(type, props) {
  var children = [];
  for (var i = 2; i < arguments.length; i++) {
    var c = arguments[i];
    if (Array.isArray(c)) for (var j = 0; j < c.length; j++) children.push(c[j]);
    else if (c !== null && c !== undefined && c !== false) children.push(c);
  }
  return { type: type, props: props || {}, children: children };
}

// One pass, copying only around the characters that need escaping.
var ESCAPES = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
function escapeHtml(value) {
  var s = String(value), out = '', start = 0;
  for (var i = 0; i < s.length; i++) {
    var e = ESCAPES[s[i]];
    if (e === undefined) continue;
    out += s.slice(start, i) + e;
    start = i + 1;
  }
  return start === 0 ? s : out + s.slice(start);
}

var VOID = { meta: true, link: true, br: true, img: true, input: true };
function renderToString(node) {
  if (typeof node === 'string' || typeof node === 'number') return escapeHtml(node);
  if (typeof node.type === 'function') return renderToString(node.type(Object.assign({ children: node.children }, node.props)));
  var out = '<' + node.type;
  for (var key in node.props) {
    var value = node.props[key];
    if (value === true) out += ' ' + key;
    else if (value !== false && value !== null && value !== undefined) out += ' ' + key + '="' + escapeHtml(value) + '"';
  }
  out += '>';
  if (VOID[node.type]) return out;
  for (var i = 0; i < node.children.length; i++) out += renderToString(node.children[i]);
  return out + '</' + node.type + '>';
}

var CATEGORIES = ['compute', 'storage', 'network', 'database', 'ai'];
var ITEMS = [];
for (var n = 0; n < 48; n++) {
  ITEMS.push({
    id: n + 1,
    name: CATEGORIES[n % 5] + '-' + (n + 1).toString(36).padStart(3, '0'),
    category: CATEGORIES[n % 5],
    vcpus: 1 << (n % 6),
    memoryMiB: 256 << (n % 7),
    priceCents: 120 + ((n * 7919) % 4000),
    regions: ['iad', 'ord', 'cdg', 'nrt', 'syd'].slice(0, 1 + (n % 5)),
  });
}

// Deterministic per-item work: a short FNV-1a hash chain over the item's text.
function fingerprint(item) {
  var text = item.name + ':' + item.vcpus + ':' + item.memoryMiB + ':' + item.regions.join(',');
  var hash = 0x811c9dc5;
  for (var round = 0; round < 4; round++) {
    for (var i = 0; i < text.length; i++) {
      hash ^= text.charCodeAt(i) + round;
      hash = Math.imul(hash, 0x01000193) >>> 0;
    }
  }
  return hash.toString(16).padStart(8, '0');
}

function price(cents) {
  return '$' + (cents / 100).toFixed(2);
}

function Row(props) {
  var item = props.item;
  return h('tr', { class: props.index % 2 ? 'odd' : 'even', 'data-id': item.id },
    h('td', null, item.name),
    h('td', null, item.vcpus + ' vCPU'),
    h('td', null, item.memoryMiB >= 1024 ? item.memoryMiB / 1024 + ' GiB' : item.memoryMiB + ' MiB'),
    h('td', null, item.regions.map(function (r) { return h('span', { class: 'region' }, r); })),
    h('td', { class: 'price' }, price(item.priceCents)),
    props.fingerprints ? h('td', { class: 'fp' }, fingerprint(item)) : null);
}

function Page(props) {
  var total = props.items.reduce(function (sum, item) { return sum + item.priceCents; }, 0);
  return h('html', { lang: 'en' },
    h('head', null, h('meta', { charset: 'utf-8' }), h('title', null, 'Catalog: ' + props.category)),
    h('body', null,
      h('nav', null, CATEGORIES.map(function (c) {
        return h('a', { href: '/ssr?category=' + c, class: c === props.category ? 'active' : null }, c);
      })),
      h('h1', null, props.category + ' <' + props.items.length + ' items>'),
      h('table', null,
        h('thead', null, h('tr', null, ['name', 'cpu', 'memory', 'regions', 'price'].map(function (t) { return h('th', null, t); }))),
        h('tbody', null, props.items.map(function (item, index) {
          return h(Row, { item: item, index: index, fingerprints: props.category === 'compute' });
        }))),
      h('footer', null, 'total ' + price(total))));
}

var routes = [];
function get(path, handler) { routes.push({ path: path, handler: handler }); }

get('/ssr', function (url) {
  var category = url.searchParams.get('category') || 'compute';
  var items = ITEMS.filter(function (item) { return category === 'all' || item.category === category; });
  // The compute page renders every item's row twice (paged views).
  if (category === 'compute') {
    var pages = [];
    for (var p = 0; p < 2; p++) for (var i = 0; i < items.length; i++) pages.push(items[i]);
    items = pages;
  }
  var html = '<!doctype html>' + renderToString(h(Page, { category: category, items: items }));
  return new Response(html, { headers: { 'content-type': 'text/html; charset=utf-8' } });
});

get('/api/items', function () {
  return Response.json(ITEMS);
});

serve(function (request) {
  var url = new URL(request.url);
  for (var i = 0; i < routes.length; i++) {
    if (routes[i].path === url.pathname) return routes[i].handler(url, request);
  }
  return new Response('Not found', { status: 404 });
});
