// Set the layout before waiting for the search index and highlighter.
(() => {
  document.querySelector('.search').hidden = false;
  const browse = document.querySelector('.browse');
  if (!browse) return;
  const narrow = matchMedia('(max-width: 850px)');
  const key = 'offscript-docs-scroll';

  function layout() {
    browse.open = !narrow.matches;
    if (!browse.open) return;
    try { browse.scrollTop = Number(sessionStorage.getItem(key)); } catch {}

    // Keep visible links in place. Reveal an offscreen guide without scrolling the article.
    const item = browse.querySelector('[aria-current="page"]').getBoundingClientRect();
    const box = browse.getBoundingClientRect();
    if (item.bottom <= box.top || item.top >= box.bottom) {
      browse.scrollTop += item.top - box.top - (box.height - item.height) / 2;
    }
  }
  layout();
  narrow.addEventListener('change', layout);
  window.addEventListener('pagehide', () => {
    if (narrow.matches) return;
    try { sessionStorage.setItem(key, browse.scrollTop); } catch {}
  });
})();
