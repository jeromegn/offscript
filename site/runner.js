/* One worker per active page. It can reuse its compiler and the last
   checked script. Every execution instantiates its own guest. */
const offscriptRunner = (() => {
  const url = new URL('playground-worker.js', document.currentScript.src);
  let worker, modules, active, deadline, idle;

  function dispose() {
    clearTimeout(idle);
    if (worker) worker.terminate();
    worker = null;
  }

  function finish(state, status, note = '', text = '', phases, result) {
    clearTimeout(deadline);
    const update = active;
    active = null;
    if (worker) idle = setTimeout(dispose, 60000);
    if (update) update(state, status, note, text, phases, result);
  }

  function stop(reason = 'Stopped', note = 'Run stopped.') {
    dispose();
    finish(reason === 'Stopped' ? 'idle' : 'err', reason, note);
  }

  function duration(ms) {
    if (ms < 0.1) return '<0.1 ms';
    return ms < 1000 ? ms.toFixed(ms < 10 ? 1 : 0) + ' ms' : (ms / 1000).toFixed(2) + ' s';
  }

  function start() {
    clearTimeout(idle);
    if (worker) return;
    // (module (type (struct)))
    if (typeof Worker !== 'function' || typeof DecompressionStream !== 'function' ||
        typeof WebAssembly !== 'object' ||
        !WebAssembly.validate(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 3, 1, 95, 0]))) {
      throw new Error('Use a browser with WebAssembly GC, Web Workers and gzip decompression.');
    }
    const w = worker = new Worker(url);
    w.onmessage = ({data}) => {
      if (worker !== w) return;
      if (data.type === 'modules') {
        modules = data.modules;
      } else if (data.type === 'failed') {
        stop('Could not load Offscript', data.text);
      } else if (active && data.type === 'status') {
        active('run', data.text);
      } else if (active && (data.type === 'result' || data.type === 'error')) {
        const {cached, checkMs, initMs, runMs} = data.timing;
        const total = (checkMs ?? 0) + (initMs ?? 0) + (runMs ?? 0);
        const phases = [cached ? 'Cached' : checkMs, initMs, runMs].filter(ms => ms != null);
        const ok = data.type === 'result';
        const label = ok ? 'Tier 0' : 'Error';
        finish(ok ? 'ok' : 'err', phases.length ? label + ' · ' + duration(total) : label,
          data.text || data.result?.response || Object.keys(data.result?.changes || {}).length ? '' : 'The script finished without printing anything.',
          data.text, phases.length ? phases : null, data.result);
      }
    };
    w.onerror = w.onmessageerror = e => {
      if (worker === w) stop('Worker failed', e.message || 'The playground worker stopped unexpectedly.');
    };
    return modules;
  }

  function run(source, update) {
    if (active) return update('err', 'Busy', 'Stop the current example before starting another.');
    if (typeof source === 'string') {
      if (source.length > 16384) return update('err', 'Script too long', 'Use at most 16,384 characters.');
      if (!source.trim()) return update('idle', 'Nothing to run', 'Write some TypeScript or pick a sample.');
    }
    active = update;
    update('run', modules ? 'Starting…' : 'Preparing Offscript…');
    deadline = setTimeout(() => stop('Timed out', 'Stopped after 30 seconds, including download time.'), 30000);
    try {
      const saved = start();
      worker.postMessage({source, modules: saved});
    } catch (error) {
      stop('Could not start', error.message);
    }
  }

  function prepare(kind) {
    if (worker || active) return;
    try {
      const saved = start();
      worker.postMessage({prepare: kind, modules: saved});
      idle = setTimeout(dispose, 60000);
    } catch { dispose(); } // Report unsupported browsers on Run.
  }

  window.addEventListener('pagehide', () => { stop(); modules = null; });
  function renderTimes(el, phases) {
    el.hidden = !phases;
    if (!phases) return;
    const labels = ['Check + bytecode', 'Initialize', 'Execute'];
    el.replaceChildren(...phases.map((ms, i) => {
      const cell = document.createElement('span');
      const value = document.createElement('strong');
      value.textContent = typeof ms === 'number' ? duration(ms) : ms;
      cell.append(labels[i] + ' ', value);
      return cell;
    }));
  }

  // Build the virtual project on demand from the same blocks the reader can
  // copy. Run and Edit get identical files, arguments and HTTP input.
  function exampleInput(pre, current) {
    const {label: entry, run: mode, files, config, path = '/', body = ''} = pre.dataset;
    const source = pre.querySelector('code').textContent;
    if (!mode && !current) return source;
    const project = {entry, mode: mode || 'script', files: {[entry]: source}};
    if (current) project.current = current;
    if (config) Object.assign(project, JSON.parse(config));
    if (files) {
      for (const file of files.split(' ')) {
        const block = pre.ownerDocument.querySelector(`.body pre[data-label="${CSS.escape(file)}"] code`);
        project.files[file] = block.textContent;
      }
    }
    if (mode === 'http') {
      project.request = {
        method: body ? 'POST' : 'GET',
        url: 'http://127.0.0.1:8000' + path,
        headers: body ? {'content-type': 'application/json'} : {},
        body
      };
    }
    return project;
  }

  // A helper or fixture runs with its importing entry. An independently
  // runnable file (such as an upstream server) always keeps its own action.
  function guideExamples(doc) {
    const examples = new Map();
    const seen = new Map();
    for (const entry of doc.querySelectorAll('.body pre[data-run]')) {
      examples.set(entry, entry);
      for (const file of entry.dataset.files?.split(' ') || []) {
        const helper = doc.querySelector(`.body pre[data-label="${CSS.escape(file)}"]`);
        if (helper && !examples.has(helper)) examples.set(helper, entry);
      }
    }
    // A guide can show successive revisions of the same file.
    for (const [pre, entry] of examples) {
      const label = pre.dataset.label;
      const n = (seen.get(label) || 0) + 1;
      seen.set(label, n);
      examples.set(pre, {entry, key: n === 1 ? label : label + '~' + n});
    }
    return examples;
  }

  // Public links work in a new tab and on reload. Only read our own static
  // guides, and never use the URL as source code or a request destination.
  async function loadExample(id) {
    const slash = id.indexOf('/');
    const slug = id.slice(0, slash);
    if (slash < 1 || !/^[a-z0-9-]+$/.test(slug)) throw new Error('Invalid guide link.');
    const response = await fetch(new URL('docs/' + slug + '/', url), {mode: 'same-origin'});
    if (!response.ok) throw new Error('Could not load the guide.');
    const doc = new DOMParser().parseFromString(await response.text(), 'text/html');
    for (const [pre, {entry, key}] of guideExamples(doc)) {
      if (key === id.slice(slash + 1)) return exampleInput(entry, pre.dataset.label);
    }
    throw new Error('This example is no longer in the guide.');
  }

  // Keep private drafts out of URLs and server logs. Transfer once, on an explicit click.
  const draftKey = 'offscript-playground-draft';
  function connect(link, read) {
    link.addEventListener('click', () => {
      const source = read();
      if (typeof source === 'string' && source.length > 16384) return;
      try {
        sessionStorage.setItem(draftKey, JSON.stringify(source));
        link.hash = 'edit';
      } catch {} // Storage can be disabled. The playground still opens.
    });
  }
  function takeDraft() {
    if (location.hash !== '#edit') return null;
    try {
      const draft = sessionStorage.getItem(draftKey);
      sessionStorage.removeItem(draftKey);
      return JSON.parse(draft);
    } catch { return null; }
  }

  return {run, prepare, stop: () => stop(), renderTimes, guideExamples, exampleInput, loadExample, connect, takeDraft};
})();
