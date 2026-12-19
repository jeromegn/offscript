// Regression tests for Tier-1 watched negative-absence property-read ICs
// (monomorphic & polymorphic shape-filter), polymorphic `in` / `typeof o.p === 'function'`,
// $PropertyShape-cached `for..in`, per-slot enumerated key hints, and compact props cloning.

function eq(actual, expected, label) {
  if (!Object.is(actual, expected)) {
    throw new Error(label + ': expected ' + String(expected) + ', got ' + String(actual));
  }
}

// 1. Monomorphic absent reads (options.vnode & 8-hook getOptions) before & after
// Object.prototype mutation and getter installation.
{
  const options = { __e: function () {} };
  function readVNode(o) { return o.vnode; }
  function getOptions(r) {
    return {
      beforeDiff: r.__b,
      afterDiff: r.diffed,
      renderHook: r.__r,
      unmountHook: r.unmount,
      rootHook: r.__,
      commitHook: r.__c,
      catchError: r.__e,
      errorBoundaries: r.errorBoundaries,
    };
  }
  for (let i = 0; i < 64; i++) {
    eq(readVNode(options), undefined, 'mono absent before ' + i);
    const opts = getOptions(options);
    eq(opts.beforeDiff, undefined, 'opts.beforeDiff before');
    eq(opts.afterDiff, undefined, 'opts.afterDiff before');
    eq(opts.errorBoundaries, undefined, 'opts.errorBoundaries before');
    eq(opts.catchError, options.__e, 'opts.catchError before');
  }
  try {
    Object.prototype.vnode = 'proto-vnode';
    Object.prototype.diffed = 123;
    eq(readVNode(options), 'proto-vnode', 'mono after Object.prototype.vnode');
    eq(getOptions(options).afterDiff, 123, 'getOptions after Object.prototype.diffed');
    Object.defineProperty(Object.prototype, 'vnode', {
      get() { return this.__e ? 'getter-hit' : 'no'; },
      configurable: true,
    });
    eq(readVNode(options), 'getter-hit', 'mono after Object.prototype getter');
  } finally {
    delete Object.prototype.vnode;
    delete Object.prototype.diffed;
  }
  for (let i = 0; i < 16; i++) {
    eq(readVNode(options), undefined, 'mono absent restored ' + i);
    eq(getOptions(options).afterDiff, undefined, 'diffed restored ' + i);
  }
}

// 2. 2-hop prototype chain negative absence & invalidation (mutation + setPrototypeOf).
{
  const grand = { g: 1 };
  const mid = Object.create(grand);
  mid.m = 2;
  const leaf = Object.create(mid);
  leaf.a = 3;
  const leaf2 = Object.create(mid);
  leaf2.b = 4;
  function readDeep(o) { return o.missingTwoHop; }
  for (let i = 0; i < 32; i++) {
    eq(readDeep(leaf), undefined, '2-hop leaf absent ' + i);
    eq(readDeep(leaf2), undefined, '2-hop leaf2 poly absent ' + i);
  }
  grand.missingTwoHop = 'from-grand';
  eq(readDeep(leaf), 'from-grand', '2-hop invalidated by grand mutation');
  eq(readDeep(leaf2), 'from-grand', '2-hop poly invalidated by grand mutation');
  delete grand.missingTwoHop;
  for (let i = 0; i < 16; i++) {
    eq(readDeep(leaf), undefined, '2-hop restored ' + i);
  }
  const other = Object.create({ missingTwoHop: 'other-chain' });
  other.a = 3;
  eq(readDeep(other), 'other-chain', 'same own keys with a different prototype');
  eq(readDeep(leaf), undefined, 'original chain remains absent');
  const altGrand = { missingTwoHop: 'from-alt' };
  Object.setPrototypeOf(mid, altGrand);
  eq(readDeep(leaf), 'from-alt', '2-hop invalidated by setPrototypeOf');
  eq(readDeep(leaf2), 'from-alt', '2-hop poly invalidated by setPrototypeOf');
}

