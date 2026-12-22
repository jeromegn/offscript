/* The homepage and full playground share the editor and samples. */
(async function () {
  'use strict';

  var root = document.getElementById('playground');
  if (!root) return;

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
        '// Edit the greeting and run.',
        'function greet(name: string) {',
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
  var times = document.getElementById('pg-times');
  var msgEl = document.getElementById('pg-msg');
  var outEl = document.getElementById('pg-out');
  var fileEl = document.getElementById('pg-file');
  if (!ed || !pick || !runBtn || !stopBtn || !statusEl || !msgEl || !outEl) return;

  function sampleCode(i) { return SAMPLES[i].source ?? SAMPLES[i].code.join('\n') + '\n'; }

  /* ── Syntax colouring ──
     The textarea stays the editor and the only thing assistive technology
     sees. Behind it, an aria-hidden <pre> holds the same text as text nodes
     and <span class> runs (classes c k s t n, styled in base.css); the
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
  const expand = document.getElementById('pg-expand');
  if (expand) offscriptRunner.connect(expand, () => ed.value);
  const full = root.hasAttribute('data-full');
  let draft, loadError;
  if (full) {
    const params = new URLSearchParams(location.search);
    const fragment = new URLSearchParams(location.hash.slice(1));
    // Pasting a second shared project into an open playground can be a
    // same-document navigation. Reinitialize the editor for that project.
    const opened = location.hash;
    window.addEventListener('hashchange', () => {
      if (location.hash.startsWith('#project=') && location.hash !== opened) location.reload();
    });
    try {
      if (fragment.has('project') || params.has('edit')) {
        draft = readProject(fragment.get('project'));
      } else if (params.has('example')) {
        // Older bookmarks identified a block in a separate guide.
        ed.readOnly = true;
        setStatus('idle', 'Opening example…');
        draft = await offscriptRunner.loadExample(params.get('example'));
      } else {
        draft = offscriptRunner.takeDraft();
      }
    } catch (error) {
      loadError = error.message;
      draft = '';
    } finally {
      ed.readOnly = false;
    }
  }
  const project = full ? projectEditor({samples: SAMPLES, editor: ed, setCode, run, ready, draft}) : null;
  var drafts = [];
  var current = 0;
  SAMPLES.forEach(function (s, i) {
    var o = document.createElement('option');
    o.value = String(i);
    o.textContent = s.name;
    pick.appendChild(o);
  });
  pick.value = '0';
  if (project) project.select(SAMPLES[0]);
  else setCode(sampleCode(0));
  pick.disabled = false;
  pick.addEventListener('change', function () {
    var next = Number(pick.value);
    if (!SAMPLES[next] || next === current) return;
    if (ed.value.length > MAX_SOURCE) {
      pick.value = String(current);
      show('Shorten the script to 16,384 characters before changing samples.', '');
      return;
    }
    if (!project) drafts[current] = ed.value;
    current = next;
    if (project) project.select(SAMPLES[next]);
    else setCode(drafts[next] != null ? drafts[next] : sampleCode(next));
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
    project?.output();
    times.hidden = true;
    setStatus('idle', 'Ready');
    show(project?.isHTTP() ? 'Press Send to test the handler.' : 'Press Run to see console output.', '');
  }

  /* Disabling the focused button would drop keyboard focus on the floor. */
  function setRunning(on) {
    var from = on ? runBtn : stopBtn;
    var to = on ? stopBtn : runBtn;
    var hadFocus = document.activeElement === from;
    to.disabled = false;
    if (hadFocus) to.focus();
    from.disabled = true;
    pick.disabled = on;
    project?.busy(on);
    root.setAttribute('aria-busy', String(on));
  }

  function run() {
    if (runBtn.disabled) return;
    project?.output();
    let source;
    try {
      source = project ? project.input() : ed.value;
    } catch (error) {
      times.hidden = true;
      setStatus('err', 'Check project');
      show('', error.message);
      return;
    }
    offscriptRunner.run(source, (state, status, note, output, phases, result) => {
      offscriptRunner.renderTimes(times, phases);
      setStatus(state, status);
      if (result) project?.output(result);
      show(note, output);
      setRunning(state === 'run');
    });
  }

  runBtn.addEventListener('click', run);
  stopBtn.addEventListener('click', offscriptRunner.stop);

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
    if (loadError) {
      setStatus('err', 'Example unavailable');
      show(loadError + ' Return to the guide or choose a sample.', '');
    } else if (project) offscriptRunner.prepare(project.plainScript() ? 'script' : 'project');
  }
})();
