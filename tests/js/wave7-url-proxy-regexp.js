// Regression tests for Wave 7 Track C:
// 1. Zero-waste WHATWG URL & URLSearchParams (branded URL base, template cache,
//    single-pass relative resolution, zero-concat getters, fast getter dispatch,
//    i31ref iterator state, scalar forEach, fast ASCII query split).
// 2. Passthrough Proxy named & computed property reads (compact + dictionary).
// 3. Non-global String.prototype.match / RegExp fast paths.

// ---- 1. WHATWG URL & URLSearchParams ----
{
  const dummyBase = new URL('http://n');
  const u1 = new URL('/api/hello?name=Robin&lang=en#top', dummyBase);
  console.log(
    'url1:',
    u1.href,
    u1.origin,
    u1.protocol,
    u1.username,
    u1.password,
    u1.host,
    u1.hostname,
    u1.port,
    u1.pathname,
    u1.search,
    u1.hash,
  );
  console.log('url1.params:', u1.searchParams.get('name'), u1.searchParams.get('lang'), u1.searchParams.get('missing'));

  // Repeat static base URL to exercise 4-slot template cache + independence on mutation
  const b1 = new URL('http://n');
  const b2 = new URL('http://n');
  const b3 = new URL('https://example.com:8443/base/dir/');
  const b4 = new URL('https://example.com:8443/base/dir/');
  b1.pathname = '/mutated';
  console.log('cache-indep:', b1.href, b2.href, b3.href === b4.href);

  // Mutated branded URL base
  const mutBase = new URL('http://n');
  const rBefore = new URL('/x?a=1', mutBase);
  mutBase.href = 'https://other.example:9090/dir/';
  const rAfter = new URL('/x?a=1', mutBase);
  const rQuery = new URL('?q=2#frag', mutBase);
  const rRel = new URL('sub/page?k=v', mutBase);
  console.log('mutBase:', rBefore.href, rAfter.href, rQuery.href, rRel.href);

  // Custom own toString on URL base must bypass branded-base fast path
  const customOwn = new URL('http://n');
  customOwn.toString = () => 'https://override.example/dir/';
  console.log('customOwn:', new URL('page', customOwn).href);

  // Custom Symbol.toPrimitive on URL base must bypass branded-base fast path
  const customPrim = new URL('http://n');
  customPrim[Symbol.toPrimitive] = () => 'https://prim.example/base/';
  console.log('customPrim:', new URL('item', customPrim).href);

  // Subclassed URL base must bypass branded-base fast path if prototype differs
  class SubURL extends URL {
    toString() {
      return 'https://sub.example/root/';
    }
  }
  const subBase = new SubURL('http://n');
  console.log('subBase:', new URL('leaf', subBase).href);

  // URL with auth, port, IPv4, IPv6, empty search/hash, rope inputs
  const auth = new URL('http://user:pass@127.0.0.1:8080/a/b?k=1#sec');
  console.log(
    'auth:',
    auth.origin,
    auth.protocol,
    auth.username,
    auth.password,
    auth.host,
    auth.hostname,
    auth.port,
    auth.pathname,
    auth.search,
    auth.hash,
  );
  const relFromAuth = new URL('/next?z=9', auth);
  console.log('relFromAuth:', relFromAuth.href, relFromAuth.origin, relFromAuth.host, relFromAuth.username);

  const ipv6 = new URL('https://[::1]:4443/v6?x=1');
  console.log('ipv6:', ipv6.origin, ipv6.host, ipv6.hostname, ipv6.port);

  const emptyQH = new URL('http://example.com/p?#');
  console.log('emptyQH:', JSON.stringify(emptyQH.search), JSON.stringify(emptyQH.hash));

  // Rope URL input
  const prefix = '/api/';
  const suffix = 'users?name=Robin&role=admin#details';
  const ropeUrl = new URL(prefix + suffix, dummyBase);
  console.log('rope:', ropeUrl.href, ropeUrl.pathname, ropeUrl.search, ropeUrl.hash);

  // Dot segments must still normalize via general parser
  console.log('dotseg:', new URL('/a/b/../c/./d?x=1', dummyBase).href);
  console.log('schemeRel:', new URL('//cdn.example/js/app.js', dummyBase).href);

  // URL.canParse / URL.parse with branded URL base
  console.log('canParse:', URL.canParse('/ok?x=1', dummyBase), URL.parse('/ok?x=1', dummyBase).href);

  // URL.prototype.toString mutation must invalidate branded-base fast path
  const origToString = URL.prototype.toString;
  try {
    URL.prototype.toString = function () {
      return 'https://proto-override.example/p/';
    };
    console.log('protoOverride:', new URL('q', new URL('http://n')).href);
  } finally {
    URL.prototype.toString = origToString;
  }
  console.log('protoRestored:', new URL('/restored', dummyBase).href);

  // URLSearchParams iteration, forEach, decoding, live append/delete
  const spUrl = new URL('/?a=1&b=hello+world&c=foo%20bar&empty&a=2', dummyBase);
  const sp = spUrl.searchParams;
  const entries = [];
  for (const [k, v] of sp) entries.push(`${k}=${v}`);
  const keys = [...sp.keys()];
  const vals = [...sp.values()];
  const fe = [];
  const ctx = { tag: 'ctx' };
  sp.forEach(function (v, k, self) {
    fe.push(`${this.tag}:${k}:${v}:${self === sp}`);
  }, ctx);
  console.log('sp-entries:', entries.join(','));
  console.log('sp-keys:', keys.join(','));
  console.log('sp-vals:', vals.join(','));
  console.log('sp-forEach:', fe.join('|'));

  // Live iterator append/delete
  const live = new URLSearchParams('x=1&y=2');
  const it = live.entries();
  const step1 = it.next();
  live.append('z', '3');
  const step2 = it.next();
  const step3 = it.next();
  const step4 = it.next();
  live.append('w', '4');
  const step5 = it.next();
  console.log('live:', [step1, step2, step3, step4, step5].map((s) => `${s.done}:${s.value ? s.value.join('=') : ''}`).join('|'));

  // Incompatible receiver on extracted URL getter must throw TypeError
  const pathnameGet = Object.getOwnPropertyDescriptor(URL.prototype, 'pathname').get;
  let threw = false;
  try {
    pathnameGet.call({});
  } catch (e) {
    threw = e instanceof TypeError;
  }
  console.log('url-getter-typeerror:', threw);
}

