/* Offscript playground UI.
 *
 * The editor highlights TypeScript locally. Checking and execution run in a
 * fresh worker on each Run. Only the two immutable WebAssembly modules are
 * shared across runs. Stop and the timeout terminate the worker.
 */
(function () {
  'use strict';

  var root = document.getElementById('playground');
  if (!root) return;

  var WORKER_URL = 'playground-worker.js';
  var TIMEOUT_MS = 30000;
  var MAX_SOURCE = 16384;

  /* Samples: strict TypeScript using only erasable syntax (no enums,
     namespaces or parameter properties), no imports or I/O. Add, remove or
     reorder freely; the first one is loaded into the editor. Long lines
     scroll sideways on phones (about 32 columns fit), so keep them short.
     scripts/test-playground.cjs matches one output line from each. */
  var SAMPLES = [
    {
      name: 'Hello, Offscript',
      code: [
        '// Change the greeting and press Run.',
        'function greet(name: string): string {',
        '  return `Hello from ${name}!`;',
        '}',
        '',
        'const answer: number = 6 * 7;',
        'console.log(greet("Offscript"));',
        'console.log(`6 * 7 = ${answer}`);'
      ]
    },
    {
      name: 'Array map and reduce',
      code: [
        'interface Order {',
        '  item: string;',
        '  price: number;',
        '  qty: number;',
        '}',
        '',
        'interface LineTotal {',
        '  item: string;',
        '  total: number;',
        '}',
        '',
        'const orders: Order[] = [',
        '  { item: "keyboard", price: 80, qty: 2 },',
        '  { item: "monitor", price: 240, qty: 1 },',
        '  { item: "cable", price: 9, qty: 5 },',
        '];',
        '',
        'const totals: LineTotal[] = orders.map(',
        '  (o) => ({',
        '    item: o.item,',
        '    total: o.price * o.qty,',
        '  }),',
        ');',
        '',
        'const sum: number = totals.reduce(',
        '  (acc, t) => acc + t.total,',
        '  0,',
        ');',
        '',
        'const big: string[] = totals',
        '  .filter((t) => t.total > 100)',
        '  .map((t) => t.item);',
        '',
        'for (const t of totals) {',
        '  console.log(`${t.item}: ${t.total}`);',
        '}',
        'console.log("Sum:", sum);',
        'console.log("Over 100:", big.join(", "));'
      ]
    },
    {
      name: 'Loops',
      code: [
        '// for: FizzBuzz',
        'function fizzBuzz(i: number): string {',
        '  let word = "";',
        '  if (i % 3 === 0) word += "Fizz";',
        '  if (i % 5 === 0) word += "Buzz";',
        '  return word || String(i);',
        '}',
        '',
        'for (let i = 1; i <= 15; i++) {',
        '  console.log(fizzBuzz(i));',
        '}',
        '',
        '// while: Collatz steps from 27',
        'let n = 27;',
        'let steps = 0;',
        'while (n !== 1) {',
        '  n = n % 2 === 0 ? n / 2 : 3 * n + 1;',
        '  steps++;',
        '}',
        'console.log(`27 reaches 1 in ${steps} steps`);'
      ]
    },
    {
      name: 'Functions',
      code: [
        '// Recursion',
        'function fib(n: number): number {',
        '  return n < 2 ? n : fib(n - 1) + fib(n - 2);',
        '}',
        '',
        '// Closure',
        'function counter(start = 0): () => number {',
        '  let count = start;',
        '  return () => ++count;',
        '}',
        '',
        '// Generic higher-order function',
        'function twice<T>(f: (x: T) => T) {',
        '  return (x: T): T => f(f(x));',
        '}',
        'const addThree = (x: number) => x + 3;',
        '',
        'const next = counter(10);',
        'console.log("fib(20) =", fib(20));',
        'console.log("counter:", next(), next(), next());',
        'console.log("twice(addThree)(1) =", twice(addThree)(1));'
      ]
    },
    {
      name: 'Classes',
      code: [
        'abstract class Shape {',
        '  readonly name: string;',
        '',
        '  constructor(name: string) {',
        '    this.name = name;',
        '  }',
        '',
        '  abstract area(): number;',
        '',
        '  describe(): string {',
        '    const a = this.area().toFixed(2);',
        '    return `${this.name}: area ${a}`;',
        '  }',
        '}',
        '',
        'class Circle extends Shape {',
        '  readonly r: number;',
        '',
        '  constructor(r: number) {',
        '    super("circle");',
        '    this.r = r;',
        '  }',
        '',
        '  area(): number {',
        '    return Math.PI * this.r ** 2;',
        '  }',
        '}',
        '',
        'class Rect extends Shape {',
        '  readonly w: number;',
        '  readonly h: number;',
        '',
        '  constructor(w: number, h: number) {',
        '    super("rect");',
        '    this.w = w;',
        '    this.h = h;',
        '  }',
        '',
        '  area(): number {',
        '    return this.w * this.h;',
        '  }',
        '}',
        '',
        'const shapes: Shape[] = [',
        '  new Circle(1.5),',
        '  new Rect(3, 4),',
        '];',
        'for (const s of shapes) {',
        '  console.log(s.describe());',
        '}'
      ]
    }
  ];

  var ed = document.getElementById('pg-code');
  var pick = document.getElementById('pg-sample');
  var runBtn = document.getElementById('pg-run');
  var stopBtn = document.getElementById('pg-stop');
  var statusEl = document.getElementById('pg-status');
  var msgEl = document.getElementById('pg-msg');
  var outEl = document.getElementById('pg-out');
  var fileEl = document.getElementById('pg-file');
  if (!ed || !pick || !runBtn || !stopBtn || !statusEl || !msgEl || !outEl) return;

  function sampleCode(i) { return SAMPLES[i].code.join('\n') + '\n'; }

  /* ── Syntax colouring ──
     The textarea stays the editor and the only thing assistive technology
     sees. Behind it, an aria-hidden <pre> holds the same text as text nodes
     and <span class> runs (classes c k s t n, styled in index.html); the
     textarea's own glyphs are transparent. The <pre> sets the size of both
     and the wrapper scrolls them together, so there is no scroll syncing.

     Cost: one linear scan and one DOM rebuild per edit. A full 16 KiB script
     is a few thousand nodes. Past HL_MAX the text is shown uncoloured as a
     single text node, so a huge paste stays cheap. Nothing is cached. */
  var HL_MAX = 32768;
  var wrap = document.getElementById('pg-edw');
  var hl = document.getElementById('pg-hl');
  var lines = document.getElementById('pg-lines');
  var live = !!(wrap && hl);
  var scroller = live ? wrap : ed;

  var painted = null;
  var lineCount = 0;
  function paint() {
    if (!live) return;
    var src = ed.value;
    if (src === painted) return;
    painted = src;
    // One text node for the gutter. Typing within a line leaves it alone.
    var count = src.length <= HL_MAX ? 1 : 0;
    if (count) {
      for (var i = src.indexOf('\n'); i !== -1; i = src.indexOf('\n', i + 1)) count++;
    }
    if (lines && count !== lineCount) {
      lineCount = count;
      var labels = count ? '1' : '';
      for (var n = 2; n <= count; n++) labels += '\n' + n;
      lines.textContent = labels;
    }
    // A trailing empty line needs the same height as in the textarea.
    if (src.length <= HL_MAX) highlightSource(hl, src, '\n');
    else hl.textContent = src + '\n';
  }
  function setCode(text) {
    ed.value = text;
    paint();
    ed.setSelectionRange(0, 0);
    scroller.scrollTop = 0;
    scroller.scrollLeft = 0;
  }
  if (live) {
    wrap.classList.add('live');
    ed.addEventListener('input', paint);
    /* The textarea is as large as its text, so it has nothing to scroll;
       undo any offset a browser applies anyway while revealing the caret. */
    ed.addEventListener('scroll', function () {
      if (ed.scrollTop) ed.scrollTop = 0;
      if (ed.scrollLeft) ed.scrollLeft = 0;
    });
  }

  /* ── Samples: switching keeps each sample's edits for this page view ── */
  var drafts = [];
  var current = 0;
  SAMPLES.forEach(function (s, i) {
    var o = document.createElement('option');
    o.value = String(i);
    o.textContent = s.name;
    pick.appendChild(o);
  });
  pick.value = '0';
  setCode(sampleCode(0));
  pick.disabled = false;
  pick.addEventListener('change', function () {
    var next = Number(pick.value);
    if (!SAMPLES[next] || next === current) return;
    if (ed.value.length > MAX_SOURCE) {
      pick.value = String(current);
      show('Shorten the script to 16,384 characters before changing samples.', '');
      return;
    }
    drafts[current] = ed.value;
    current = next;
    setCode(drafts[next] != null ? drafts[next] : sampleCode(next));
    ready();
  });
  /* ── Output pane ── */
  function setStatus(state, text) {
    root.setAttribute('data-state', state);
    statusEl.textContent = text;
  }
  /* Notes written by this UI go in msgEl; outEl only ever holds worker text. */
  function show(note, output) {
    msgEl.textContent = note || '';
    msgEl.hidden = !note;
    outEl.textContent = output || '';
    outEl.hidden = !output;
  }
  function ready() {
    if (location.protocol === 'file:') return;
    setStatus('idle', 'Ready');
    show('Press Run to see console output.' + (modules ? '' : ' The first run downloads Offscript.'), '');
  }
  function elapsed(ms) {
    return ms < 1000 ? Math.max(1, Math.round(ms)) + ' ms' : (ms / 1000).toFixed(2) + ' s';
  }

  /* ── Run lifecycle ── */
  var worker = null;
  var modules = null;
  var timer = 0;
  var started = 0;

  /* Disabling the focused button would drop keyboard focus on the floor. */
  function setRunning(on) {
    var from = on ? runBtn : stopBtn;
    var to = on ? stopBtn : runBtn;
    var hadFocus = document.activeElement === from;
    to.disabled = false;
    if (hadFocus) to.focus();
    from.disabled = true;
    pick.disabled = on;
    root.setAttribute('aria-busy', String(on));
  }

  function finish(state, status, note, output) {
    if (!worker) return;
    clearTimeout(timer);
    worker.onmessage = worker.onerror = worker.onmessageerror = null;
    worker.terminate();
    worker = null;
    setStatus(state, status);
    show(note, output);
    setRunning(false);
  }

  /* (module (type (struct))): validates only where WebAssembly GC exists. */
  function hasWasmGC() {
    try {
      return typeof WebAssembly === 'object' &&
        WebAssembly.validate(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 3, 1, 95, 0]));
    } catch (e) { return false; }
  }

  function run() {
    if (worker || runBtn.disabled) return;
    var source = ed.value;
    if (source.length > MAX_SOURCE) {
      setStatus('err', 'Script too long');
      show('Use at most 16,384 characters. Your full script is still in the editor.', '');
      return;
    }
    if (!source.trim()) {
      setStatus('idle', 'Nothing to run');
      show('The editor is empty. Write some TypeScript or pick a sample.', '');
      return;
    }
    if (typeof Worker !== 'function' || typeof DecompressionStream !== 'function' || !hasWasmGC()) {
      setStatus('err', 'Unsupported browser');
      show('Use a browser with WebAssembly GC, Web Workers and gzip decompression, or try the CLI below.', '');
      return;
    }
    var w;
    try {
      w = new Worker(WORKER_URL);
    } catch (e) {
      setStatus('err', 'Could not start');
      show('The browser refused to start the playground worker' + (e && e.message ? ': ' + e.message : '.'), '');
      return;
    }
    worker = w;
    started = performance.now();
    setStatus('run', 'Starting…');
    show('', '');
    setRunning(true);
    timer = setTimeout(function () {
      if (worker !== w) return;
      finish('err', 'Timed out', 'Stopped after ' + TIMEOUT_MS / 1000 + ' seconds, including download time.', '');
    }, TIMEOUT_MS);
    w.onmessage = function (e) {
      if (worker !== w) return;
      var m = e.data;
      if (m && m.type === 'modules' && m.compiler instanceof WebAssembly.Module && m.runtime instanceof WebAssembly.Module) {
        modules = { compiler: m.compiler, runtime: m.runtime };
        return;
      }
      if (!m || typeof m.text !== 'string') return;
      if (m.type === 'status') {
        setStatus('run', m.text || 'Running…');
      } else if (m.type === 'result') {
        var took = elapsed(performance.now() - started);
        finish('ok', 'Tier 0 · ' + took, m.text ? '' : 'The script finished without printing anything.', m.text);
      } else if (m.type === 'error') {
        finish('err', 'Error', m.text ? '' : 'The run failed without an error message.', m.text);
      }
    };
    w.onerror = function (e) {
      if (worker !== w) return;
      finish('err', 'Worker failed', 'The playground worker could not load or stopped unexpectedly' + (e && e.message ? ': ' + e.message : '.'), '');
    };
    w.onmessageerror = function () {
      if (worker !== w) return;
      finish('err', 'Worker failed', 'The playground worker sent a message this page could not read.', '');
    };
    w.postMessage({ source: source, modules: modules });
  }

  function stop() {
    finish('idle', 'Stopped', 'Run stopped.', '');
  }

  runBtn.addEventListener('click', run);
  stopBtn.addEventListener('click', stop);
  window.addEventListener('pagehide', function () {
    modules = null;
    if (worker) finish('idle', 'Stopped', 'Run stopped.', '');
  });

  /* ── Editor keys ──
     Ctrl/Cmd+Enter runs. Tab indents, so Esc then Tab (or Shift+Tab) is the
     keyboard way out of the editor. Enter keeps the current indentation. */
  function insert(text) {
    var ok = false;
    try { ok = document.execCommand('insertText', false, text); } catch (e) {}
    if (!ok) {
      ed.setRangeText(text, ed.selectionStart, ed.selectionEnd, 'end');
      paint();
    }
  }
  var escaped = false;
  ed.addEventListener('keydown', function (e) {
    if (e.isComposing) return;
    var wasEscaped = escaped;
    escaped = e.key === 'Escape';
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      run();
    } else if (e.key === 'Tab' && !e.shiftKey && !e.ctrlKey && !e.altKey && !e.metaKey) {
      if (wasEscaped) return;
      e.preventDefault();
      insert('  ');
    } else if (e.key === 'Enter' && !e.shiftKey && !e.altKey) {
      var v = ed.value;
      var at = ed.selectionStart;
      var indent = /^[ \t]*/.exec(v.slice(v.lastIndexOf('\n', at - 1) + 1, at))[0];
      if (!indent) return;
      e.preventDefault();
      insert('\n' + indent);
    }
  });
  ed.addEventListener('blur', function () { escaped = false; });

  /* ── Availability ──
     Browsers refuse to start workers and fetch Wasm from file:// pages. */
  if (location.protocol === 'file:') {
    setStatus('idle', 'Needs HTTP');
    show('', '');
    if (fileEl) fileEl.hidden = false;
  } else {
    ready();
    runBtn.disabled = false;
  }
})();
