// app-functional: data shaping the way Redux selectors, lodash chains and
// React render code do it. Immutable updates with spread, destructuring in
// parameters and callbacks, pipelines over arrays of nested records,
// memoized selectors built from closures, and tagged-template rendering.
var __bench = (function () {
  function makeRng(seed) {
    var s = seed >>> 0;
    return function () { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s / 4294967296; };
  }
  function mix(h, x) { return Math.imul(h ^ (x | 0), 16777619) >>> 0; }
  function hashString(h, str) {
    for (var i = 0; i < str.length; i++) h = mix(h, str.charCodeAt(i));
    return h;
  }

  // ---- a mini lodash
  const identity = x => x;
  const compose = (...fns) => x => fns.reduceRight((acc, f) => f(acc), x);
  const pipe = (...fns) => x => fns.reduce((acc, f) => f(acc), x);
  const curry = (fn, arity = fn.length) => function curried(...args) { return args.length >= arity ? fn(...args) : (...more) => curried(...args, ...more); };
  const memoize = (fn, keyFn = (...a) => a.join('|')) => { const cache = new Map(); const m = (...args) => { const k = keyFn(...args); if (!cache.has(k)) cache.set(k, fn(...args)); return cache.get(k); }; m.cache = cache; return m; };
  const once = fn => { let done = false, value; return (...a) => done ? value : (done = true, value = fn(...a)); };
  const groupBy = (xs, f) => xs.reduce((acc, x) => { const k = typeof f === 'function' ? f(x) : x[f]; (acc[k] || (acc[k] = [])).push(x); return acc; }, {});
  const countBy = (xs, f) => xs.reduce((acc, x) => { const k = f(x); acc[k] = (acc[k] || 0) + 1; return acc; }, {});
  const sumBy = (xs, f) => xs.reduce((a, x) => a + f(x), 0);
  const uniqBy = (xs, f) => { const seen = new Set(); return xs.filter(x => { const k = f(x); return seen.has(k) ? false : (seen.add(k), true); }); };
  const partition = (xs, p) => xs.reduce(([yes, no], x) => p(x) ? [[...yes, x], no] : [yes, [...no, x]], [[], []]);
  const chunk = (xs, n) => Array.from({ length: Math.ceil(xs.length / n) }, (_, i) => xs.slice(i * n, i * n + n));
  const zip = (...arrs) => Array.from({ length: Math.min(...arrs.map(a => a.length)) }, (_, i) => arrs.map(a => a[i]));
  const range = (a, b, step = 1) => Array.from({ length: Math.max(0, Math.ceil((b - a) / step)) }, (_, i) => a + i * step);
  const pick = (o, ...keys) => Object.fromEntries(keys.filter(k => k in o).map(k => [k, o[k]]));
  const omit = (o, ...keys) => Object.fromEntries(Object.entries(o).filter(([k]) => !keys.includes(k)));
  const mapValues = (o, f) => Object.fromEntries(Object.entries(o).map(([k, v]) => [k, f(v, k)]));
  const orderBy = (xs, keys, dirs = []) => xs.slice().sort((a, b) => {
    for (let i = 0; i < keys.length; i++) {
      const va = keys[i](a), vb = keys[i](b);
      if (va !== vb) return (va < vb ? -1 : 1) * (dirs[i] === 'desc' ? -1 : 1);
    }
    return 0;
  });
  const get = (o, path, dflt) => path.split('.').reduce((acc, k) => acc?.[k], o) ?? dflt;
  const flatten = xs => xs.flat();

  // ---- tagged templates
  function html(strings, ...values) {
    return strings.reduce((out, s, i) => out + s + (i < values.length ? (Array.isArray(values[i]) ? values[i].join('') : String(values[i]).replace(/[<>&]/g, c => '&#' + c.charCodeAt(0) + ';')) : ''), '');
  }
  function sql(strings, ...values) { return { text: strings.reduce((t, s, i) => t + s + (i < values.length ? '$' + (i + 1) : ''), ''), values }; }

  // ---- "reducer" style immutable updates
  function reduceOrder(state, action) {
    switch (action.type) {
      case 'ship': return { ...state, status: 'shipped', history: [...state.history, { at: action.at, status: 'shipped' }] };
      case 'cancel': return { ...state, status: 'cancelled', items: state.items.map(i => ({ ...i, qty: 0 })), history: [...state.history, { at: action.at, status: 'cancelled' }] };
      case 'tag': return { ...state, tags: [...new Set([...(state.tags || []), action.tag])] };
      default: return state;
    }
  }

  var orders;
  var TIERS = ['free', 'pro', 'team', 'enterprise'], STATUSES = ['new', 'paid', 'shipped', 'cancelled'], CITIES = ['Oslo', 'Lima', 'Pune', 'Reno', 'Kyiv', 'Bern', 'Doha'];

  return {
    setup: function () {
      var rng = makeRng(2718);
      orders = Array.from({ length: 2500 }, function (_, i) {
        var customerId = Math.floor(rng() * 400);
        return {
          id: i,
          customer: { id: customerId, name: 'cust-' + customerId, tier: TIERS[customerId % 4], address: customerId % 5 === 0 ? undefined : { city: CITIES[customerId % 7], geo: customerId % 3 === 0 ? { lat: customerId } : null } },
          items: Array.from({ length: 1 + Math.floor(rng() * 4) }, function (_, j) {
            return { sku: 'sku-' + Math.floor(rng() * 120), qty: 1 + Math.floor(rng() * 5), price: Math.floor(rng() * 9000) / 100, tags: rng() < 0.5 ? ['sale'] : rng() < 0.5 ? ['new', 'hot'] : [] };
          }),
          status: STATUSES[Math.floor(rng() * 4)],
          date: 1.6e12 + Math.floor(rng() * 4e9),
          history: []
        };
      });
    },
    run: function () {
      var out = {};
      // 1. totals per order and per customer
      var total = o => sumBy(o.items, ({ qty, price }) => qty * price);
      var withTotals = orders.map(o => ({ ...o, total: Math.round(total(o) * 100) / 100 }));
      var byCustomer = groupBy(withTotals, o => o.customer.id);
      var revenue = mapValues(byCustomer, os => Math.round(sumBy(os, o => o.total) * 100) / 100);
      var top = orderBy(Object.entries(revenue).map(([id, rev]) => ({ id: +id, rev })), [x => x.rev, x => x.id], ['desc', 'asc']).slice(0, 5);
      out.top = top.map(({ id, rev }) => id + ':' + rev).join(',');

      // 2. flatMap / filter / uniq / counts
      var lines = withTotals.flatMap(({ id, items, status }) => items.map(({ sku, qty, tags }) => ({ order: id, sku, qty, status, hot: tags.includes('hot') })));
      var skus = uniqBy(lines, l => l.sku).length;
      var hotQty = lines.filter(l => l.hot && l.status !== 'cancelled').reduce((n, { qty }) => n + qty, 0);
      var statusCounts = countBy(withTotals, o => o.status);
      var [paid, unpaid] = partition(withTotals.slice(0, 400), o => o.status === 'paid' || o.status === 'shipped');
      out.lines = [lines.length, skus, hotQty, JSON.stringify(statusCounts), paid.length, unpaid.length].join(',');

      // 3. sorting with multi-key comparators
      var sorted = orderBy(withTotals, [o => o.customer.tier, o => o.total, o => o.id], ['asc', 'desc', 'asc']);
      var byDate = withTotals.slice().sort((a, b) => a.date - b.date || a.id - b.id);
      var names = Array.from(new Set(withTotals.map(o => o.customer.name))).sort();
      out.sorted = [sorted[0].id, sorted[sorted.length - 1].id, byDate[0].id, byDate[byDate.length - 1].id, names[0], names[names.length - 1], names.length].join(',');

      // 4. search predicates and optional chaining
      var firstGeo = withTotals.find(o => o.customer.address?.geo?.lat > 100);
      var idx = withTotals.findIndex(o => o.total > 400);
      var anyBig = withTotals.some(o => o.total > 500), allPos = withTotals.every(o => o.items.length > 0);
      var cities = countBy(withTotals, o => o.customer.address?.city ?? 'unknown');
      var lat = withTotals.reduce((n, o) => n + get(o, 'customer.address.geo.lat', 0), 0);
      var called = withTotals.reduce((n, o) => n + (o.nothing?.(1) ?? 1) + (o.items?.[0]?.qty ?? 0), 0);
      out.search = [firstGeo && firstGeo.id, idx, anyBig, allPos, JSON.stringify(cities), lat, called].join(',');

      // 5. immutable updates and structural sharing
      var sample = orders.slice(0, 300), shipped = 0, sharedItems = 0;
      var next = sample.map((o, i) => reduceOrder(reduceOrder(o, i % 3 === 0 ? { type: 'ship', at: i } : { type: 'tag', tag: 'seen' }), i % 7 === 0 ? { type: 'cancel', at: i * 2 } : { type: 'tag', tag: 'seen' }));
      next.forEach((o, i) => { if (o.status === 'shipped') shipped++; if (o.customer === sample[i].customer) sharedItems++; });
      var cancelledQty = sumBy(next, o => sumBy(o.items, i => i.qty));
      out.updates = [shipped, sharedItems, cancelledQty, next[6].history.length, (next[1].tags || []).join('+')].join(',');

      // 6. closures: curry, compose, memoize
      var add3 = curry((a, b, c) => a + b + c), scale = curry((k, x) => k * x);
      var f = pipe(scale(3), x => add3(1)(2)(x), compose(x => x % 1000, x => x + 7));
      var fib = memoize(n => n < 2 ? n : fib(n - 1) + fib(n - 2));
      var expensive = memoize((a, b) => a * 31 + b, (a, b) => `${a}:${b}`);
      var once1 = once(() => 42), acc = 0;
      for (var i = 0; i < 3000; i++) acc += f(i) + expensive(i % 50, i % 7) + once1();
      out.closures = [acc, fib(70) % 100000, fib.cache.size, expensive.cache.size].join(',');

      // 7. spread, destructuring, defaults, Object helpers
      var cfg = { a: 1, b: { c: 2 }, tags: ['x'] };
      var merged = range(0, 400).reduce((m, i) => ({ ...m, ['k' + (i % 37)]: i, nested: { ...m.nested, ['n' + (i % 11)]: i } }), cfg);
      function describe({ id, customer: { name, tier = 'none', address: { city } = { city: '?' } } = {}, total = 0 } = {}, ...extras) { return `${id}/${name}/${tier}/${city}/${total}/${extras.length}`; }
      var d = 0;
      for (i = 0; i < withTotals.length; i += 5) d += describe(withTotals[i], i, i).length;
      var chunks = chunk(range(0, 500), 7), zipped = zip(range(0, 50), range(100, 160), range(5, 100, 2));
      var picked = withTotals.slice(0, 200).map(o => pick(o, 'id', 'total', 'status', 'nope')), omitted = withTotals.slice(0, 200).map(o => omit(o, 'items', 'customer', 'history'));
      out.spread = [Object.keys(merged).length, Object.keys(merged.nested).length, d, chunks.length, chunks[71].length, zipped.length, zipped[10].join('/'), Object.keys(picked[0]).length, Object.keys(omitted[0]).length].join(',');

      // 8. tagged templates
      var rows = withTotals.slice(0, 400).map(o => html`<tr class="${o.status}"><td>${o.id}</td><td>${o.customer.name}</td><td>${o.items.map(i => html`<b>${i.sku}</b>`)}</td></tr>`);
      var q = sql`SELECT * FROM orders WHERE status = ${'paid'} AND total > ${100} LIMIT ${10}`;
      var raw = String.raw`a\n${1}b\t${2}`;
      out.templates = [rows.length, rows.join('').length, hashString(2166136261, rows.join('')).toString(16), q.text, q.values.join('/'), raw].join(',');
      return out;
    },
    check: function (o) { return [o.top, o.lines, o.sorted, o.search, o.updates, o.closures, o.spread, o.templates].join('|'); }
  };
})();
