/* Navigation works without JavaScript. Enhance it with local search and copy controls. */
(function () {
  'use strict';

  const search = document.querySelector('.search');
  const browse = document.querySelector('.browse');
  const base = browse ? '../' : './';
  if (!browse) {
    // Keep bookmarked links into the old six-section guide working.
    function followBookmark() {
      const topic = location.hash.slice(1);
      if (topic === 'offline') location.replace('install/#offline');
      else if (['install', 'run', 'serve', 'packages', 'compile', 'upgrade'].includes(topic)) {
        location.replace(topic + '/');
      }
    }
    followBookmark();
    window.addEventListener('hashchange', followBookmark);
  } else {
    const narrow = matchMedia('(max-width: 850px)');
    const sidebar = browse.closest('.sidebar');
    const footer = document.querySelector('.foot');
    const links = Array.from(document.querySelectorAll('.on-page a'));
    const headings = links.map(link => document.getElementById(link.hash.slice(1)));
    let overlap = 0;
    let current;
    function updateGuide() {
      if (narrow.matches) return;
      // Let the footer take space from the bottom of the list, keeping search pinned.
      const visible = Math.max(0, window.innerHeight - footer.getBoundingClientRect().top);
      let active = 0;
      headings.forEach((heading, i) => {
        if (heading.getBoundingClientRect().top <= 86) active = i;
      });
      if (window.scrollY + window.innerHeight >= document.documentElement.scrollHeight - 1) {
        active = headings.length - 1;
      }
      if (visible !== overlap) {
        overlap = visible;
        sidebar.style.setProperty('--footer-visible', visible + 'px');
      }
      if (links[active] === current) return;
      if (current) current.removeAttribute('aria-current');
      current = links[active];
      current.setAttribute('aria-current', 'location');
    }
    window.addEventListener('scroll', updateGuide, {passive: true});
    window.addEventListener('resize', updateGuide);
    updateGuide();
  }

  // site.js binds these buttons after this script runs.
  document.querySelectorAll('.body pre').forEach((pre, index) => {
    const code = pre.querySelector('code');
    const label = pre.dataset.label;
    highlightSource(code, code.textContent, '', label);
    if (label === 'Output') return;
    code.id = 'code-' + (index + 1);
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'copy';
    button.dataset.target = code.id;
    button.textContent = 'Copy';
    button.setAttribute('aria-label', 'Copy ' + label);
    pre.append(button);
  });

  const examples = document.querySelector('.body pre[data-run]')
    ? offscriptRunner.guideExamples(document) : new Map();
  const runButtons = [];
  // One native GET form for the guide. Only the edit marker goes to the
  // static host. Put the selected project in the fragment at submit time.
  if (examples.size && location.protocol !== 'file:') {
    const form = document.createElement('form');
    form.id = 'edit-example';
    form.hidden = true;
    form.addEventListener('submit', event => {
      const pre = event.submitter.closest('pre');
      const input = offscriptRunner.exampleInput(examples.get(pre).entry, pre.dataset.label);
      form.action = '../../playground/#' + new URLSearchParams({project: JSON.stringify(input)});
    });
    document.body.append(form);
    examples.forEach(addActions);
  }
  function addActions({entry}, pre) {
    const actions = document.createElement('span');
    actions.className = 'example-actions';
    const edit = document.createElement('button');
    edit.type = 'submit';
    edit.setAttribute('form', 'edit-example');
    edit.className = 'example-edit';
    edit.name = 'edit';
    edit.value = '1';
    edit.textContent = 'Edit';
    edit.title = 'Edit in the playground';
    edit.setAttribute('aria-label', 'Edit ' + pre.dataset.label + ' in the playground');
    actions.append(edit, pre.querySelector('.copy'));
    pre.append(actions);
    // Supporting files open in the same project. Only its entry runs it.
    if (entry !== pre) return;
    const run = document.createElement('button');
    run.type = 'button';
    run.className = 'example-run';
    run.textContent = 'Run';
    run.setAttribute('aria-label', 'Run ' + entry.dataset.label);
    edit.after(run);
    runButtons.push(run);
    const output = document.createElement('span');
    output.className = 'example-output';
    output.hidden = true;
    output.setAttribute('role', 'status');
    const status = document.createElement('span');
    const result = document.createElement('span');
    const times = document.createElement('span');
    times.className = 'run-times';
    output.append(status, result, times);
    pre.append(output);
    run.addEventListener('click', () => {
      if (pre.dataset.state === 'run') return offscriptRunner.stop();
      const input = offscriptRunner.exampleInput(entry);
      offscriptRunner.run(input, (state, label, note, text, phases, details) => {
        pre.dataset.state = state;
        run.textContent = state === 'run' ? 'Stop' : 'Run';
        run.setAttribute('aria-label', (state === 'run' ? 'Stop ' : 'Run ') + entry.dataset.label);
        for (const other of runButtons) {
          if (other !== run) other.disabled = state === 'run';
        }
        output.hidden = false;
        status.textContent = label;
        const response = details?.response;
        if (response) {
          const headers = Object.entries(response.headers).map(([key, value]) => key + ': ' + value);
          const request = input.request.method + ' ' + (entry.dataset.path || '/');
          // Render HTML, including SSR output, as source.
          const lines = [request + ' → ' + response.status, ...headers, '', response.body];
          if (text) lines.push('', text);
          result.textContent = lines.join('\n');
        } else {
          result.textContent = text || note || '';
        }
        offscriptRunner.renderTimes(times, phases);
      });
    });
  }

  const input = search.querySelector('input');
  const results = document.getElementById('results');
  const status = results.querySelector('p');
  let selected;

  function choose(link) {
    if (selected) selected.removeAttribute('aria-current');
    selected = link;
    if (link) link.setAttribute('aria-current', 'true');
  }

  function display() {
    const query = input.value.trim().toLowerCase();
    if (!query) {
      results.hidden = true;
      return;
    }
    const terms = query.split(/\s+/);
    const matches = [];
    for (const [slug, title, category, words] of guideIndex) {
      // Prefer exact commands and titles, then topic names, then body text.
      const name = title.toLowerCase();
      const fields = [name, slug, category.toLowerCase(), words];
      const ranks = terms.map(term => fields.findIndex(field => field.includes(term)));
      if (ranks.includes(-1)) continue;
      const score = query === slug || query === name ? -1 : ranks.reduce((a, b) => a + b, 0);
      matches.push({slug, title, category, score});
    }
    matches.sort((a, b) => a.score - b.score);
    results.replaceChildren(status);
    results.hidden = false;
    status.textContent = matches.length ? matches.length + (matches.length === 1 ? ' guide' : ' guides')
      : 'No matches. Try a command or a topic.';
    for (const match of matches) {
      const link = document.createElement('a');
      const title = document.createElement('strong');
      const category = document.createElement('span');
      link.href = base + match.slug + '/';
      title.textContent = match.title;
      category.textContent = match.category;
      link.append(title, category);
      results.append(link);
    }
    results.scrollTop = 0;
    choose(results.querySelector('a'));
  }

  document.addEventListener('keydown', event => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.isComposing) return;
    if (event.key === '/' && event.target !== input) {
      event.preventDefault();
      input.focus();
      input.select();
    } else if (event.key === 'Escape' && search.contains(event.target)) {
      event.preventDefault();
      input.focus();
      results.hidden = true;
    } else if (event.target === input && !results.hidden && selected) {
      if (event.key === 'Enter') {
        selected.click();
      } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault();
        const down = event.key === 'ArrowDown';
        const next = down ? selected.nextElementSibling : selected.previousElementSibling;
        if (next && next.matches('a')) choose(next);
        selected.scrollIntoView({block: 'nearest'});
      }
    }
  });
  input.addEventListener('input', display);
  input.addEventListener('focus', display);
  input.addEventListener('click', () => { if (results.hidden) display(); });
  results.addEventListener('focusin', event => choose(event.target));
  search.addEventListener('focusout', event => {
    if (!search.contains(event.relatedTarget)) results.hidden = true;
  });
})();