// ---- 2. Passthrough Proxy Fast Paths ----
{
  // Compact plain object target
  const proto = {
    inherited: 'from-proto',
    get receiverCheck() {
      return this === compactProxy ? 'proxy' : 'other';
    },
  };
  const compactTarget = Object.create(proto);
  compactTarget.NODE_ENV = 'production';
  compactTarget.PORT = '3000';
  const compactProxy = new Proxy(compactTarget, {});

  const dynPresent = 'NODE_' + 'ENV';
  const dynAbsent = 'NEXT_' + 'RUNTIME';
  const dynNonInterned = 'UNSEEN_KEY_' + (12345).toString();
  console.log(
    'proxy-compact:',
    compactProxy.NODE_ENV,
    compactProxy.NEXT_RUNTIME,
    compactProxy[dynPresent],
    compactProxy[dynAbsent],
    compactProxy[dynNonInterned],
    compactProxy.inherited,
    compactProxy.receiverCheck,
    compactProxy['receiverCheck'],
  );

  // Dictionary-mode plain object target (> 40 keys, like process.env)
  const dictTarget = {};
  for (let i = 0; i < 60; i++) {
    dictTarget['ENV_VAR_' + i] = 'val_' + i;
  }
  dictTarget.NODE_ENV = 'prod-dict';
  const dictProxy = new Proxy(dictTarget, {});
  console.log(
    'proxy-dict:',
    dictProxy.NODE_ENV,
    dictProxy.ENV_VAR_42,
    dictProxy.NEXT_RUNTIME,
    dictProxy['ENV_VAR_' + 59],
    dictProxy['MISSING_' + 99],
    typeof dictProxy.toString,
    Object.getPrototypeOf(dictProxy) === Object.prototype,
  );
  // Inherited getter on Object.prototype (__proto__) must still see proxy
  console.log('proxy-proto:', dictProxy['__proto__'] === Object.prototype);
}

