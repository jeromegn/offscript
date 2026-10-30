// app-async: promise-heavy application code with no timers. Everything is
// driven by the microtask queue: a nextTick/queueJob scheduler (jobs flushed in
// one reaction, deduped, sorted by id), promise chains and thenables,
// Promise.all / allSettled over async functions, async-generator pipelines,
// a p-limit style limiter and a producer/consumer channel. A trace hash folds
// in the order events happen, so a different microtask order changes the digest.
var __bench = (function () {
  function makeRng(seed) {
    var s = seed >>> 0;
    return function () { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s / 4294967296; };
  }
  function mix(h, x) { return Math.imul(h ^ (x | 0), 16777619) >>> 0; }

  var trace;
  function note(x) { trace = mix(trace, x); }

  // ---- 1. scheduler: nextTick + queueJob, like Vue's
  function Scheduler() {
    this.queue = [];
    this.pending = false;
    this.flushing = false;
    this.resolved = Promise.resolve();
    this.current = null;
    this.flushes = 0;
    this.post = [];
  }
  Scheduler.prototype.nextTick = function (fn) {
    var p = this.current || this.resolved;
    return fn ? p.then(fn) : p;
  };
  Scheduler.prototype.queueJob = function (job) {
    if (job.queued) return;
    job.queued = true;
    this.queue.push(job);
    if (!this.pending) {
      this.pending = true;
      this.current = this.resolved.then(() => this.flush());
    }
  };
  Scheduler.prototype.flush = function () {
    this.pending = false;
    this.flushes++;
    this.flushing = true;
    try {
      this.queue.sort((a, b) => a.id - b.id);
      for (var i = 0; i < this.queue.length; i++) {
        var job = this.queue[i];
        job.queued = false;
        job();
      }
    } finally {
      this.queue.length = 0;
      this.flushing = false;
      var post = this.post; this.post = [];
      for (var k = 0; k < post.length; k++) post[k]();
      this.current = null;
    }
    if (this.queue.length || this.pending) return this.flush();
  };

  function reactiveSim(rounds) {
    var sched = new Scheduler();
    var rng = makeRng(99);
    var state = { a: 0, b: 0, c: 0 }, renders = 0, watchers = {};
    function watch(key, id, fn) {
      var job = function () { renders++; fn(); note(id * 31 + state[key]); };
      job.id = id;
      (watchers[key] || (watchers[key] = [])).push(job);
    }
    var reactive = {};
    ['a', 'b', 'c'].forEach(function (key) {
      Object.defineProperty(reactive, key, {
        get: function () { return state[key]; },
        set: function (v) { if (v !== state[key]) { state[key] = v; watchers[key].forEach(function (j) { sched.queueJob(j); }); } }
      });
    });
    for (var w = 0; w < 12; w++) watch('abc'[w % 3], w + 1, w % 4 === 0 ? function () { reactive.c = (reactive.a + reactive.b) % 97; } : function () {});
    var chain = Promise.resolve();
    for (var r = 0; r < rounds; r++) {
      chain = chain.then(function () {
        for (var i = 0; i < 20; i++) { reactive.a = (reactive.a + 1 + Math.floor(rng() * 5)) | 0; if (i % 3 === 0) reactive.b = rng() * 50 | 0; }
        return sched.nextTick(function () { note(renders); });
      });
    }
    return chain.then(function () { return renders * 1000 + sched.flushes; });
  }

  // ---- 2. then chains, thenables, async functions
  function Deferred(value) { this.value = value; }
  Deferred.prototype.then = function (resolve, reject) { var v = this.value; queueMicrotask(function () { resolve(v + 1); }); };

  function thenChains(n) {
    var chains = [];
    for (var c = 0; c < n; c++) {
      var p = Promise.resolve(c);
      for (var i = 0; i < 24; i++) {
        p = p.then(function (x) { return (x * 31 + 7) & 0xffff; });
        if (i % 8 === 3) p = p.then(function (x) { if (x % 5 === 0) throw new Error('mod5:' + x); return x; }).catch(function (e) { return e.message.length; });
        if (i % 8 === 6) p = p.then(function (x) { return new Deferred(x); });
        if (i % 8 === 7) p = p.finally(function () { note(1); });
      }
      chains.push(p);
    }
    return Promise.all(chains).then(function (vals) { return vals.reduce(function (a, b) { return a + b; }, 0); });
  }

  async function fetchUser(id) { await null; note(id); return { id: id, name: 'user' + id, friends: [id + 1, id + 2, id * 3 % 17] }; }
  async function fetchPosts(user) {
    var out = [];
    for (var i = 0; i < user.friends.length; i++) {
      var f = await fetchUser(user.friends[i]);
      out.push(f.name.length + i);
    }
    return out;
  }
  async function flaky(i) {
    await Promise.resolve();
    if (i % 7 === 0) throw new RangeError('bad ' + i);
    if (i % 11 === 0) return Promise.reject(i);
    return i * 2;
  }
  async function loadPage(page) {
    var ids = [], i;
    for (i = 0; i < 12; i++) ids.push(page * 12 + i);
    var users = await Promise.all(ids.map(fetchUser));
    var posts = await Promise.all(users.map(async function (u) { var p = await fetchPosts(u); return p.reduce(function (a, b) { return a + b; }, 0); }));
    var settled = await Promise.allSettled(ids.map(flaky));
    var okCount = 0, failCode = 0;
    for (i = 0; i < settled.length; i++) {
      if (settled[i].status === 'fulfilled') okCount += settled[i].value;
      else failCode += settled[i].reason instanceof Error ? 100 : settled[i].reason;
    }
    var first = await Promise.race(ids.slice(0, 4).map(async function (x) { for (var k = 0; k < x % 4; k++) await 0; return x; }));
    var any = await Promise.any([Promise.reject(1), flaky(2), flaky(4)]);
    try { await flaky(7); } catch (e) { note(e.message.length); } finally { note(page); }
    return posts.reduce(function (a, b) { return a + b; }, 0) + okCount + failCode + first + any;
  }

  // ---- 3. async generator pipeline
  async function* ticker(n) { for (var i = 0; i < n; i++) { if (i % 4 === 0) await null; yield i; } }
  async function* amap(src, fn) { for await (var x of src) yield fn(x); }
  async function* afilter(src, fn) { for await (var x of src) if (fn(x)) yield x; }
  async function* chunk(src, size) {
    var buf = [];
    for await (var x of src) { buf.push(x); if (buf.length === size) { yield buf; buf = []; } }
    if (buf.length) yield buf;
  }
  async function pipeline(n) {
    var total = 0, batches = 0;
    for await (var batch of chunk(afilter(amap(ticker(n), function (x) { return x * 3 + 1; }), function (x) { return x % 2 === 0; }), 16)) {
      batches++;
      total += batch.reduce(function (a, b) { return a + b; }, 0);
    }
    return total * 100 + batches;
  }

  // ---- 4. concurrency limiter and channel
  function pLimit(k) {
    var active = 0, waiting = [];
    function next() {
      if (active >= k || waiting.length === 0) return;
      active++;
      var job = waiting.shift();
      job.fn().then(job.resolve, job.reject).finally(function () { active--; next(); });
    }
    return function (fn) {
      return new Promise(function (resolve, reject) { waiting.push({ fn: fn, resolve: resolve, reject: reject }); next(); });
    };
  }
  async function limited(n) {
    var limit = pLimit(5), peak = 0, running = 0;
    var tasks = [];
    for (var i = 0; i < n; i++) {
      tasks.push(limit(async function () {
        var id = tasks.length;
        running++; if (running > peak) peak = running;
        await Promise.resolve(); await null; await 0;
        running--;
        note(id);
        return id % 13;
      }));
    }
    var results = await Promise.all(tasks);
    return results.reduce(function (a, b) { return a + b; }, 0) * 10 + peak;
  }
  function Channel() { this.items = []; this.takers = []; this.closed = false; }
  Channel.prototype.send = function (v) {
    var t = this.takers.shift();
    if (t) t({ value: v, done: false }); else this.items.push(v);
  };
  Channel.prototype.close = function () { this.closed = true; this.takers.splice(0).forEach(function (t) { t({ value: undefined, done: true }); }); };
  Channel.prototype.recv = function () {
    if (this.items.length) return Promise.resolve({ value: this.items.shift(), done: false });
    if (this.closed) return Promise.resolve({ value: undefined, done: true });
    return new Promise(resolve => this.takers.push(resolve));
  };
  async function channelDemo(n) {
    var ch = new Channel(), sum = 0;
    var producer = (async function () {
      for (var i = 0; i < n; i++) { ch.send(i); await null; }
      ch.close();
    })();
    var consumer = (async function () {
      for (;;) { var r = await ch.recv(); if (r.done) break; sum += r.value % 10; }
    })();
    await Promise.all([producer, consumer]);
    return sum;
  }

  return {
    run: async function () {
      trace = 2166136261;
      var out = {};
      out.reactive = await reactiveSim(100);
      out.chains = await thenChains(120);
      var pages = [];
      for (var p = 0; p < 24; p++) pages.push(loadPage(p));
      out.pages = (await Promise.all(pages)).join(',');
      out.pipeline = await pipeline(2400);
      out.limited = await limited(500);
      out.channel = await channelDemo(3000);
      var q = 0, left = 100;
      await new Promise(function (resolve) {
        for (var i = 0; i < 100; i++) queueMicrotask((function (k) { return function () { q += k; if (--left === 0) resolve(); }; })(i));
      });
      out.micro = q;
      out.trace = trace.toString(16);
      return out;
    },
    check: function (o) {
      return [o.reactive, o.chains, o.pages, o.pipeline, o.limited, o.channel, o.micro, o.trace].join(':');
    }
  };
})();
