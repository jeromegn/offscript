/* Navigation works without JavaScript. Enhance it with local search and copy controls. */
(function () {
  'use strict';

  const search = document.querySelector('.search');
  search.hidden = false;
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
    function layout() {
      browse.open = !narrow.matches;
      if (browse.open) {
        const here = browse.querySelector('[aria-current="page"]');
        // Scroll only the sidebar, leaving the article or deep link in place.
        const offset = here.getBoundingClientRect().top - browse.getBoundingClientRect().top;
        browse.scrollTop += offset - browse.clientHeight / 2;
      }
    }
    narrow.addEventListener('change', layout);
    layout();

    const links = Array.from(document.querySelectorAll('.on-page a'));
    const headings = links.map(link => document.getElementById(link.hash.slice(1)));
    let current;
    function markSection() {
      if (narrow.matches) return;
      let active = 0;
      headings.forEach((heading, i) => {
        if (heading.getBoundingClientRect().top <= 86) active = i;
      });
      if (window.scrollY + window.innerHeight >= document.documentElement.scrollHeight - 1) {
        active = headings.length - 1;
      }
      if (links[active] === current) return;
      if (current) current.removeAttribute('aria-current');
      current = links[active];
      current.setAttribute('aria-current', 'location');
    }
    window.addEventListener('scroll', markSection, {passive: true});
    window.addEventListener('resize', markSection);
    markSection();
  }

  // site.js binds these buttons after this script runs.
  document.querySelectorAll('.body pre').forEach((pre, index) => {
    const code = pre.querySelector('code');
    const label = pre.dataset.label;
    if (/\.(m?[jt]s|json)$/.test(label)) highlightSource(code, code.textContent);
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