// ---- 3. Non-Global String.prototype.match / RegExp Fast Paths ----
{
  const parsePathRe = /^([^#?]*)(\?[^#]*)?(#.*)?$/;
  const samples = [
    '/',
    '/api/hello?name=Robin',
    '/api/hello?name=Robin#section',
    '/just/path#hash',
    '/dynamic/' + 'segment?x=1&y=2',
    '/bad#line\nbreak',
  ];
  for (const s of samples) {
    const m = s.match(parsePathRe);
    if (!m) {
      console.log('match:null', JSON.stringify(s));
    } else {
      console.log('match:', m[0], '|', m[1], '|', m[2], '|', m[3], '|idx=', m.index, '|in=', m.input === s);
    }
  }

  // Repeated & alternating strings (exercises fs_rx_recent hit + StaticString + length-mixed slot)
  const a = '/api/json?name=Robin';
  const b = '/';
  for (let i = 0; i < 10; i++) {
    const ma = a.match(parsePathRe);
    const mb = b.match(parsePathRe);
    if (i === 9) console.log('alt:', ma[1], ma[2], ma.index, mb[1], mb[2], mb.index);
  }

  // Global & sticky lastIndex semantics
  const gRe = /[a-z]+/g;
  gRe.lastIndex = 5;
  console.log('global:', 'abc 123 def'.match(gRe).join(','), 'lastIndex=', gRe.lastIndex);

  const yRe = /[a-z]+/y;
  yRe.lastIndex = 4;
  const ym = '123 abc'.match(yRe);
  console.log('sticky:', ym ? ym[0] : null, 'lastIndex=', yRe.lastIndex);

  // Non-global preserves lastIndex (does not reset or advance)
  const ngRe = /foo/;
  ngRe.lastIndex = 7;
  const ngm = 'xxfooyy'.match(ngRe);
  console.log('nonglobal-li:', ngm[0], ngm.index, 'lastIndex=', ngRe.lastIndex);

  // Non-number lastIndex with observable valueOf on non-global regex
  const obsRe = /abc/;
  let calls = 0;
  obsRe.lastIndex = {
    valueOf() {
      calls++;
      return 0;
    },
  };
  const om = 'zzzabc'.match(obsRe);
  console.log('obs-li:', om[0], 'calls=', calls);

  // Named groups & hasIndices (/d)
  const namedRe = /^(?<path>[^?]+)(?:\?(?<query>.*))?$/d;
  const nm = '/hello?world'.match(namedRe);
  console.log('named-d:', nm.groups.path, nm.groups.query, JSON.stringify(nm.indices));

  // Monkey-patched RegExp.prototype[Symbol.match] and exec
  const origMatch = RegExp.prototype[Symbol.match];
  const origExec = RegExp.prototype.exec;
  try {
    RegExp.prototype[Symbol.match] = function (s) {
      return ['patched-match:' + s];
    };
    console.log('patched-sym:', 'hi'.match(/hi/)[0]);
  } finally {
    RegExp.prototype[Symbol.match] = origMatch;
  }
  try {
    RegExp.prototype.exec = function (s) {
      return ['patched-exec:' + s];
    };
    console.log('patched-exec:', 'hi'.match(/hi/)[0]);
  } finally {
    RegExp.prototype.exec = origExec;
  }
  console.log('restored-match:', '/ok?1'.match(parsePathRe)[1]);
}