// 3. Polymorphic absent reads where 4th shape HAS the property (data & getter),
// plus polymorphic `typeof x.peek === 'function'` and `'class' in props`.
{
  const s1 = { className: 'a' };
  const s2 = { className: 'b', id: 'x' };
  const s3 = { href: '/', title: 'home' };
  const s4 = { className: 'c', dangerouslySetInnerHTML: { __html: '<b>ok</b>' } };
  const s5 = { rel: 'next' };
  const s6 = {};
  Object.defineProperty(s6, 'dangerouslySetInnerHTML', {
    get() { return { __html: 'getter' }; },
    enumerable: true,
    configurable: true,
  });

  function readDangerous(p) { return p.dangerouslySetInnerHTML; }
  function isSignalLike(v) { return typeof v.peek === 'function'; }
  function hasClass(p) { return 'class' in p; }

  const sig = { peek() { return 7; } };
  const notSig = { peek: 42 };
  const withClass = { className: 'x', class: 'y' };

  for (let i = 0; i < 32; i++) {
    eq(readDangerous(s1), undefined, 'poly absent s1');
    eq(readDangerous(s2), undefined, 'poly absent s2');
    eq(readDangerous(s3), undefined, 'poly absent s3');
    eq(readDangerous(s4).__html, '<b>ok</b>', 'poly present 4th shape');
    eq(readDangerous(s5), undefined, 'poly absent s5');
    eq(readDangerous(s6).__html, 'getter', 'poly getter 6th shape');

    eq(isSignalLike(s1), false, 'typeof peek s1');
    eq(isSignalLike(s2), false, 'typeof peek s2');
    eq(isSignalLike(s3), false, 'typeof peek s3');
    eq(isSignalLike(sig), true, 'typeof peek signal');
    eq(isSignalLike(notSig), false, 'typeof peek non-fn');
    eq(isSignalLike([1, 2]), false, 'typeof peek array');

    eq(hasClass(s1), false, 'in s1');
    eq(hasClass(s2), false, 'in s2');
    eq(hasClass(s3), false, 'in s3');
    eq(hasClass(withClass), true, 'in withClass');
    eq(hasClass(s5), false, 'in s5');
  }
  try {
    Object.prototype.peek = function () {};
    Object.prototype.class = 'proto-class';
    eq(isSignalLike(s1), true, 'typeof peek after Object.prototype.peek');
    eq(isSignalLike(s2), true, 'typeof peek poly after Object.prototype.peek');
    eq(hasClass(s1), true, 'in after Object.prototype.class');
    eq(hasClass(s2), true, 'in poly after Object.prototype.class');
  } finally {
    delete Object.prototype.peek;
    delete Object.prototype.class;
  }
  eq(isSignalLike(s1), false, 'typeof peek restored');
  eq(hasClass(s1), false, 'in restored');
}

