// app-eventloop: the machinery under a page script, written in JS. A virtual
// clock drives a timer heap, requestAnimationFrame frames at 16 ms, and a
// microtask queue drained after every task. A node tree with an EventTarget
// implementation (capture/target/bubble phases, once and passive options,
// stopPropagation) receives a scripted stream of user input; handlers debounce,
// throttle through rAF, mutate the tree, and a MutationObserver-like batcher
// delivers coalesced records in microtasks. Nothing uses real time.
var __bench = (function () {
  function makeRng(seed) {
    var s = seed >>> 0;
    return function () { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s / 4294967296; };
  }
  function mix(h, x) { return Math.imul(h ^ (x | 0), 16777619) >>> 0; }

  // ---------------------------------------------------------------- event loop
  function TimerHeap() { this.a = []; }
  TimerHeap.prototype.less = function (x, y) { return x.time < y.time || (x.time === y.time && x.seq < y.seq); };
  TimerHeap.prototype.push = function (t) {
    var a = this.a, i = a.length;
    a.push(t);
    while (i > 0) { var p = (i - 1) >> 1; if (!this.less(a[i], a[p])) break; var tmp = a[i]; a[i] = a[p]; a[p] = tmp; i = p; }
  };
  TimerHeap.prototype.peek = function () { return this.a[0]; };
  TimerHeap.prototype.pop = function () {
    var a = this.a, top = a[0], last = a.pop(), n = a.length;
    if (n) {
      a[0] = last;
      var i = 0;
      for (;;) {
        var l = 2 * i + 1, r = l + 1, m = i;
        if (l < n && this.less(a[l], a[m])) m = l;
        if (r < n && this.less(a[r], a[m])) m = r;
        if (m === i) break;
        var tmp = a[i]; a[i] = a[m]; a[m] = tmp; i = m;
      }
    }
    return top;
  };

  function EventLoop() {
    this.now = 0; this.seq = 0; this.nextId = 1;
    this.heap = new TimerHeap();
    this.active = new Map();            // timer id -> timer
    this.micro = [];
    this.rafList = []; this.rafId = 1; this.nextFrame = 16;
    this.currentNesting = 0;
    this.stats = { timers: 0, intervals: 0, frames: 0, micro: 0, cleared: 0, trace: 0 };
  }
  EventLoop.prototype.schedule = function (fn, delay, args, repeat) {
    var nesting = this.currentNesting + 1;
    delay = Math.max(0, delay | 0);
    if (nesting > 5 && delay < 4) delay = 4;                       // HTML spec clamp
    var t = { id: this.nextId++, time: this.now + delay, seq: this.seq++, fn: fn, args: args, repeat: repeat ? Math.max(delay, 1) : 0, nesting: nesting };
    this.active.set(t.id, t);
    this.heap.push(t);
    return t.id;
  };
  EventLoop.prototype.setTimeout = function (fn, delay) { return this.schedule(fn, delay, Array.prototype.slice.call(arguments, 2), false); };
  EventLoop.prototype.setInterval = function (fn, delay) { return this.schedule(fn, delay, Array.prototype.slice.call(arguments, 2), true); };
  EventLoop.prototype.clearTimer = function (id) { if (this.active.delete(id)) this.stats.cleared++; };
  EventLoop.prototype.queueMicrotask = function (fn) { this.micro.push(fn); };
  EventLoop.prototype.requestAnimationFrame = function (cb) { this.rafList.push({ id: this.rafId++, cb: cb }); return this.rafId - 1; };
  EventLoop.prototype.cancelAnimationFrame = function (id) { this.rafList = this.rafList.filter(function (r) { return r.id !== id; }); };
  EventLoop.prototype.drainMicrotasks = function () {
    for (var i = 0; i < this.micro.length; i++) { this.stats.micro++; this.micro[i](); }
    this.micro.length = 0;
  };
  EventLoop.prototype.runTimer = function (t) {
    this.stats.timers++;
    this.stats.trace = mix(mix(this.stats.trace, t.id), this.now);
    this.currentNesting = t.nesting;
    if (t.repeat) { t.time = this.now + t.repeat; t.seq = this.seq++; this.heap.push(t); this.stats.intervals++; }
    else this.active.delete(t.id);
    t.fn.apply(null, t.args);
    this.currentNesting = 0;
    this.drainMicrotasks();
  };
  EventLoop.prototype.runFrame = function () {
    var list = this.rafList; this.rafList = [];
    this.stats.frames++;
    for (var i = 0; i < list.length; i++) { list[i].cb(this.now); this.drainMicrotasks(); }
    if (this.afterFrame) this.afterFrame(this.now);
    this.drainMicrotasks();
  };
  EventLoop.prototype.advance = function (ms) {
    var to = this.now + ms;
    for (;;) {
      var t = this.heap.peek();
      while (t && !this.active.has(t.id)) { this.heap.pop(); t = this.heap.peek(); }     // lazily dropped cleared timers
      var tt = t ? t.time : Infinity;
      var when = Math.min(tt, this.nextFrame);
      if (when > to) break;
      this.now = when;
      if (tt <= this.nextFrame) { this.heap.pop(); if (this.active.get(t.id) === t) this.runTimer(t); }
      else { this.runFrame(); this.nextFrame += 16; }
    }
    this.now = to;
  };

  // ---------------------------------------------------------------- DOM + events
  function Ev(type, init) {
    this.type = type; this.bubbles = !!(init && init.bubbles); this.cancelable = !!(init && init.cancelable);
    this.target = null; this.currentTarget = null; this.phase = 0; this.defaultPrevented = false;
    this.stopped = false; this.immediate = false; this.detail = init && init.detail; this.passiveListener = false;
  }
  Ev.prototype.stopPropagation = function () { this.stopped = true; };
  Ev.prototype.stopImmediatePropagation = function () { this.stopped = true; this.immediate = true; };
  Ev.prototype.preventDefault = function () { if (this.cancelable && !this.passiveListener) this.defaultPrevented = true; };

  function DNode(tag, id) {
    this.tag = tag; this.id = id; this.attrs = {}; this.children = []; this.parent = null; this.text = '';
    this.listeners = {}; this.observers = null;
  }
  DNode.prototype.addEventListener = function (type, fn, opts) {
    var o = typeof opts === 'boolean' ? { capture: opts } : opts || {};
    var list = this.listeners[type] || (this.listeners[type] = []);
    for (var i = 0; i < list.length; i++) if (list[i].fn === fn && list[i].capture === !!o.capture) return;
    list.push({ fn: fn, capture: !!o.capture, once: !!o.once, passive: !!o.passive, removed: false });
  };
  DNode.prototype.removeEventListener = function (type, fn, opts) {
    var cap = typeof opts === 'boolean' ? opts : !!(opts && opts.capture), list = this.listeners[type];
    if (!list) return;
    for (var i = 0; i < list.length; i++) if (list[i].fn === fn && list[i].capture === cap) { list[i].removed = true; list.splice(i, 1); return; }
  };
  DNode.prototype.invoke = function (ev, capturing, atTarget) {
    var list = this.listeners[ev.type];
    if (!list || list.length === 0) return 0;
    var snapshot = list.slice(), called = 0;
    ev.currentTarget = this;
    for (var i = 0; i < snapshot.length; i++) {
      var l = snapshot[i];
      if (l.removed || (!atTarget && l.capture !== capturing)) continue;
      if (l.once) this.removeEventListener(ev.type, l.fn, l.capture);
      ev.passiveListener = l.passive;
      if (typeof l.fn === 'function') l.fn.call(this, ev); else l.fn.handleEvent(ev);
      ev.passiveListener = false;
      called++;
      if (ev.immediate) break;
    }
    return called;
  };
  DNode.prototype.dispatchEvent = function (ev) {
    var path = [];
    for (var n = this; n; n = n.parent) path.push(n);
    ev.target = this; var calls = 0, i;
    for (i = path.length - 1; i > 0 && !ev.stopped; i--) calls += path[i].invoke(ev, true, false);
    if (!ev.stopped) calls += this.invoke(ev, false, true);
    if (ev.bubbles) for (i = 1; i < path.length && !ev.stopped; i++) calls += path[i].invoke(ev, false, false);
    ev.currentTarget = null;
    this.calls = calls;
    return !ev.defaultPrevented;
  };
  DNode.prototype.record = function (rec) {
    for (var n = this; n; n = n.parent) {
      if (!n.observers) continue;
      for (var i = 0; i < n.observers.length; i++) n.observers[i].offer(rec, n === this);
    }
  };
  DNode.prototype.setAttribute = function (name, value) {
    var old = this.attrs[name]; value = String(value);
    if (old === value) return;
    this.attrs[name] = value;
    this.record({ type: 'attributes', target: this, name: name, old: old });
  };
  DNode.prototype.appendChild = function (child) {
    child.parent = this; this.children.push(child);
    this.record({ type: 'childList', target: this, added: child });
    return child;
  };
  DNode.prototype.removeChild = function (child) {
    var i = this.children.indexOf(child);
    if (i >= 0) { this.children.splice(i, 1); child.parent = null; this.record({ type: 'childList', target: this, removed: child }); }
    return child;
  };
  DNode.prototype.setText = function (s) { if (this.text !== s) { var old = this.text; this.text = s; this.record({ type: 'characterData', target: this, old: old }); } };

  function MutationBatcher(loop, callback) {
    this.loop = loop; this.callback = callback; this.queue = []; this.scheduled = false; this.options = null;
  }
  MutationBatcher.prototype.observe = function (node, options) {
    this.options = options; this.root = node;
    (node.observers || (node.observers = [])).push(this);
  };
  MutationBatcher.prototype.offer = function (rec, direct) {
    var o = this.options;
    if (!direct && !o.subtree) return;
    if (rec.type === 'attributes' && !(o.attributes && (!o.attributeFilter || o.attributeFilter.indexOf(rec.name) >= 0))) return;
    if (rec.type === 'childList' && !o.childList) return;
    if (rec.type === 'characterData' && !o.characterData) return;
    this.queue.push(rec);
    if (!this.scheduled) { this.scheduled = true; var self = this; this.loop.queueMicrotask(function () { self.deliver(); }); }
  };
  MutationBatcher.prototype.deliver = function () {
    this.scheduled = false;
    var records = this.queue; this.queue = [];
    if (records.length) this.callback(records, this);
  };

  // ---------------------------------------------------------------- the page
  function buildPage(loop) {
    var root = new DNode('html', 'root'), nodes = [root], board = root.appendChild(new DNode('main', 'board'));
    root.appendChild(new DNode('input', 'search'));
    for (var c = 0; c < 5; c++) {
      var col = board.appendChild(new DNode('section', 'col' + c));
      for (var k = 0; k < 30; k++) {
        var card = col.appendChild(new DNode('article', 'card' + c + '-' + k));
        card.attrs['data-action'] = 'select';
        card.appendChild(new DNode('h3', 't' + c + '-' + k)).text = 'Card ' + c + '.' + k;
        var btn = card.appendChild(new DNode('button', 'b' + c + '-' + k)); btn.attrs['data-action'] = k % 3 === 0 ? 'archive' : 'like';
        nodes.push(card, card.children[0], btn);
      }
      nodes.push(col);
    }
    nodes.push(board);
    return { root: root, board: board, nodes: nodes, cards: nodes.filter(function (n) { return n.tag === 'article'; }), buttons: nodes.filter(function (n) { return n.tag === 'button'; }), search: root.children[1] };
  }

  return {
    run: function () {
      var loop = new EventLoop(), page = buildPage(loop), rng = makeRng(2468), i;
      var st = { clicks: 0, likes: 0, archived: 0, selected: 0, moves: 0, scrolls: 0, searches: 0, renders: 0, layouts: 0, saves: 0, mutations: 0, mutBatches: 0, onceFired: 0, passivePrevented: 0, captured: 0, stopped: 0 };
      var dirty = new Set(), rafPending = 0, searchTimer = 0, query = '', lastThrottle = -1e9, selected = null;

      // mutation observer: coalesce records per frame
      var batcher = new MutationBatcher(loop, function (records) {
        st.mutBatches++; st.mutations += records.length;
        for (var r = 0; r < records.length; r++) if (records[r].type === 'attributes') dirty.add(records[r].target);
      });
      batcher.observe(page.board, { subtree: true, attributes: true, childList: true, attributeFilter: ['class', 'data-hot', 'data-state'] });

      function scheduleRender() { if (!rafPending) rafPending = loop.requestAnimationFrame(render); }
      function render(ts) {
        rafPending = 0; st.renders++;
        // rAF writes: reflect state into attributes (these re-enter the observer in a microtask)
        for (var c = 0; c < page.cards.length; c += 7) page.cards[c].setAttribute('data-hot', (Math.floor(ts / 160) + c) % 3 === 0 ? 'yes' : 'no');
      }
      loop.afterFrame = function () { st.layouts += dirty.size; dirty.clear(); };

      // listeners over the tree: capture on root, delegation on board, direct on cards, once, passive
      page.root.addEventListener('click', function (e) { st.captured++; if (e.target.attrs.disabled) { e.stopPropagation(); st.stopped++; } }, true);
      page.board.addEventListener('click', function (e) {
        st.clicks++;
        var a = e.target.attrs['data-action'];
        if (a === 'like') { st.likes++; e.target.setAttribute('data-state', 'liked' + (st.likes % 4)); }
        else if (a === 'archive') { st.archived++; e.target.parent.setAttribute('class', 'archived'); e.target.setAttribute('disabled', 'true'); }
        else if (a === 'select') { if (selected) selected.setAttribute('class', ''); selected = e.target; selected.setAttribute('class', 'selected'); st.selected++; }
        scheduleRender();
      });
      page.board.addEventListener('pointermove', function (e) {
        st.moves++;
        var now = loop.now;
        if (now - lastThrottle >= 32) { lastThrottle = now; if (e.target.tag === 'article') e.target.setAttribute('class', 'hover'); scheduleRender(); }
        e.preventDefault();
        if (e.defaultPrevented) st.passivePrevented += 1000;
      }, { passive: true });
      for (i = 0; i < page.cards.length; i += 5) page.cards[i].addEventListener('click', function (e) { if (e.target === this) st.onceFired++; }, { once: i % 2 === 0 });
      for (i = 0; i < page.buttons.length; i += 11) page.buttons[i].addEventListener('click', function (e) { e.stopPropagation(); });
      page.root.addEventListener('scroll', function (e) { st.scrolls++; if (!rafPending) scheduleRender(); }, { passive: true });
      page.search.addEventListener('input', function (e) {
        query = e.detail;
        loop.clearTimer(searchTimer);                                  // debounce 120 ms
        searchTimer = loop.setTimeout(function () {
          st.searches++;
          for (var j = 0; j < page.cards.length; j++) page.cards[j].setAttribute('data-state', page.cards[j].children[0].text.indexOf(query) >= 0 ? 'match' : 'dim');
          scheduleRender();
        }, 120);
      });

      // periodic autosave, cleared after a while
      var saveId = loop.setInterval(function () { st.saves++; if (st.saves === 60) loop.clearTimer(saveId); }, 70);
      // a chain of nested timeouts that hits the 4 ms nesting clamp
      var chain = 0;
      (function again() { if (++chain < 400) loop.setTimeout(again, 0); })();

      // scripted user input over five virtual seconds
      var targets = page.cards.concat(page.buttons, page.nodes.filter(function (n) { return n.tag === 'h3'; }));
      for (i = 0; i < 3600; i++) {
        var at = Math.floor(rng() * 4900), kind = rng(), tgt = targets[Math.floor(rng() * targets.length)];
        if (kind < 0.25) loop.setTimeout(function (t) { t.dispatchEvent(new Ev('click', { bubbles: true, cancelable: true })); }, at, tgt);
        else if (kind < 0.9) loop.setTimeout(function (t) { t.dispatchEvent(new Ev('pointermove', { bubbles: true, cancelable: true })); }, at, tgt);
        else if (kind < 0.95) loop.setTimeout(function () { page.root.dispatchEvent(new Ev('scroll')); }, at);
        else loop.setTimeout(function (q) { page.search.dispatchEvent(new Ev('input', { bubbles: true, detail: q })); }, at, 'Card ' + Math.floor(rng() * 5));
      }
      loop.advance(5200);
      var calls = 0;
      for (i = 0; i < page.cards.length; i++) calls += page.cards[i].calls | 0;
      return { loop: loop.stats, st: st, now: loop.now, pending: loop.active.size, micro: loop.micro.length, calls: calls };
    },
    check: function (o) {
      var l = o.loop, s = o.st;
      return [l.timers, l.intervals, l.frames, l.micro, l.cleared, l.trace.toString(16), o.now, o.pending, o.micro, o.calls,
        s.clicks, s.likes, s.archived, s.selected, s.moves, s.scrolls, s.searches, s.renders, s.layouts, s.saves, s.mutations, s.mutBatches, s.onceFired, s.passivePrevented, s.captured, s.stopped].join(',');
    }
  };
})();
