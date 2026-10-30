// app-vdom: a React-like stack on the fake DOM. Function components expand to
// element trees (createElement with rest children, spread props), a keyed
// reconciler (common prefix/suffix, key map, longest increasing subsequence)
// emits a patch list, the patch list is applied to the fake DOM, and a
// delegated root listener turns bubbling DOM events into synthetic events that
// call onClick/onInput props and re-render the app once per event.
var __bench = (function () {
  var FNode = FakeDOM.FNode, serialize = FakeDOM.serialize, dispatchEvent = FakeDOM.dispatchEvent;
  function makeRng(seed) {
    var s = seed >>> 0;
    return function () { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s / 4294967296; };
  }
  function mix(h, x) { return Math.imul(h ^ x, 16777619) >>> 0; }
  function hashString(h, str) {
    for (var i = 0; i < str.length; i++) h = mix(h, str.charCodeAt(i));
    return h;
  }

  // ---- virtual nodes
  var EMPTY = {}, NO_CHILDREN = [];
  function flatten(c, out) {
    if (c == null || c === false || c === true) return;
    if (Array.isArray(c)) { for (var i = 0; i < c.length; i++) flatten(c[i], out); }
    else if (typeof c === 'object') out.push(c);
    else out.push({ type: '#text', props: EMPTY, key: null, children: NO_CHILDREN, text: String(c), dom: null });
  }
  function h(type, props, ...children) {
    var list = [];
    flatten(children, list);
    return { type: type, props: props || EMPTY, key: props && props.key != null ? props.key : null, children: list, text: '', dom: null };
  }
  function expand(v) {
    while (typeof v.type === 'function') {
      var props = Object.assign({}, v.props, { children: v.children });
      var r = v.type(props);
      if (v.key != null && r.key == null) r.key = v.key;
      v = r;
    }
    for (var i = 0; i < v.children.length; i++) v.children[i] = expand(v.children[i]);
    return v;
  }

  // ---- DOM creation and prop application
  function hyphenate(s) { return s.replace(/[A-Z]/g, function (c) { return '-' + c.toLowerCase(); }); }
  function styleText(style) {
    var keys = Object.keys(style), parts = [];
    for (var i = 0; i < keys.length; i++) parts.push(hyphenate(keys[i]) + ':' + style[keys[i]]);
    return parts.join(';');
  }
  function setProp(dom, name, value) {
    if (name === 'key' || name === 'children' || (name.charCodeAt(0) === 111 && name.charCodeAt(1) === 110)) return;
    if (name === 'className') name = 'class';
    if (value === false || value == null) { dom.removeAttribute(name); return; }
    if (name === 'style' && typeof value === 'object') value = styleText(value);
    dom.setAttribute(name, value === true ? '' : value);
  }
  function createDom(v) {
    var dom = new FNode(v.type);
    if (v.type === '#text') dom.text = v.text;
    else {
      for (var name in v.props) setProp(dom, name, v.props[name]);
      for (var i = 0; i < v.children.length; i++) dom.appendChild(createDom(v.children[i]));
    }
    dom.props = v.props;
    v.dom = dom;
    return dom;
  }

  // ---- diff: produces a patch list
  var CREATE = 0, REMOVE = 1, MOVE = 2, TEXT = 3, PROPS = 4;
  function sameVnode(a, b) { return a.type === b.type && a.key === b.key; }
  function propEq(a, b) {
    if (a === b) return true;
    if (a && b && typeof a === 'object' && typeof b === 'object') {
      var ka = Object.keys(a), kb = Object.keys(b);
      if (ka.length !== kb.length) return false;
      for (var i = 0; i < ka.length; i++) if (a[ka[i]] !== b[ka[i]]) return false;
      return true;
    }
    return false;
  }
  function diff(o, n, patches) {
    n.dom = o.dom;
    n.dom.props = n.props;
    if (n.type === '#text') {
      if (n.text !== o.text) patches.push({ op: TEXT, vnode: n, parent: null, anchor: null, set: null, del: null });
      return;
    }
    var set = null, del = null, k;
    for (k in n.props) {
      if (k.charCodeAt(0) === 111) continue; // handlers are read from dom.props at dispatch
      if (!propEq(n.props[k], o.props[k])) (set || (set = {}))[k] = n.props[k];
    }
    for (k in o.props) if (!(k in n.props) && k.charCodeAt(0) !== 111) (del || (del = [])).push(k);
    if (set || del) patches.push({ op: PROPS, vnode: n, parent: null, anchor: null, set: set, del: del });
    diffChildren(o, n, patches);
  }
  function lis(arr) { // indices of a longest increasing subsequence of arr, skipping -1
    var p = arr.slice(), result = [], i, j, u, v, c;
    for (i = 0; i < arr.length; i++) {
      var x = arr[i];
      if (x === -1) continue;
      if (result.length === 0 || arr[result[result.length - 1]] < x) { p[i] = result.length ? result[result.length - 1] : -1; result.push(i); continue; }
      u = 0; v = result.length - 1;
      while (u < v) { c = (u + v) >> 1; if (arr[result[c]] < x) u = c + 1; else v = c; }
      if (x < arr[result[u]]) { p[i] = u > 0 ? result[u - 1] : -1; result[u] = i; }
    }
    u = result.length; v = result[u - 1];
    while (u-- > 0) { result[u] = v; v = p[v]; }
    return result;
  }
  function op(kind, vnode, parent, anchor) { return { op: kind, vnode: vnode, parent: parent, anchor: anchor, set: null, del: null }; }
  function diffChildren(o, n, patches) {
    var oc = o.children, nc = n.children;
    var i = 0, e1 = oc.length - 1, e2 = nc.length - 1, j, anchor;
    while (i <= e1 && i <= e2 && sameVnode(oc[i], nc[i])) { diff(oc[i], nc[i], patches); i++; }
    while (i <= e1 && i <= e2 && sameVnode(oc[e1], nc[e2])) { diff(oc[e1], nc[e2], patches); e1--; e2--; }
    if (i > e1) {
      anchor = e2 + 1 < nc.length ? nc[e2 + 1] : null;
      for (j = e2; j >= i; j--) { patches.push(op(CREATE, nc[j], n, anchor)); anchor = nc[j]; }
    } else if (i > e2) {
      for (j = i; j <= e1; j++) patches.push(op(REMOVE, oc[j], o, null));
    } else {
      var keyToNew = new Map(), total = e2 - i + 1;
      for (j = i; j <= e2; j++) if (nc[j].key != null) keyToNew.set(nc[j].key, j);
      var newToOld = new Array(total).fill(-1), moved = false, maxNew = 0;
      for (j = i; j <= e1; j++) {
        var prev = oc[j], ni;
        if (prev.key != null) ni = keyToNew.get(prev.key);
        else for (var q = i; q <= e2; q++) if (nc[q].key == null && newToOld[q - i] === -1 && sameVnode(prev, nc[q])) { ni = q; break; }
        if (ni === undefined || !sameVnode(prev, nc[ni])) { patches.push(op(REMOVE, prev, o, null)); ni = undefined; continue; }
        newToOld[ni - i] = j;
        if (ni >= maxNew) maxNew = ni; else moved = true;
        diff(prev, nc[ni], patches);
        ni = undefined;
      }
      var seq = moved ? lis(newToOld) : NO_CHILDREN, s = seq.length - 1;
      for (j = total - 1; j >= 0; j--) {
        var at = i + j, vn = nc[at];
        anchor = at + 1 < nc.length ? nc[at + 1] : null;
        if (newToOld[j] === -1) patches.push(op(CREATE, vn, n, anchor));
        else if (moved) { if (s < 0 || j !== seq[s]) patches.push(op(MOVE, vn, n, anchor)); else s--; }
      }
    }
  }
  function applyPatches(patches) {
    for (var i = 0; i < patches.length; i++) {
      var p = patches[i];
      switch (p.op) {
        case CREATE: p.parent.dom.insertBefore(createDom(p.vnode), p.anchor ? p.anchor.dom : null); break;
        case MOVE: p.parent.dom.insertBefore(p.vnode.dom, p.anchor ? p.anchor.dom : null); break;
        case REMOVE: p.vnode.dom.parent.removeChild(p.vnode.dom); break;
        case TEXT: p.vnode.dom.text = p.vnode.text; break;
        case PROPS:
          if (p.del) for (var d = 0; d < p.del.length; d++) p.vnode.dom.removeAttribute(p.del[d] === 'className' ? 'class' : p.del[d]);
          for (var name in p.set) setProp(p.vnode.dom, name, p.set[name]);
          break;
      }
    }
  }

  // ---- the app: store + components
  var WORDS = ['alpha', 'bravo', 'charlie', 'delta', 'echo', 'foxtrot', 'golf', 'hotel', 'india', 'juliet', 'kilo', 'lima', 'mike', 'november'];
  function initialState(count) {
    var rng = makeRng(777), rows = [];
    for (var i = 0; i < count; i++) {
      rows.push({ id: i + 1, label: WORDS[Math.floor(rng() * WORDS.length)] + ' ' + WORDS[Math.floor(rng() * WORDS.length)] + ' ' + (i * 7 % 100),
        done: rng() < 0.3, score: Math.floor(rng() * 1000), tag: WORDS[i % 5] });
    }
    return { rows: rows, nextId: count + 1, filter: 'all', query: '', sortBy: 'id', desc: false, flash: 0 };
  }
  function reducer(state, a) {
    switch (a.type) {
      case 'toggle': return { ...state, rows: state.rows.map(r => r.id === a.id ? { ...r, done: !r.done } : r) };
      case 'remove': return { ...state, rows: state.rows.filter(r => r.id !== a.id) };
      case 'rename': return { ...state, rows: state.rows.map(r => r.id === a.id ? { ...r, label: a.label } : r) };
      case 'add': {
        var added = [];
        for (var i = 0; i < a.count; i++) added.push({ id: state.nextId + i, label: 'new item ' + (state.nextId + i), done: false, score: (state.nextId + i) * 13 % 1000, tag: 'new' });
        return { ...state, rows: state.rows.concat(added), nextId: state.nextId + a.count };
      }
      case 'bump': return { ...state, rows: state.rows.map((r, i) => i % a.every === 0 ? { ...r, score: r.score + 1 } : r), flash: state.flash + 1 };
      case 'filter': return { ...state, filter: a.filter };
      case 'query': return { ...state, query: a.query };
      case 'sort': return { ...state, sortBy: a.by, desc: state.sortBy === a.by ? !state.desc : false };
      case 'reverse': return { ...state, rows: state.rows.slice().reverse() };
      case 'shuffle': {
        var rng = makeRng(a.seed), rows = state.rows.slice();
        for (var k = rows.length - 1; k > 0; k--) { var j = Math.floor(rng() * (k + 1)); var t = rows[k]; rows[k] = rows[j]; rows[j] = t; }
        return { ...state, rows: rows, sortBy: 'none' };
      }
      case 'clearDone': return { ...state, rows: state.rows.filter(r => !r.done) };
      default: return state;
    }
  }
  function visibleRows(state) {
    var rows = state.rows.filter(r => (state.filter === 'all' || (state.filter === 'done') === r.done) && (state.query === '' || r.label.indexOf(state.query) >= 0));
    if (state.sortBy !== 'none') {
      var dir = state.desc ? -1 : 1, by = state.sortBy;
      rows = rows.slice().sort((a, b) => (a[by] < b[by] ? -1 : a[by] > b[by] ? 1 : a.id - b.id) * dir);
    }
    return rows;
  }

  function Button({ onClick, active, children, ...rest }) {
    return h('button', { className: 'btn' + (active ? ' active' : ''), onClick, ...rest }, children);
  }
  function Row({ row, dispatch }) {
    return h('tr', { className: row.done ? 'row done' : 'row', 'data-id': row.id },
      h('td', null, h('input', { type: 'checkbox', checked: row.done, onClick: () => dispatch({ type: 'toggle', id: row.id }) })),
      h('td', { className: 'label', style: { fontWeight: row.done ? 'normal' : 'bold', color: row.score > 800 ? '#c00' : '#333' } },
        h('input', { value: row.label, onInput: e => dispatch({ type: 'rename', id: row.id, label: e.value }), onKeydown: e => e.stopPropagation() })),
      h('td', { className: 'score' }, row.score),
      h('td', null, h('span', { className: 'tag' }, row.tag)),
      h('td', null, h(Button, { className: 'remove', onClick: e => { e.stopPropagation(); dispatch({ type: 'remove', id: row.id }); } }, 'x')));
  }
  function Table({ rows, dispatch, state }) {
    var head = ['id', 'label', 'score'].map(col =>
      h('th', { key: col, onClick: () => dispatch({ type: 'sort', by: col }) }, col + (state.sortBy === col ? (state.desc ? ' ▼' : ' ▲') : '')));
    return h('table', { className: 'grid' },
      h('thead', null, h('tr', null, h('th', null, ''), ...head, h('th', null, 'tag'), h('th', null, ''))),
      h('tbody', null, rows.map(r => h(Row, { key: r.id, row: r, dispatch }))));
  }
  function App({ state, dispatch }) {
    var rows = visibleRows(state), doneCount = state.rows.filter(r => r.done).length;
    return h('div', { className: 'app', id: 'app' },
      h('header', null, h('h1', null, 'Tasks'), h('span', { className: 'count' }, `${doneCount}/${state.rows.length} done, showing ${rows.length}`)),
      h('div', { className: 'toolbar' },
        ['all', 'open', 'done'].map(f => h(Button, { key: f, active: state.filter === f, onClick: () => dispatch({ type: 'filter', filter: f }), id: 'f-' + f }, f)),
        h(Button, { id: 'add', onClick: () => dispatch({ type: 'add', count: 5 }) }, 'add 5'),
        h(Button, { id: 'reverse', onClick: () => dispatch({ type: 'reverse' }) }, 'reverse'),
        h(Button, { id: 'shuffle', onClick: () => dispatch({ type: 'shuffle', seed: state.flash + 1 }) }, 'shuffle'),
        h(Button, { id: 'bump', onClick: () => dispatch({ type: 'bump', every: 3 }) }, 'bump'),
        h(Button, { id: 'clear', onClick: () => dispatch({ type: 'clearDone' }) }, 'clear done'),
        h('input', { id: 'search', value: state.query, onInput: e => dispatch({ type: 'query', query: e.value }) })),
      h(Table, { rows: rows, dispatch: dispatch, state: state }),
      h('footer', null, state.rows.length > 500 ? h('p', null, 'large list') : null, h('p', null, 'flashes: ', state.flash)));
  }

  function mount(root, initial, stats) {
    var state = initial, dirty = false, tree = null;
    function dispatch(action) { state = reducer(state, action); dirty = true; }
    function render() {
      var next = expand(h(App, { state: state, dispatch: dispatch }));
      var patches = [];
      if (tree === null) { root.appendChild(createDom(next)); stats[CREATE] += 1; }
      else {
        diff(tree, next, patches);
        for (var i = 0; i < patches.length; i++) stats[patches[i].op]++;
        applyPatches(patches);
      }
      tree = next;
      stats[5]++;
    }
    function onRootEvent(evt) {
      var name = 'on' + evt.type.charAt(0).toUpperCase() + evt.type.slice(1);
      var synth = { type: evt.type, target: evt.target, value: evt.value, currentTarget: null, stopped: false,
        stopPropagation: function () { this.stopped = true; } };
      for (var n = evt.target; n && n !== root && !synth.stopped; n = n.parent) {
        var fn = n.props && n.props[name];
        if (fn) { synth.currentTarget = n; fn(synth); }
      }
      if (dirty) { dirty = false; render(); }
    }
    ['click', 'input', 'keydown'].forEach(function (type) { root.addEventListener(type, onRootEvent); });
    dirty = false; render();
    return { root: root, getState: function () { return state; } };
  }

  // ---- the scripted session
  function click(root, sel) { var t = root.querySelector(sel); dispatchEvent(t, { type: 'click', bubbles: true }); return t; }
  function type(root, sel, value) { dispatchEvent(root.querySelector(sel), { type: 'input', bubbles: true, value: value }); }

  return {
    setup: function () {},
    run: function () {
      var stats = [0, 0, 0, 0, 0, 0];
      var root = new FNode('#root'), rootCaptured = 0;
      root.addEventListener('click', function () { rootCaptured++; }, { capture: true });
      var app = mount(root, initialState(160), stats), i;
      for (i = 0; i < 12; i++) click(root, '.row[data-id=' + (5 + i * 7) + '] input');         // toggle
      click(root, '#add');
      var ths = root.querySelectorAll('th');
      dispatchEvent(ths[2], { type: 'click', bubbles: true });   // sort by label
      dispatchEvent(ths[3], { type: 'click', bubbles: true });   // sort by score
      dispatchEvent(ths[3], { type: 'click', bubbles: true });   // and back, descending
      click(root, '#reverse');
      click(root, '#shuffle');
      click(root, '#bump');
      type(root, '#search', 'al');                        // filter rows
      type(root, '#search', 'alpha 1');
      type(root, '#search', '');
      click(root, '#f-done');
      click(root, '#f-all');
      for (i = 0; i < 6; i++) click(root, '.row .remove');       // remove first rows, stopPropagation on the button
      type(root, '.row[data-id=20] .label input', 'renamed item ' + i);
      dispatchEvent(root.querySelector('.label input'), { type: 'keydown', bubbles: true });
      click(root, '#clear');
      click(root, '#shuffle');
      click(root, '#bump');
      var html = serialize(root);
      return { stats: stats, nodes: root.countNodes(), html: html, rows: app.getState().rows.length, captured: rootCaptured };
    },
    check: function (r) {
      return r.stats.join(',') + ':' + r.nodes + ':' + r.rows + ':' + r.captured + ':' + r.html.length + ':' + hashString(2166136261, r.html).toString(16);
    }
  };
})();
