// app-mapset: collection-heavy application code. String and object keyed Maps
// (counting, grouping, memoization, LRU), Sets (visited marks, algebra),
// WeakMap/WeakSet (private data, cycle-safe traversal), and graph algorithms
// (BFS, DFS, components, Kahn topological sort, Dijkstra over a binary heap).
var __bench = (function () {
  function makeRng(seed) {
    var s = seed >>> 0;
    return function () { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s / 4294967296; };
  }
  function mix(h, x) { return Math.imul(h ^ (x | 0), 16777619) >>> 0; }

  class MinHeap {
    constructor(cmp) { this.a = []; this.cmp = cmp; }
    get size() { return this.a.length; }
    push(x) {
      var a = this.a, cmp = this.cmp, i = a.length;
      a.push(x);
      while (i > 0) {
        var p = (i - 1) >> 1;
        if (cmp(a[i], a[p]) >= 0) break;
        var t = a[i]; a[i] = a[p]; a[p] = t; i = p;
      }
    }
    pop() {
      var a = this.a, cmp = this.cmp, top = a[0], last = a.pop(), n = a.length;
      if (n > 0) {
        a[0] = last;
        var i = 0;
        for (;;) {
          var l = 2 * i + 1, r = l + 1, m = i;
          if (l < n && cmp(a[l], a[m]) < 0) m = l;
          if (r < n && cmp(a[r], a[m]) < 0) m = r;
          if (m === i) break;
          var t = a[i]; a[i] = a[m]; a[m] = t; i = m;
        }
      }
      return top;
    }
  }

  class LRU {
    constructor(cap) { this.cap = cap; this.map = new Map(); this.hits = 0; this.misses = 0; }
    get(key) {
      if (!this.map.has(key)) { this.misses++; return undefined; }
      var v = this.map.get(key);
      this.map.delete(key); this.map.set(key, v);
      this.hits++;
      return v;
    }
    set(key, v) {
      if (this.map.has(key)) this.map.delete(key);
      else if (this.map.size >= this.cap) this.map.delete(this.map.keys().next().value);
      this.map.set(key, v);
    }
  }

  function union(a, b) { var r = new Set(a); b.forEach(function (x) { r.add(x); }); return r; }
  function intersect(a, b) { var r = new Set(); for (var x of a) if (b.has(x)) r.add(x); return r; }
  function difference(a, b) { var r = new Set(); for (var x of a) if (!b.has(x)) r.add(x); return r; }
  function symDiff(a, b) { return union(difference(a, b), difference(b, a)); }
  function isSubset(a, b) { for (var x of a) if (!b.has(x)) return false; return true; }

  var VOCAB, tokens, graph, nodes, requests, wmObjects, ids, strIds;

  var privates = new WeakMap();
  function Counter(start) { privates.set(this, { n: start, log: [] }); }
  Counter.prototype.inc = function () { var p = privates.get(this); p.n++; if (p.log.length < 4) p.log.push(p.n); return this; };
  Counter.prototype.value = function () { return privates.get(this).n; };

  function deepWalk(root) {
    var seen = new WeakSet(), stack = [root], count = 0;
    while (stack.length) {
      var o = stack.pop();
      if (o === null || typeof o !== 'object' || seen.has(o)) continue;
      seen.add(o); count++;
      for (var k in o) stack.push(o[k]);
    }
    return count;
  }

  return {
    setup: function () {
      var rng = makeRng(555), i, j;
      VOCAB = [];
      for (i = 0; i < 1500; i++) {
        var w = '';
        for (j = 0; j < 3 + (i % 6); j++) w += String.fromCharCode(97 + Math.floor(rng() * 26));
        VOCAB.push(w);
      }
      tokens = [];
      for (i = 0; i < 40000; i++) tokens.push(VOCAB[Math.floor(rng() * rng() * VOCAB.length)]);   // skewed
      nodes = 700;
      graph = new Map();
      for (i = 0; i < nodes; i++) graph.set(i, []);
      for (i = 0; i < nodes * 4; i++) {
        var a = Math.floor(rng() * nodes), b = Math.floor(rng() * nodes), wgt = 1 + Math.floor(rng() * 20);
        if (a === b) continue;
        graph.get(a).push({ to: b, w: wgt });
        if (rng() < 0.7) graph.get(b).push({ to: a, w: wgt });
      }
      requests = [];
      for (i = 0; i < 14000; i++) requests.push(Math.floor(Math.pow(rng(), 3) * 3000));
      ids = []; strIds = [];
      for (i = 0; i < 2500; i++) { ids.push(Math.floor(rng() * 8000)); strIds.push('k' + Math.floor(rng() * 8000)); }
      wmObjects = [];
      for (i = 0; i < 3000; i++) wmObjects.push({ id: i, kids: [], parent: null, meta: { rank: i % 7 } });
      for (i = 1; i < wmObjects.length; i++) { var p = wmObjects[Math.floor(rng() * i)]; wmObjects[i].parent = p; p.kids.push(wmObjects[i]); }
    },
    run: function () {
      var i, out = {};
      // 1. counting with Map and with a plain object
      var counts = new Map(), obj = {};
      for (i = 0; i < tokens.length; i++) {
        counts.set(tokens[i], (counts.get(tokens[i]) || 0) + 1);
        obj[tokens[i]] = (obj[tokens[i]] || 0) + 1;
      }
      var top = [...counts.entries()].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1)).slice(0, 5);
      var groups = new Map();
      counts.forEach(function (n, w) { var key = n < 5 ? 'rare' : n < 50 ? 'common' : 'hot'; if (!groups.has(key)) groups.set(key, []); groups.get(key).push(w); });
      out.counts = counts.size + ':' + Object.keys(obj).length + ':' + top.map(t => t.join('=')).join(',') + ':' + ['rare', 'common', 'hot'].map(k => (groups.get(k) || []).length).join('/');

      // 2. BFS, DFS and components
      var dist = new Map([[0, 0]]), queue = [0], head = 0;
      while (head < queue.length) {
        var u = queue[head++], edges = graph.get(u);
        for (i = 0; i < edges.length; i++) if (!dist.has(edges[i].to)) { dist.set(edges[i].to, dist.get(u) + 1); queue.push(edges[i].to); }
      }
      var maxd = 0; dist.forEach(function (d) { if (d > maxd) maxd = d; });
      var visited = new Set(), comps = 0, order = 0;
      for (var s = 0; s < nodes; s++) {
        if (visited.has(s)) continue;
        comps++;
        var stack = [s];
        while (stack.length) {
          var v = stack.pop();
          if (visited.has(v)) continue;
          visited.add(v); order = mix(order, v);
          var es = graph.get(v);
          for (i = es.length - 1; i >= 0; i--) if (!visited.has(es[i].to)) stack.push(es[i].to);
        }
      }
      out.search = [dist.size, maxd, comps, order].join(',');

      // 3. Dijkstra with a binary heap
      var best = new Map([[0, 0]]), heap = new MinHeap((a, b) => a[0] - b[0] || a[1] - b[1]), settled = new Set(), total = 0;
      heap.push([0, 0]);
      while (heap.size) {
        var cur = heap.pop(), du = cur[0], un = cur[1];
        if (settled.has(un)) continue;
        settled.add(un); total += du;
        var out2 = graph.get(un);
        for (i = 0; i < out2.length; i++) {
          var nd = du + out2[i].w, old = best.get(out2[i].to);
          if (old === undefined || nd < old) { best.set(out2[i].to, nd); heap.push([nd, out2[i].to]); }
        }
      }
      out.dijkstra = settled.size + ',' + total + ',' + best.get(nodes - 1);

      // 4. Kahn topological sort on a DAG derived from the graph (edges low -> high)
      var indeg = new Map(), dag = new Map();
      graph.forEach(function (es2, node) {
        var name = 'n' + node;
        if (!indeg.has(name)) indeg.set(name, 0);
        dag.set(name, es2.filter(e => e.to > node).map(e => 'n' + e.to));
        dag.get(name).forEach(function (t) { indeg.set(t, (indeg.get(t) || 0) + 1); });
      });
      var ready = [], topo = 0, placed = 0;
      indeg.forEach(function (d, name) { if (d === 0) ready.push(name); });
      while (ready.length) {
        var n = ready.shift();
        topo = mix(topo, n.length * 31 + n.charCodeAt(n.length - 1)); placed++;
        for (var t of dag.get(n)) { indeg.set(t, indeg.get(t) - 1); if (indeg.get(t) === 0) ready.push(t); }
      }
      out.topo = placed + ',' + topo;

      // 5. set algebra on ints and strings
      var A = new Set(ids.slice(0, 1500)), B = new Set(ids.slice(900)), SA = new Set(strIds.slice(0, 1500)), SB = new Set(strIds.slice(900));
      var U = union(A, B), I = intersect(A, B), D = difference(A, B), X = symDiff(A, B), SI = intersect(SA, SB), SU = union(SA, SB);
      out.sets = [A.size, B.size, U.size, I.size, D.size, X.size, SI.size, SU.size, isSubset(I, A), isSubset(A, B)].join(',');

      // 6. LRU cache over a skewed request stream
      var lru = new LRU(400), acc = 0;
      for (i = 0; i < requests.length; i++) {
        var key = requests[i] % 2 === 0 ? requests[i] : 'page-' + requests[i];
        var val = lru.get(key);
        if (val === undefined) { val = typeof key === 'number' ? key * 3 : key.length; lru.set(key, val); }
        acc += val;
      }
      out.lru = lru.hits + ',' + lru.misses + ',' + acc + ',' + lru.map.size;

      // 7. object keys, WeakMap data and WeakSet traversal
      var perObj = new Map(), cycles = 0;
      for (i = 0; i < wmObjects.length; i++) {
        var o = wmObjects[i];
        var bucket = perObj.get(o.parent) || perObj.set(o.parent, []).get(o.parent);
        bucket.push(o.id);
      }
      var counters = [];
      for (i = 0; i < 1500; i++) counters.push(new Counter(i));
      for (i = 0; i < 6000; i++) counters[(i * 7) % counters.length].inc();
      var cs = 0; counters.forEach(function (c) { cs += c.value(); });
      wmObjects[0].parent = wmObjects[wmObjects.length - 1];                 // introduce a cycle
      cycles = deepWalk(wmObjects[0]);
      wmObjects[0].parent = null;
      var mixedKeys = new Map([[NaN, 'nan'], [0, 'zero'], ['0', 'str0'], [true, 't'], [null, 'null'], [undefined, 'u']]);
      out.objs = [perObj.size, cs, cycles, mixedKeys.get(NaN), mixedKeys.get(-0), mixedKeys.get('0'), mixedKeys.size].join(',');

      // 8. memoized recursion with composite string keys (grid paths with blocked cells)
      var memo = new Map();
      function paths(r, c) {
        if (r < 0 || c < 0 || (r * 7 + c * 3) % 11 === 0) return 0;
        if (r === 0 && c === 0) return 1;
        var k = r + ',' + c, hit = memo.get(k);
        if (hit !== undefined) return hit;
        var v = (paths(r - 1, c) + paths(r, c - 1)) % 1000003;
        memo.set(k, v);
        return v;
      }
      out.memo = paths(60, 60) + ',' + memo.size;
      return out;
    },
    check: function (o) { return [o.counts, o.search, o.dijkstra, o.topo, o.sets, o.lru, o.objs, o.memo].join('|'); }
  };
})();