// 4. Polymorphic `for..in` with shared keys at DIFFERENT slots (`children` at
// slots 0, 1, 2), null/undefined targets, and compact props cloning past 4 slots.
{
  function cloneProps(u) {
    var i, r, o, e = {};
    for (o in u) {
      if ('key' == o) i = u[o];
      else if ('ref' == o) r = u[o];
      else e[o] = u[o];
    }
    return { props: e, key: i, ref: r };
  }
  function renderAttrs(q) {
    var out = '';
    for (var k in q) {
      out += k + '=' + q[k] + ';';
    }
    return out;
  }

  const nullRes = cloneProps(null);
  eq(Object.keys(nullRes.props).length, 0, 'for..in null');
  const undefRes = cloneProps(undefined);
  eq(Object.keys(undefRes.props).length, 0, 'for..in undefined');

  const p0 = { children: 'only' };
  const p1 = { className: 'card', children: 'one' };
  const p2 = { className: 'card', 'data-sku': 'SKU-1', children: 'two' };
  const pWide = { key: 'k1', ref: 'r1', a: 1, b: 2, c: 3, d: 4, e: 5, f: 6 };
  const pOrdered = { b: 1, 10: 10, a: 2, 2: 2, [Symbol('skip')]: 3 };

  for (let i = 0; i < 32; i++) {
    eq(renderAttrs(p0), 'children=only;', 'slot0 children');
    eq(renderAttrs(p1), 'className=card;children=one;', 'slot1 children');
    eq(renderAttrs(p2), 'className=card;data-sku=SKU-1;children=two;', 'slot2 children');

    const c2 = cloneProps(p2);
    eq(c2.props.className, 'card', 'clone p2 className');
    eq(c2.props['data-sku'], 'SKU-1', 'clone p2 data-sku');
    eq(c2.props.children, 'two', 'clone p2 children');

    const cw = cloneProps(pWide);
    eq(cw.key, 'k1', 'clone wide key');
    eq(cw.ref, 'r1', 'clone wide ref');
    eq(cw.props.a, 1, 'clone wide a');
    eq(cw.props.e, 5, 'clone wide e (past 4 slots)');
    eq(cw.props.f, 6, 'clone wide f (past 4 slots)');
    eq('key' in cw.props, false, 'clone wide skips key');
    eq(renderAttrs(pOrdered), '2=2;10=10;b=1;a=2;', 'for..in key order');
  }
}

// 5. `for..in` edge cases: deleted keys mid-loop, added keys mid-loop,
// non-enumerable keys, and prototype enumerable keys added after warmup.
{
  const obj = { a: 1, b: 2, c: 3 };
  Object.defineProperty(obj, 'hidden', { value: 99, enumerable: false, configurable: true });
  const visited = [];
  for (const k in obj) {
    visited.push(k);
    if (k === 'a') {
      delete obj.b;
      obj.d = 4;
    }
  }
  eq(visited.join(','), 'a,c', 'for..in skips deleted and non-enumerable keys');

  // Warm cached shape.names, then add enumerable property to Object.prototype.
  const warm = { p: 10, q: 20 };
  const before = [];
  for (const k in warm) before.push(k);
  eq(before.join(','), 'p,q', 'for..in before Object.prototype enumerable add');
  try {
    Object.prototype.extraEnum = 77;
    const after = [];
    for (const k in warm) after.push(k);
    eq(after.join(','), 'p,q,extraEnum', 'for..in sees new Object.prototype enumerable key');
  } finally {
    delete Object.prototype.extraEnum;
  }
  const restored = [];
  for (const k in warm) restored.push(k);
  eq(restored.join(','), 'p,q', 'for..in after deleting Object.prototype enumerable key');
}

// 6. Computed StaticString read & write (`e[c] = G`, `e[c]`, non-writable rejection).
{
  const C = '__c';
  const K = '__k';
  const S = '__s';
  function attach(vnode, comp, kids) {
    vnode[C] = comp;
    vnode[K] = kids;
    vnode[S] = true;
    return vnode[C] === comp && vnode[K] === kids && vnode[S] === true;
  }
  for (let i = 0; i < 32; i++) {
    const v = { type: 'div', __c: null, __k: null };
    eq(attach(v, i, [i]), true, 'computed StaticString attach ' + i);
  }
  const ro = {};
  Object.defineProperty(ro, '__c', { value: 'fixed', writable: false, enumerable: true, configurable: false });
  ro[C] = 'changed';
  eq(ro[C], 'fixed', 'non-writable computed StaticString write ignored in sloppy mode');

  const setter = { set __c(value) { this.saved = value; } };
  const derived = { saved: 0 };
  Object.setPrototypeOf(derived, setter);
  attach(derived, 15, []);
  eq(derived.saved, 15, 'computed store calls the inherited setter with the receiver');
  eq(Object.hasOwn(derived, C), false, 'computed store does not shadow the setter');
}

console.log('ok');
