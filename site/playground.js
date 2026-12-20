/* Offscript playground UI.
 *
 * Only the editor, samples and run controls live here. Compilation and
 * execution happen in playground-worker.js, which is not fetched until the
 * first Run. One classic Worker per run:
 *
 *   page   -> worker  {source: string, compiler: WebAssembly.Module | null}
 *   worker -> page    {type: 'compiler', module}   reusable compiler code
 *   worker -> page    {type: 'status', text}   progress, any number of times
 *                     {type: 'result', text}   console output, ends the run
 *                     {type: 'error',  text}   compile or runtime error, ends the run
 *
 * The worker is terminated after a result or error, after TIMEOUT_MS, or on Stop.
 */
(function () {
  'use strict';

  var root = document.getElementById('playground');
  if (!root) return;

  var WORKER_URL = 'playground-worker.js';
  var TIMEOUT_MS = 30000;
  var MAX_SOURCE = 16384;

  /* Samples: plain JavaScript, no imports or I/O. Add, remove or reorder
     freely; the first one is loaded into the editor. Long lines scroll
     sideways on phones (about 32 columns fit), so keep them short. */
  var SAMPLES = [
    {
      name: 'console.log',
      code: [
        '// Edit this, then press Run.',
        'const name = "Offscript";',
        'const answer = 6 * 7;',
        '',
        'console.log("Hello from " + name + "!");',
        'console.log(`6 * 7 = ${answer}`);',
        'console.log("Several values:", 1, true, null);',
        'console.log([1, 2, 3].join(" < "));',
        'console.log(JSON.stringify({ name, answer }));'
      ]
    },
    {
      name: 'Array map and reduce',
      code: [
        'const orders = [',
        '  { item: "keyboard", price: 80, qty: 2 },',
        '  { item: "monitor", price: 240, qty: 1 },',
        '  { item: "cable", price: 9, qty: 5 },',
        '];',
        '',
        'const totals = orders.map((o) => ({',
        '  item: o.item,',
        '  total: o.price * o.qty,',
        '}));',
        '',
        'const sum = totals.reduce(',
        '  (acc, t) => acc + t.total,',
        '  0',
        ');',
        '',
        'const big = totals',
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
        'for (let i = 1; i <= 15; i++) {',
        '  let word = "";',
        '  if (i % 3 === 0) word += "Fizz";',
        '  if (i % 5 === 0) word += "Buzz";',
        '  console.log(word || i);',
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
        'function fib(n) {',
        '  return n < 2 ? n : fib(n - 1) + fib(n - 2);',
        '}',
        '',
        '// Closure',
        'function counter(start = 0) {',
        '  let count = start;',
        '  return () => ++count;',
        '}',
        '',
        '// Higher-order function',
        'const twice = (f) => (x) => f(f(x));',
        'const addThree = (x) => x + 3;',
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
        'class Shape {',
        '  constructor(name) {',
        '    this.name = name;',
        '  }',
        '  describe() {',
        '    const a = this.area().toFixed(2);',
        '    return `${this.name}: area ${a}`;',
        '  }',
        '}',
        '',
        'class Circle extends Shape {',
        '  constructor(r) {',
        '    super("circle");',
        '    this.r = r;',
        '  }',
        '  area() {',
        '    return Math.PI * this.r ** 2;',
        '  }',
        '}',
        '',
        'class Rect extends Shape {',
        '  constructor(w, h) {',
        '    super("rect");',
        '    this.w = w;',
        '    this.h = h;',
        '  }',
        '  area() {',
        '    return this.w * this.h;',
        '  }',
        '}',
        '',
        'const shapes = [new Circle(1.5), new Rect(3, 4)];',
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
  var resetBtn = document.getElementById('pg-reset');
  var statusEl = document.getElementById('pg-status');
  var msgEl = document.getElementById('pg-msg');
  var outEl = document.getElementById('pg-out');
  var fileEl = document.getElementById('pg-file');
  if (!ed || !pick || !runBtn || !stopBtn || !statusEl || !msgEl || !outEl) return;

  function sampleCode(i) { return SAMPLES[i].code.join('\n') + '\n'; }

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
  ed.value = sampleCode(0);
  pick.disabled = false;
  pick.addEventListener('change', function () {
    var next = Number(pick.value);
    if (!SAMPLES[next] || next === current) return;
    if (ed.value.length > MAX_SOURCE) {
      pick.value = String(current);
      show('Shorten the script to 16,384 characters or reset it before changing samples.', '');
      return;
    }
    drafts[current] = ed.value;
    current = next;
    ed.value = drafts[next] != null ? drafts[next] : sampleCode(next);
    ed.setSelectionRange(0, 0);
    ed.scrollTop = 0;
    ed.scrollLeft = 0;
    ready();
  });
  if (resetBtn) {
    resetBtn.disabled = false;
    resetBtn.addEventListener('click', function () {
      drafts[current] = null;
      ed.value = sampleCode(current);
      ed.setSelectionRange(0, 0);
      ed.scrollTop = 0;
      ed.scrollLeft = 0;
      ready();
      ed.focus();
    });
  }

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
    show('Press Run to see console output.' + (compiler ? '' : ' The first run downloads the compiler (7 MiB).'), '');
  }
  function elapsed(ms) {
    return ms < 1000 ? Math.max(1, Math.round(ms)) + ' ms' : (ms / 1000).toFixed(2) + ' s';
  }

  /* ── Run lifecycle ── */
  var worker = null;
  var compiler = null;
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
    if (resetBtn) resetBtn.disabled = on;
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
      show('The editor is empty. Write some JavaScript or pick a sample.', '');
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
      finish('err', 'Timed out', 'Stopped after ' + TIMEOUT_MS / 1000 + ' seconds, including compiler download time.', '');
    }, TIMEOUT_MS);
    w.onmessage = function (e) {
      if (worker !== w) return;
      var m = e.data;
      if (m && m.type === 'compiler' && m.module instanceof WebAssembly.Module) {
        compiler = m.module;
        return;
      }
      if (!m || typeof m.text !== 'string') return;
      if (m.type === 'status') {
        setStatus('run', m.text || 'Running…');
      } else if (m.type === 'result') {
        var took = elapsed(performance.now() - started);
        finish('ok', 'Finished in ' + took, m.text ? '' : 'The script finished without printing anything.', m.text);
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
    w.postMessage({ source: source, compiler: compiler });
  }

  function stop() {
    finish('idle', 'Stopped', 'Run stopped.', '');
  }

  runBtn.addEventListener('click', run);
  stopBtn.addEventListener('click', stop);
  window.addEventListener('pagehide', function () {
    compiler = null;
    if (worker) finish('idle', 'Stopped', 'Run stopped.', '');
  });

  /* ── Editor keys ──
     Ctrl/Cmd+Enter runs. Tab indents, so Esc then Tab (or Shift+Tab) is the
     keyboard way out of the editor. Enter keeps the current indentation. */
  function insert(text) {
    var ok = false;
    try { ok = document.execCommand('insertText', false, text); } catch (e) {}
    if (!ok) ed.setRangeText(text, ed.selectionStart, ed.selectionEnd, 'end');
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
