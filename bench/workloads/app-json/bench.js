// app-json: what a page does with an API response. A ~1 MB nested dataset is
// generated once; every iteration stringifies it (plain, with a replacer, with
// indentation), parses it (plain and with a reviver), then transforms the
// parsed records into a summary view model and serializes that.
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

  var FIRST = ['Ada', 'Grace', 'Linus', 'Margaret', 'Dennis', 'Barbara', 'Ken', 'Radia', 'Tim', 'Hedy', 'Alan', 'Edsger'];
  var LAST = ['Lovelace', 'Hopper', 'Torvalds', 'Hamilton', 'Ritchie', 'Liskov', 'Thompson', 'Perlman', 'Berners-Lee', 'Lamarr'];
  var CITIES = ['Montreal', 'Lyon', 'Osaka', 'Austin', 'Gdansk', 'Recife', 'Nairobi', 'Tartu'];
  var COUNTRIES = ['CA', 'FR', 'JP', 'US', 'PL', 'BR', 'KE', 'EE'];
  var TAGS = ['alpha', 'beta', 'gamma', 'delta', 'admin', 'beta-tester', 'newsletter', 'trial', 'vip', 'legacy'];
  var KINDS = ['login', 'purchase', 'refund', 'comment', 'share', 'logout'];
  var NOTES = ['plain note', 'said "hello"', 'line one\nline two', 'path C:\\temp\\x', 'tab\there', 'caf\u00e9 cr\u00e8me', 'emoji \ud83d\ude80 launch', '</script> tag'];
  var BASE_TS = 1609459200000; // 2021-01-01T00:00:00Z

  function pick(rng, list) { return list[Math.floor(rng() * list.length)]; }
  function money(rng, scale) { return Math.round((rng() - 0.3) * scale * 100) / 100; }

  function Stamp(ms) { this.ms = ms; }
  Stamp.prototype.toJSON = function () { return new Date(this.ms).toISOString(); };

  function makeRecord(rng, id) {
    var tags = [];
    var tagCount = 1 + Math.floor(rng() * 4);
    for (var t = 0; t < tagCount; t++) tags.push(pick(rng, TAGS));
    var history = [];
    var events = 2 + Math.floor(rng() * 5);
    for (var e = 0; e < events; e++) {
      history.push({
        ts: BASE_TS + Math.floor(rng() * 86400000 * 365),
        kind: pick(rng, KINDS),
        amount: money(rng, 500),
        note: pick(rng, NOTES),
        meta: { source: rng() < 0.5 ? 'web' : 'mobile', ok: rng() < 0.9, retries: Math.floor(rng() * 3), ref: null }
      });
    }
    var first = pick(rng, FIRST), last = pick(rng, LAST);
    var c = Math.floor(rng() * CITIES.length);
    return {
      id: id,
      uuid: 'u-' + (id * 7919 + 104729).toString(16) + '-' + Math.floor(rng() * 65536).toString(16),
      name: first + ' ' + last,
      email: (first + '.' + last).toLowerCase() + id + '@example.test',
      active: rng() < 0.8,
      score: Math.round(rng() * 10000) / 100,
      balance: money(rng, 20000),
      ratio: rng() * 3 - 1,
      created: new Stamp(BASE_TS + Math.floor(rng() * 86400000 * 700)),
      _internal: { shard: id % 16, hash: Math.floor(rng() * 4294967296) },
      tags: tags,
      address: {
        street: Math.floor(rng() * 999) + ' ' + pick(rng, LAST) + ' St',
        city: CITIES[c],
        country: COUNTRIES[c],
        geo: { lat: Math.round((rng() * 180 - 90) * 1e5) / 1e5, lng: Math.round((rng() * 360 - 180) * 1e5) / 1e5 }
      },
      prefs: { theme: rng() < 0.5 ? 'dark' : 'light', notifications: { email: rng() < 0.6, sms: rng() < 0.2 }, langs: ['en', rng() < 0.5 ? 'fr' : 'ja'] },
      bio: rng() < 0.7 ? pick(rng, NOTES) + ' / ' + pick(rng, NOTES) : null,
      history: history
    };
  }

  var data, text, records;

  function replacer(key, value) {
    if (key.charCodeAt(0) === 95) return undefined;      // drop "_internal"
    if (typeof value === 'number' && !isFinite(value)) return null;
    if (key === 'bio' && value === null) return undefined;
    if (key === 'score') return Math.round(value);
    return value;
  }

  function reviver(key, value) {
    if (typeof value === 'string') {
      if (value.length === 24 && value.charCodeAt(10) === 84 && value.charCodeAt(23) === 90) return Date.parse(value);
      return value;
    }
    if (key === 'ref') return undefined;
    return value;
  }

  function countNodes(v) {
    if (v === null || typeof v !== 'object') return 1;
    var n = 1;
    if (Array.isArray(v)) { for (var i = 0; i < v.length; i++) n += countNodes(v[i]); return n; }
    for (var k in v) n += countNodes(v[k]);
    return n;
  }

  function summarize(parsed) {
    var byCountry = {};
    var events = [];
    for (var i = 0; i < parsed.length; i++) {
      var r = parsed[i];
      var g = byCountry[r.address.country] || (byCountry[r.address.country] = { count: 0, balance: 0, score: 0, tags: {}, active: 0 });
      g.count++;
      g.balance += r.balance;
      g.score += r.score;
      if (r.active) g.active++;
      for (var t = 0; t < r.tags.length; t++) g.tags[r.tags[t]] = (g.tags[r.tags[t]] || 0) + 1;
      for (var h = 0; h < r.history.length; h++) {
        var ev = r.history[h];
        if (ev.kind === 'purchase' && ev.meta.ok) events.push({ user: r.id, name: r.name, ts: ev.ts, amount: ev.amount });
      }
    }
    var countries = Object.keys(byCountry).sort().map(function (code) {
      var g = byCountry[code];
      var topTag = Object.keys(g.tags).sort(function (a, b) { return g.tags[b] - g.tags[a] || (a < b ? -1 : 1); })[0];
      return { code: code, count: g.count, active: g.active, balance: Math.round(g.balance * 100) / 100, avgScore: g.score / g.count, topTag: topTag };
    });
    events.sort(function (a, b) { return b.amount - a.amount || a.ts - b.ts || a.user - b.user; });
    var top = events.slice(0, 40).map(function (e) {
      return { who: e.name + ' #' + e.user, when: new Date(e.ts).toISOString().slice(0, 10), amount: e.amount };
    });
    return { generated: 'fixed', countries: countries, topPurchases: top, purchaseCount: events.length };
  }

  return {
    setup: function () {
      var rng = makeRng(12345);
      data = { status: 'ok', page: 1, total: 0, items: [] };
      for (var id = 1; id <= 950; id++) data.items.push(makeRecord(rng, id));
      data.total = data.items.length;
      text = JSON.stringify(data);
      records = data.items.length;
    },
    run: function () {
      var out = {};
      var plain = JSON.stringify(data);                       // toJSON on every Stamp
      out.plainLen = plain.length;
      var parsed = JSON.parse(plain);
      out.parsedItems = parsed.items.length;
      var slim = JSON.stringify(parsed, replacer);            // replacer pass
      out.slimLen = slim.length;
      var revived = JSON.parse(slim, reviver);                // reviver pass
      out.nodes = countNodes(revived);
      var pretty = JSON.stringify(revived.items.slice(0, 120), null, 2);
      out.prettyLen = pretty.length;
      var picked = JSON.stringify(parsed.items.slice(0, 200), ['id', 'name', 'address', 'city', 'tags', 'active']);
      out.pickedLen = picked.length;
      var summary = summarize(revived.items);
      out.summary = JSON.stringify(summary, null, 1);
      out.tail = slim.slice(-64);
      return out;
    },
    check: function (out) {
      var h = 2166136261;
      h = hashString(h, out.summary);
      h = hashString(h, out.tail);
      return [out.plainLen, out.parsedItems, out.slimLen, out.nodes, out.prettyLen, out.pickedLen, out.summary.length, h.toString(16)].join(':');
    }
  };
})();
