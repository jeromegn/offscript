// app-templating: the string-building a page or server-side renderer does.
// A list of product records is rendered to HTML by template-literal code, by
// concatenation code, and by a small mustache-like engine (tokenize, section
// and inverted-section tree, dotted lookups, filters); plus a padded text
// report, i18n-style `{name}` interpolation and slug/case helpers.
var __bench = (function () {
  function makeRng(seed) {
    var s = seed >>> 0;
    return function () { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s / 4294967296; };
  }
  function mix(h, x) { return Math.imul(h ^ x, 16777619) >>> 0; }
  function hashString(h, str) {
    for (var i = 0; i < str.length; i++) h = mix(h, str.charCodeAt(i));
    return h;
  }

  // ---- helpers
  var ESC = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
  function escapeHtml(s) { return String(s).replace(/[&<>"']/g, function (c) { return ESC[c]; }); }
  function money(n) {
    var parts = n.toFixed(2).split('.');
    parts[0] = parts[0].replace(/\B(?=(\d{3})+(?!\d))/g, ',');
    return '$' + parts.join('.');
  }
  function pad2(n) { return String(n).padStart(2, '0'); }
  function dateStr(ts) {
    var d = new Date(ts);
    return d.getUTCFullYear() + '-' + pad2(d.getUTCMonth() + 1) + '-' + pad2(d.getUTCDate());
  }
  function slug(s) { return s.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, ''); }
  function truncate(s, n) { return s.length <= n ? s : s.slice(0, s.lastIndexOf(' ', n)) + '…'; }
  function camel(s) { return s.replace(/[-_ ]+(\w)/g, function (m, c) { return c.toUpperCase(); }); }
  function snake(s) { return s.replace(/([a-z0-9])([A-Z])/g, function (m, a, b) { return a + '_' + b.toLowerCase(); }); }
  function format(msg, vars) {
    return msg.replace(/\{(\w+)(?::(\w+))?\}/g, function (m, key, kind) {
      var v = vars[key];
      if (v === undefined) return m;
      return kind === 'money' ? money(v) : kind === 'upper' ? String(v).toUpperCase() : String(v);
    });
  }

  // ---- mustache-like engine
  var FILTERS = {
    upper: function (v) { return String(v).toUpperCase(); },
    money: function (v) { return money(Number(v)); },
    date: function (v) { return dateStr(v); },
    pad: function (v) { return String(v).padStart(5, ' '); },
    trunc: function (v) { return truncate(String(v), 40); }
  };
  var compiled = {};
  function compile(tpl) {
    if (compiled[tpl]) return compiled[tpl];
    var root = { t: 'root', children: [] }, cur = root, stack = [], pos = 0;
    while (pos < tpl.length) {
      var open = tpl.indexOf('{{', pos);
      if (open < 0) { cur.children.push({ t: 'text', v: tpl.slice(pos) }); break; }
      if (open > pos) cur.children.push({ t: 'text', v: tpl.slice(pos, open) });
      var triple = tpl.charAt(open + 2) === '{';
      var end = triple ? '}}}' : '}}';
      var close = tpl.indexOf(end, open + 2);
      if (close < 0) throw new Error('unclosed tag at ' + open);
      var tag = tpl.slice(open + (triple ? 3 : 2), close).trim();
      pos = close + end.length;
      var c = tag.charAt(0);
      if (c === '#' || c === '^') {
        var node = { t: c === '#' ? 'sec' : 'inv', key: tag.slice(1).trim(), children: [] };
        cur.children.push(node); stack.push(cur); cur = node;
      } else if (c === '/') {
        cur = stack.pop();
      } else if (c === '!') {
        // comment
      } else {
        var bits = tag.split('|');
        cur.children.push({ t: triple ? 'raw' : 'var', key: bits[0].trim(), filters: bits.slice(1).map(function (f) { return FILTERS[f.trim()]; }) });
      }
    }
    return (compiled[tpl] = root);
  }
  function lookup(stack, key) {
    if (key === '.') return stack[stack.length - 1];
    var path = key.split('.');
    for (var i = stack.length - 1; i >= 0; i--) {
      var v = stack[i];
      if (v !== null && typeof v === 'object' && path[0] in v) {
        for (var j = 0; j < path.length && v != null; j++) v = v[path[j]];
        return typeof v === 'function' ? v.call(stack[i]) : v;
      }
    }
    return undefined;
  }
  function renderNodes(nodes, stack, out) {
    for (var i = 0; i < nodes.length; i++) {
      var n = nodes[i];
      switch (n.t) {
        case 'text': out.push(n.v); break;
        case 'var': case 'raw': {
          var v = lookup(stack, n.key);
          for (var f = 0; f < n.filters.length; f++) v = n.filters[f](v);
          if (v == null) break;
          out.push(n.t === 'var' ? escapeHtml(v) : String(v));
          break;
        }
        case 'sec': {
          var s = lookup(stack, n.key);
          if (Array.isArray(s)) {
            for (var k = 0; k < s.length; k++) { stack.push(s[k]); renderNodes(n.children, stack, out); stack.pop(); }
          } else if (s) {
            stack.push(s); renderNodes(n.children, stack, out); stack.pop();
          }
          break;
        }
        case 'inv': {
          var iv = lookup(stack, n.key);
          if (!iv || (Array.isArray(iv) && iv.length === 0)) renderNodes(n.children, stack, out);
          break;
        }
      }
    }
  }
  function mustache(tpl, view) {
    var out = [];
    renderNodes(compile(tpl).children, [view], out);
    return out.join('');
  }

  var ROW_TEMPLATE =
    '<li class="product {{#featured}}featured{{/featured}}" data-id="{{id}}">\n' +
    '  <h3><a href="/p/{{slug}}">{{title}}</a></h3>\n' +
    '  <span class="price">{{price|money}}</span>{{#discount}} <s>{{list|money}}</s> -{{discount}}%{{/discount}}\n' +
    '  <p>{{{summary}}}</p>\n' +
    '  {{! the tag list }}<ul class="tags">{{#tags}}<li>{{.|upper}}</li>{{/tags}}{{^tags}}<li class="none">untagged</li>{{/tags}}</ul>\n' +
    '  <footer>{{seller.name}} ({{seller.country}}) &middot; added {{added|date}} &middot; stock {{stock|pad}}</footer>\n' +
    '</li>\n';
  var PAGE_TEMPLATE = '<section id="{{id}}"><h2>{{heading}}</h2><ul>{{#rows}}{{> row}}{{/rows}}</ul></section>';

  // ---- data
  var WORDS = ('crisp vintage solar smart ergonomic bamboo titanium nordic compact wireless modular rapid silent cedar copper lunar ' +
    'portable foldable garden studio kitchen travel urban desk lamp chair kettle bottle jacket speaker camera tripod bag').split(' ');
  var CHARS = ['"quoted"', "O'Brien's", 'R&D', '<b>bold</b>', 'a > b', '100%', 'x < y', 'plain'];
  var COUNTRIES = ['CA', 'FR', 'JP', 'US', 'PL'];
  var products;

  return {
    setup: function () {
      var rng = makeRng(4242);
      products = [];
      for (var i = 0; i < 600; i++) {
        var title = [];
        var nw = 2 + Math.floor(rng() * 3);
        for (var w = 0; w < nw; w++) title.push(WORDS[Math.floor(rng() * WORDS.length)]);
        if (rng() < 0.4) title.push(CHARS[Math.floor(rng() * CHARS.length)]);
        var list = Math.round(rng() * 250000) / 100 + 1;
        var disc = rng() < 0.35 ? 5 * (1 + Math.floor(rng() * 8)) : 0;
        var tags = [];
        var nt = Math.floor(rng() * 4);
        for (var t = 0; t < nt; t++) tags.push(WORDS[Math.floor(rng() * WORDS.length)]);
        var words = [];
        for (var d = 0; d < 14 + Math.floor(rng() * 12); d++) words.push(WORDS[Math.floor(rng() * WORDS.length)]);
        products.push({
          id: 1000 + i,
          title: title.join(' '),
          list: list,
          price: Math.round(list * (100 - disc)) / 100,
          discount: disc,
          featured: rng() < 0.1,
          tags: tags,
          stock: Math.floor(rng() * 5000),
          added: 1600000000000 + Math.floor(rng() * 86400000 * 900),
          summary: '<em>' + words.join(' ') + '</em>',
          description: words.join(' ') + '. ' + words.slice().reverse().join(' ') + '.',
          seller: { name: 'Seller ' + (i % 37), country: COUNTRIES[i % COUNTRIES.length] }
        });
        products[i].slug = slug(products[i].title) + '-' + products[i].id;
      }
      compiled = {};
      compile(ROW_TEMPLATE);
    },
    run: function () {
      var html1 = '', html2 = '', i, p;
      // 1. template literals
      var parts = [];
      for (i = 0; i < products.length; i++) {
        p = products[i];
        parts.push(`<li class="product${p.featured ? ' featured' : ''}" data-id="${p.id}">
  <h3><a href="/p/${p.slug}">${escapeHtml(p.title)}</a></h3>
  <span class="price">${money(p.price)}</span>${p.discount ? ` <s>${money(p.list)}</s> -${p.discount}%` : ''}
  <p>${p.summary}</p>
  <ul class="tags">${p.tags.length ? p.tags.map(t => `<li>${t.toUpperCase()}</li>`).join('') : '<li class="none">untagged</li>'}</ul>
  <footer>${escapeHtml(p.seller.name)} (${p.seller.country}) &middot; added ${dateStr(p.added)} &middot; stock ${String(p.stock).padStart(5, ' ')}</footer>
</li>
`);
      }
      html1 = '<ul>' + parts.join('') + '</ul>';
      // 2. concatenation with += and attribute escaping
      for (i = 0; i < products.length; i++) {
        p = products[i];
        var s = '<li class="product';
        if (p.featured) s += ' featured';
        s += '" data-id="' + p.id + '">';
        s += '<h3><a href="/p/' + escapeHtml(p.slug) + '" title="' + escapeHtml(truncate(p.description, 60)) + '">' + escapeHtml(p.title) + '</a></h3>';
        s += '<span class="price">' + money(p.price) + '</span>';
        if (p.discount) s += ' <s>' + money(p.list) + '</s> -' + p.discount + '%';
        s += '<ul>';
        for (var t = 0; t < p.tags.length; t++) s += '<li>' + p.tags[t] + '</li>';
        s += '</ul></li>';
        html2 += s;
      }
      // 3. the mustache engine, with a partial expanded into the page template
      var rows = [];
      for (i = 0; i < products.length; i++) rows.push(mustache(ROW_TEMPLATE, products[i]));
      var page = mustache(PAGE_TEMPLATE.replace('{{> row}}', ROW_TEMPLATE), { id: 'all', heading: 'All <products>', rows: products.slice(0, 150) });
      // 4. padded text report
      var lines = ['ID'.padEnd(6) + 'Title'.padEnd(34) + 'Price'.padStart(12) + 'Stock'.padStart(7), '-'.repeat(59)];
      for (i = 0; i < products.length; i++) {
        p = products[i];
        lines.push(String(p.id).padEnd(6) + truncate(p.title, 30).padEnd(34) + money(p.price).padStart(12) + String(p.stock).padStart(7));
      }
      var report = lines.join('\n');
      // 5. interpolation and case helpers
      var msgs = [], total = 0;
      for (i = 0; i < products.length; i++) {
        p = products[i];
        msgs.push(format('{count} items by {name:upper} from {price:money}, saved {pct}% ({missing})', { count: p.stock, name: p.seller.name, price: p.price, pct: p.discount }));
        total += camel(snake(p.title.replace(/[^\w ]/g, ''))).length;
      }
      return { html1: html1, html2: html2, rows: rows.join(''), page: page, report: report, msgs: msgs.join('|'), total: total };
    },
    check: function (r) {
      var h = 2166136261;
      var keys = ['html1', 'html2', 'rows', 'page', 'report', 'msgs'], lens = [];
      for (var i = 0; i < keys.length; i++) { h = hashString(h, r[keys[i]]); lens.push(r[keys[i]].length); }
      return lens.join(',') + ':' + r.total + ':' + h.toString(16);
    }
  };
})();
