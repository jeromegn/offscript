'use strict';

// Wave 10 Track C regression suite:
// 1. Pure-Wasm deterministic URL/query capture executor (`fs_rx_parse_cap` / `fs_rx_cap_exec`)
//    and zero-waste match array construction (`fs_rx_fast_match_array`):
//    - ufo / Nitro / Express / Next URL & query splitters across unique cache-cold URLs
//    - zero-length captures reusing `""`, full-string match[0] reusing input String
//    - pre-armed `$key_filter` own-data IC on `.index`, `.input`, `.groups` + mutations
//    - Unicode (Latin-1, BMP, astral surrogates, U+2028/U+2029 line terminators vs `/s`),
//      `/i`, `/g`, `/y`, `/d` (`hasIndices`), `String.prototype.match`, `String.prototype.replace`,
//      and general `engine-regex` fallback for overlapping / backtracking / named-group patterns.
// 2. Pre-atomized HTTP header & method interning (`fs_node_open_headers`), 1..8 header
//    template-cached `IncomingMessage.prototype.headers` (`fs_node_open_headers_obj`),
//    `OutgoingMessage.prototype.setHeader` fast literal/pair cache, headerless `Date` response
//    head caching (`fs_node_end_store_date` / `fs_node_end_finish_head`), and lock-free
//    worker-local keep-alive turns (`PendingTable`, `CachedReplyHead`, `META_POOL`, `REPLY_SLAB`):
//    - standard + custom headers, duplicate headers (`set-cookie` array, `cookie` `; `,
//      `x-dup` `, `, single-value header duplicate dropping, `joinDuplicateHeaders: true`),
//    - `req.rawHeaders` exact case & order + mutating `req.rawHeaders` before `req.headers`,
//    - `POST` streaming multi-chunk bodies, `HEAD`, `204`, `304`, and `ufo` regex routing
//      across unique keep-alive URLs.

function assert(cond, msg) {
  if (!cond) throw new Error('FAIL: ' + msg);
}

function assertEq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(
      'FAIL: ' + label + '\n  actual:   ' + JSON.stringify(actual) +
      '\n  expected: ' + JSON.stringify(expected),
    );
  }
}

function assertJsonEq(actual, expected, label) {
  const a = JSON.stringify(actual);
  const b = JSON.stringify(expected);
  if (a !== b) {
    throw new Error('FAIL: ' + label + '\n  actual:   ' + a + '\n  expected: ' + b);
  }
}

function testPureWasmRegExpCaptures() {
  // 1. ufo parseURL splitter: /^([^#?]*)(\?[^#]*)?(#.*)?$/
  const ufoUrlRx = /^([^#?]*)(\?[^#]*)?(#.*)?$/;
  const kvSplitRx = /^([^=]+)=?(.*)$/;
  const kvOptEqRx = /^([^=]*)(?:=(.*))?$/;
  const apiRouteRx = /^\/api\/([^/?#]+)\/?$/;
  const rfcUrlRx = /^(?:([^:/?#]+):)?(?:\/\/([^/?#]*))?([^?#]*)(?:\?([^#]*))?(?:#(.*))?$/;
  const isoDateRx = /^(\d{4})-(\d{2})-(\d{2})(?:T(\d{2}):(\d{2}):(\d{2}))?$/;

  // Exercise across 200 unique cache-cold URLs (defeating any fixed recent-input cache)
  for (let i = 0; i < 200; i++) {
    const rawUrl = '/api/greet?name=User' + i + '&empty=&flag#sec' + (i % 7);
    const m = ufoUrlRx.exec(rawUrl);
    assert(m !== null, 'ufoUrlRx match ' + i);
    assertEq(m.length, 4, 'ufoUrlRx length');
    assertEq(m[0], rawUrl, 'ufoUrlRx match[0] full reuse');
    assertEq(m[1], '/api/greet', 'ufoUrlRx pathname');
    assertEq(m[2], '?name=User' + i + '&empty=&flag', 'ufoUrlRx search');
    assertEq(m[3], '#sec' + (i % 7), 'ufoUrlRx hash');
    assertEq(m.index, 0, 'ufoUrlRx m.index IC');
    assertEq(m.input, rawUrl, 'ufoUrlRx m.input IC');
    assertEq(m.groups, undefined, 'ufoUrlRx m.groups IC');

    const routeMatch = apiRouteRx.exec(m[1]);
    assert(routeMatch !== null, 'apiRouteRx match');
    assertEq(routeMatch[1], 'greet', 'apiRouteRx param');

    const parts = m[2].slice(1).split('&');
    const p0 = kvSplitRx.exec(parts[0]);
    assertEq(p0[1], 'name', 'kvSplit key 0');
    assertEq(p0[2], 'User' + i, 'kvSplit val 0');

    const p1 = kvSplitRx.exec(parts[1]);
    assertEq(p1[1], 'empty', 'kvSplit key 1');
    assertEq(p1[2], '', 'kvSplit empty capture');

    const p2 = kvSplitRx.exec(parts[2]);
    assertEq(p2[1], 'flag', 'kvSplit key 2');
    assertEq(p2[2], '', 'kvSplit missing = empty capture');

    const o2 = kvOptEqRx.exec(parts[2]);
    assertEq(o2[1], 'flag', 'kvOptEq key 2');
    assertEq(o2[2], undefined, 'kvOptEq optional group undefined');
  }

  // 2. Empty captures, optional groups, and full-string match[0] edge cases
  {
    const mEmpty = ufoUrlRx.exec('');
    assertJsonEq([...mEmpty], ['', '', undefined, undefined], 'ufoUrlRx on empty string');
    assertEq(mEmpty.index, 0, 'empty index');
    assertEq(mEmpty.input, '', 'empty input');

    const mOnlyQuery = ufoUrlRx.exec('?a=1');
    assertJsonEq([...mOnlyQuery], ['?a=1', '', '?a=1', undefined], 'ufoUrlRx query only');

    const mOnlyHash = ufoUrlRx.exec('#top');
    assertJsonEq([...mOnlyHash], ['#top', '', undefined, '#top'], 'ufoUrlRx hash only');

    const mEmptyQueryHash = ufoUrlRx.exec('/path?#');
    assertJsonEq([...mEmptyQueryHash], ['/path?#', '/path', '?', '#'], 'ufoUrlRx empty ? and #');

    const mEqOnly = kvOptEqRx.exec('=val');
    assertJsonEq([...mEqOnly], ['=val', '', 'val'], 'kvOptEq leading =');

    const mKeyEqEmpty = kvOptEqRx.exec('key=');
    assertJsonEq([...mKeyEqEmpty], ['key=', 'key', ''], 'kvOptEq trailing =');

    const mRfc = rfcUrlRx.exec('https://example.com:8080/p/q?x=1#frag');
    assertJsonEq(
      [...mRfc],
      ['https://example.com:8080/p/q?x=1#frag', 'https', 'example.com:8080', '/p/q', 'x=1', 'frag'],
      'RFC 3986 5-group URL parser',
    );

    const mDate1 = isoDateRx.exec('2026-12-29');
    assertJsonEq([...mDate1], ['2026-12-29', '2026', '12', '29', undefined, undefined, undefined], 'ISO date');
    const mDate2 = isoDateRx.exec('2026-12-29T08:45:59');
    assertJsonEq([...mDate2], ['2026-12-29T08:45:59', '2026', '12', '29', '08', '45', '59'], 'ISO datetime');
    assertEq(isoDateRx.exec('2026-12-29T08:45'), null, 'ISO partial optional group rollback fails cleanly');
  }

  // 3. Unicode: Latin-1, BMP, astral emoji, and U+2028/U+2029 line terminators with `.` vs `/s`
  {
    const uniUrl = '/caf\u00e9/\u6771\u4eac?msg=\ud83d\ude80#h\u00e9';
    const mu = ufoUrlRx.exec(uniUrl);
    assertJsonEq(
      [...mu],
      [uniUrl, '/caf\u00e9/\u6771\u4eac', '?msg=\ud83d\ude80', '#h\u00e9'],
      'Unicode URL splitter',
    );

    // Without /s, `.` in `(#.*)?$` MUST NOT match \n, \r, \u2028, or \u2029!
    assertEq(ufoUrlRx.exec('/path#ok\nnext'), null, 'dot rejects LF');
    assertEq(ufoUrlRx.exec('/path#ok\rnext'), null, 'dot rejects CR');
    assertEq(ufoUrlRx.exec('/path#ok\u2028next'), null, 'dot rejects U+2028');
    assertEq(ufoUrlRx.exec('/path#ok\u2029next'), null, 'dot rejects U+2029');
    // Note `[^#?]*` DOES match line terminators per ECMAScript spec!
    const mNegLt = ufoUrlRx.exec('/line1\u2028line2?q=1');
    assertEq(mNegLt[1], '/line1\u2028line2', 'negated char class matches U+2028');
    assertEq(mNegLt[2], '?q=1', 'query after U+2028');

    // With /s (dotAll), `.` DOES match \n and \u2028
    const ufoDotAll = /^([^#?]*)(\?[^#]*)?(#.*)?$/s;
    const mDotAll = ufoDotAll.exec('/path#line1\nline2\u2028line3');
    assertEq(mDotAll[3], '#line1\nline2\u2028line3', 'dotAll matches LF and U+2028');
  }

  // 4. Flags (/i, /g, /y, /d indices), String.prototype.match, String.prototype.replace
  {
    const ciRoute = /^\/api\/([a-z0-9_-]+)\/?$/i;
    const mCi = ciRoute.exec('/API/User_42/');
    assertJsonEq([...mCi], ['/API/User_42/', 'User_42'], 'case-insensitive capture');

    const stickyCap = /^([^=]+)=(.*)$/y;
    stickyCap.lastIndex = 0;
    const ms1 = stickyCap.exec('foo=bar');
    assertJsonEq([...ms1], ['foo=bar', 'foo', 'bar'], 'sticky at lastIndex 0');
    assertEq(stickyCap.lastIndex, 7, 'sticky updates lastIndex');
    assertEq(stickyCap.exec('foo=bar'), null, 'sticky at lastIndex > 0 fails ^ when !multiline');
    assertEq(stickyCap.lastIndex, 0, 'sticky failure resets lastIndex');

    const globalCap = /^([^:]+):(.*)$/g;
    assertJsonEq('host:127.0.0.1'.match(globalCap), ['host:127.0.0.1'], 'String.match /g');

    const nonGlobalMatch = '/api/items?page=3#list'.match(ufoUrlRx);
    assertEq(nonGlobalMatch[1], '/api/items', 'String.match non-global [1]');
    assertEq(nonGlobalMatch[2], '?page=3', 'String.match non-global [2]');
    assertEq(nonGlobalMatch[3], '#list', 'String.match non-global [3]');

    const replaced = 'key=value_123'.replace(kvSplitRx, '[$2:$1]');
    assertEq(replaced, '[value_123:key]', 'String.replace $1/$2');

    const replacedFn = '/api/orders?limit=10#top'.replace(
      ufoUrlRx,
      (full, p, q, h, off, str) => [p, q || '-', h || '-', off, full === str].join('|'),
    );
    assertEq(replacedFn, '/api/orders|?limit=10|#top|0|true', 'String.replace callback');

    // /d (hasIndices) must populate .indices accurately
    const idxRx = /^([^=]+)=?(.*)$/d;
    const md = idxRx.exec('alpha=beta');
    assertJsonEq([...md], ['alpha=beta', 'alpha', 'beta'], '/d captures');
    assertJsonEq(md.indices[0], [0, 10], '/d indices[0]');
    assertJsonEq(md.indices[1], [0, 5], '/d indices[1]');
    assertJsonEq(md.indices[2], [6, 10], '/d indices[2]');
  }

  // 5. Match array descriptor & property mutation semantics + overlapping/named fallback
  {
    const m = kvSplitRx.exec('hello=world');
    const descIndex = Object.getOwnPropertyDescriptor(m, 'index');
    const descInput = Object.getOwnPropertyDescriptor(m, 'input');
    const descGroups = Object.getOwnPropertyDescriptor(m, 'groups');
    assertEq(descIndex.writable && descIndex.enumerable && descIndex.configurable, true, 'index descriptor');
    assertEq(descInput.writable && descInput.enumerable && descInput.configurable, true, 'input descriptor');
    assertEq(descGroups.writable && descGroups.enumerable && descGroups.configurable, true, 'groups descriptor');
    assertJsonEq(Object.keys(m), ['0', '1', '2', 'index', 'input', 'groups'], 'match array own keys order');

    m.index = 99;
    m.groups = { custom: true };
    m.extraProp = 'ok';
    assertEq(m.index, 99, 'mutated m.index');
    assertEq(m.groups.custom, true, 'mutated m.groups');
    assertEq(m.extraProp, 'ok', 'added property on match array');

    // Next exec returns a fresh match array unaffected by mutations
    const m2 = kvSplitRx.exec('hello=world');
    assertEq(m2.index, 0, 'fresh match array index');
    assertEq(m2.groups, undefined, 'fresh match array groups');
    assertEq(m2.extraProp, undefined, 'fresh match array no extraProp');

    // Overlapping backtracking pattern & named capture groups must fall back cleanly to engine-regex
    const backtrackRx = /^(.*)-(.*)$/;
    const mb = backtrackRx.exec('a-b-c');
    assertJsonEq([...mb], ['a-b-c', 'a-b', 'c'], 'backtracking greedy fallback');

    const namedRx = /^(?<path>[^?#]+)(?<query>\?[^#]*)?$/;
    const mn = namedRx.exec('/users?id=7');
    assertEq(mn.groups.path, '/users', 'named capture path');
    assertEq(mn.groups.query, '?id=7', 'named capture query');
  }
}

function testIncomingHeadersUnit(http) {
  const { IncomingMessage } = http;

  // 1. Mixed-case rawHeaders preserved verbatim while headers folds & joins per Node spec
  {
    const msg = new IncomingMessage(null);
    msg._addHeaderLines([
      'Host', 'Example.COM:8080',
      'Host', 'ignored.example.com',
      'User-Agent', 'AgentOne/1.0',
      'user-agent', 'AgentTwo/2.0',
      'Set-Cookie', 'sid=1; Path=/',
      'set-cookie', 'theme=dark',
      'Cookie', 'a=1',
      'COOKIE', 'b=2',
      'X-Dup', 'first',
      'x-dup', 'second',
      'X-Custom-Case', 'MixedVal',
    ], 22);

    assertJsonEq(
      msg.rawHeaders,
      [
        'Host', 'Example.COM:8080',
        'Host', 'ignored.example.com',
        'User-Agent', 'AgentOne/1.0',
        'user-agent', 'AgentTwo/2.0',
        'Set-Cookie', 'sid=1; Path=/',
        'set-cookie', 'theme=dark',
        'Cookie', 'a=1',
        'COOKIE', 'b=2',
        'X-Dup', 'first',
        'x-dup', 'second',
        'X-Custom-Case', 'MixedVal',
      ],
      'rawHeaders exact case & order preserved',
    );
    const h = msg.headers;
    assertEq(h.host, 'Example.COM:8080', 'duplicate host dropped');
    assertEq(h['user-agent'], 'AgentOne/1.0', 'duplicate user-agent dropped');
    assertJsonEq(h['set-cookie'], ['sid=1; Path=/', 'theme=dark'], 'set-cookie array');
    assertEq(h.cookie, 'a=1; b=2', 'cookie joined with ; ');
    assertEq(h['x-dup'], 'first, second', 'custom duplicate joined with , ');
    assertEq(h['x-custom-case'], 'MixedVal', 'mixed case folded in headers');
  }

  // 2. joinDuplicateHeaders = true joins single-value headers instead of dropping
  {
    const msg = new IncomingMessage(null);
    msg.joinDuplicateHeaders = true;
    msg._addHeaderLines(['User-Agent', 'A', 'user-agent', 'B', 'Content-Type', 'text/plain', 'content-type', 'charset=utf-8'], 8);
    assertEq(msg.headers['user-agent'], 'A, B', 'joinDuplicateHeaders user-agent');
    assertEq(msg.headers['content-type'], 'text/plain, charset=utf-8', 'joinDuplicateHeaders content-type');
  }

  // 3. Mutating rawHeaders BEFORE first `.headers` read is reflected
  {
    const msg = new IncomingMessage(null);
    msg._addHeaderLines(['x-before', 'old'], 2);
    msg.rawHeaders[0] = 'X-After';
    msg.rawHeaders[1] = 'new';
    assertEq(msg.headers['x-after'], 'new', 'mutated rawHeaders reflected on lazy materialization');
    assertEq(msg.headers['x-before'], undefined, 'old rawHeader name absent');
  }
}

function sendHttpClientRequest(http, url, options, writeFn) {
  return new Promise((resolve, reject) => {
    const req = http.request(url, options, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => {
        resolve({
          status: res.statusCode,
          headers: res.headers,
          rawHeaders: res.rawHeaders,
          text: Buffer.concat(chunks).toString('utf8'),
        });
      });
      res.on('error', reject);
    });
    req.on('error', reject);
    writeFn(req);
  });
}

async function testLiveHttpKeepAliveAndRegExp(http) {
  const ufoUrlRx = /^([^#?]*)(\?[^#]*)?(#.*)?$/;
  const kvSplitRx = /^([^=]+)=?(.*)$/;

  const server = http.createServer((req, res) => {
    const parsed = ufoUrlRx.exec(req.url);
    const pathname = parsed ? parsed[1] : req.url;
    const search = parsed && parsed[2] ? parsed[2].slice(1) : '';
    const query = {};
    if (search) {
      const items = search.split('&');
      for (let i = 0; i < items.length; i++) {
        const kv = kvSplitRx.exec(items[i]);
        if (kv) query[kv[1]] = kv[2];
      }
    }

    if (pathname === '/api/greet') {
      res.setHeader('Content-Type', 'application/json; charset=utf-8');
      const body = JSON.stringify({
        method: req.method,
        name: query.name || req.headers['x-name'] || 'anon',
        role: query.role || '',
        hostOk: typeof req.headers.host === 'string' && req.headers.host.length > 0,
        ua: req.headers['user-agent'] || '',
        accept: req.headers.accept || '',
        conn: req.headers.connection || '',
      });
      res.end(body);
      return;
    }

    if (pathname === '/bare-date') {
      // Exercises headerless response (`res[kOutHeaders] === null` -> `fs_node_end_store_date`)
      res.end('ok:' + (query.i || '0'));
      return;
    }

    if (pathname === '/headers-edge') {
      if (query.mutate === '1') {
        // Mutate rawHeaders BEFORE first req.headers access on an openPacket exchange!
        for (let i = 0; i < req.rawHeaders.length; i += 2) {
          if (req.rawHeaders[i] === 'x-mut') {
            req.rawHeaders[i] = 'X-Mutated';
            req.rawHeaders[i + 1] = 'mutated-val';
          }
        }
      }
      if (query.dup === '1') {
        // Also verify ServerResponse duplicate Set-Cookie + custom array headers on live responses!
        res.setHeader('Set-Cookie', ['resp1=a; Path=/', 'resp2=b; HttpOnly']);
        res.setHeader('X-Resp-Multi', ['m1', 'm2']);
      }
      const rawCopy = req.rawHeaders.slice();
      const h = req.headers;
      res.setHeader('Content-Type', 'application/json; charset=utf-8');
      res.end(JSON.stringify({
        raw: rawCopy,
        headers: h,
        keys: Object.keys(h),
      }));
      return;
    }

    if (pathname === '/post-stream') {
      const chunks = [];
      req.on('data', (c) => chunks.push(c));
      req.on('end', () => {
        const buf = Buffer.concat(chunks);
        res.setHeader('Content-Type', 'application/json; charset=utf-8');
        res.end(JSON.stringify({
          len: buf.length,
          text: buf.toString('utf8'),
          ct: req.headers['content-type'] || '',
        }));
      });
      return;
    }

    if (pathname === '/status/204') {
      res.statusCode = 204;
      res.end();
      return;
    }

    if (pathname === '/status/304') {
      res.statusCode = 304;
      res.setHeader('ETag', '"w10-v1"');
      res.end();
      return;
    }

    if (pathname === '/head-check') {
      const payload = 'hello-head-representation-42';
      res.setHeader('Content-Type', 'text/plain; charset=utf-8');
      res.setHeader('Content-Length', String(Buffer.byteLength(payload)));
      res.end(req.method === 'HEAD' ? '' : payload);
      return;
    }

    res.statusCode = 404;
    res.end('not found');
  });

  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const addr = server.address();
  if (!addr || !addr.port) {
    server.close();
    return;
  }
  const port = addr.port;
  const base = 'http://127.0.0.1:' + port;

  try {
    // 1. Warmup + 40 unique keep-alive requests exercising openPacket, compact header tags,
    //    hcache, vcache, 1..8 header template cache, ufo RegExp captures, and CachedReplyHead!
    for (let i = 0; i < 40; i++) {
      const r = await fetch(base + '/api/greet?name=User' + i + '&role=admin', {
        headers: {
          'Accept': 'application/json',
          'X-Name': 'HeaderUser' + i,
          'User-Agent': 'Wave10Bench/1.0',
        },
      });
      assertEq(r.status, 200, '/api/greet status ' + i);
      const data = await r.json();
      assertEq(data.method, 'GET', 'greet method');
      assertEq(data.name, 'User' + i, 'greet parsed query name ' + i);
      assertEq(data.role, 'admin', 'greet parsed query role');
      assertEq(data.hostOk, true, 'greet host header');
      assertEq(data.accept, 'application/json', 'greet std val accept');
      assertEq(data.ua, 'Wave10Bench/1.0', 'greet vcache user-agent');
    }

    // 2. Headerless response turns (`fs_node_end_store_date` + `fs_node_end_finish_head`)
    for (let i = 0; i < 8; i++) {
      const r = await fetch(base + '/bare-date?i=' + i);
      assertEq(r.status, 200, 'bare-date status ' + i);
      assert(r.headers.get('date') !== null, 'bare-date has Date header');
      assertEq(await r.text(), 'ok:' + i, 'bare-date body ' + i);
    }

    // 3. Concurrent c=16 keep-alive burst across unique URLs
    const burst = await Promise.all(
      Array.from({ length: 16 }, async (_, idx) => {
        const r = await fetch(base + '/api/greet?role=worker' + idx, {
          headers: { 'X-Name': 'Concurrent' + idx, 'Accept': 'application/json' },
        });
        return r.json();
      }),
    );
    for (let idx = 0; idx < 16; idx++) {
      assertEq(burst[idx].name, 'Concurrent' + idx, 'c=16 x-name ' + idx);
      assertEq(burst[idx].role, 'worker' + idx, 'c=16 role ' + idx);
    }

    // 4. Keep-alive header edge cases over live HTTP/1.1:
    //    - Turn A: <= 8 distinct headers (hits fs_node_open_headers_obj template cache)
    //    - Turn B: duplicate custom headers + response Set-Cookie array (`http.request` IncomingMessage)
    //    - Turn C: > 8 distinct headers (10 headers -> fallback to collectIncomingHeaders)
    //    - Turn D: mutating `req.rawHeaders` before `req.headers` on an `openPacket` request -> fallback
    {
      const r1 = await fetch(base + '/headers-edge', {
        headers: {
          'Accept': '*/*',
          'X-One': '1',
          'X-Two': '2',
        },
      });
      const b1 = await r1.json();
      assertEq(b1.headers.accept, '*/*', 'turn A accept');
      assertEq(b1.headers['x-one'], '1', 'turn A x-one');
      assertEq(b1.headers['x-two'], '2', 'turn A x-two');
      assert(b1.keys.includes('x-one') && b1.keys.includes('x-two'), 'turn A own keys');
      assertEq(b1.raw.length % 2, 0, 'turn A rawHeaders even length');

      const r2 = await sendHttpClientRequest(
        http,
        base + '/headers-edge?dup=1',
        { method: 'GET' },
        (req) => {
          req.setHeader('X-Dup', ['d1', 'd2']);
          req.setHeader('Cookie', ['k1=1', 'k2=2']);
          req.end();
        },
      );
      assertEq(r2.status, 200, 'turn B status');
      assertEq(r2.headers['x-resp-multi'], 'm1, m2', 'turn B response multi-value header');
      const b2 = JSON.parse(r2.text);
      assertEq(b2.headers['x-dup'], 'd1, d2', 'turn B x-dup , join');
      assert(
        b2.headers.cookie === 'k1=1; k2=2' || b2.headers.cookie === 'k1=1, k2=2',
        'turn B cookie received: ' + b2.headers.cookie,
      );

      // Also verify Set-Cookie array on both request & response via server.handleFetch
      if (typeof server.handleFetch === 'function') {
        const webResp = await server.handleFetch(
          new Request('http://127.0.0.1/headers-edge?dup=1', {
            headers: [
              ['Set-Cookie', 's1=a'],
              ['Set-Cookie', 's2=b'],
              ['Cookie', 'k1=1'],
              ['Cookie', 'k2=2'],
              ['X-Dup', 'd1'],
              ['X-Dup', 'd2'],
            ],
          }),
        );
        assertJsonEq(
          webResp.headers.getSetCookie(),
          ['resp1=a; Path=/', 'resp2=b; HttpOnly'],
          'handleFetch response Set-Cookie array',
        );
        const hfBody = await webResp.json();
        assertJsonEq(hfBody.headers['set-cookie'], ['s1=a', 's2=b'], 'handleFetch request set-cookie array');
        assertEq(hfBody.headers['x-dup'], 'd1, d2', 'handleFetch request x-dup');
      }

      const r3 = await fetch(base + '/headers-edge', {
        headers: {
          'X-H1': 'v1', 'X-H2': 'v2', 'X-H3': 'v3', 'X-H4': 'v4',
          'X-H5': 'v5', 'X-H6': 'v6', 'X-H7': 'v7', 'X-H8': 'v8',
          'X-H9': 'v9',
        },
      });
      const b3 = await r3.json();
      assertEq(b3.headers['x-h1'], 'v1', 'turn C >8 headers x-h1');
      assertEq(b3.headers['x-h9'], 'v9', 'turn C >8 headers x-h9');

      const r4 = await fetch(base + '/headers-edge?mutate=1', {
        headers: { 'X-Mut': 'orig' },
      });
      const b4 = await r4.json();
      assertEq(b4.headers['x-mutated'], 'mutated-val', 'turn D mutated rawHeaders reflected');
      assertEq(b4.headers['x-mut'], undefined, 'turn D original header replaced');
    }

    // 5. POST multi-chunk streaming body via http.request flushHeaders() + async chunks
    {
      const postRes = await sendHttpClientRequest(
        http,
        base + '/post-stream',
        { method: 'POST', headers: { 'Content-Type': 'text/plain' } },
        (req) => {
          req.flushHeaders();
          req.write('hello-');
          setTimeout(() => {
            req.write('stream-');
            setTimeout(() => {
              req.end('world');
            }, 2);
          }, 2);
        },
      );
      assertEq(postRes.status, 200, 'streaming POST status');
      const postBody = JSON.parse(postRes.text);
      assertEq(postBody.len, 18, 'streaming POST byte length');
      assertEq(postBody.text, 'hello-stream-world', 'streaming POST concatenated text');
      assertEq(postBody.ct, 'text/plain', 'streaming POST content-type');
    }

    // 6. HEAD (representation Content-Length preserved without body), 204, and 304
    {
      const rGet = await fetch(base + '/head-check');
      assertEq(rGet.status, 200, 'GET /head-check status');
      assertEq(await rGet.text(), 'hello-head-representation-42', 'GET /head-check body');

      const rHead = await fetch(base + '/head-check', { method: 'HEAD' });
      assertEq(rHead.status, 200, 'HEAD /head-check status');
      assertEq(rHead.headers.get('content-length'), '28', 'HEAD preserves representation Content-Length');
      assertEq(await rHead.text(), '', 'HEAD body empty');

      const r204 = await fetch(base + '/status/204');
      assertEq(r204.status, 204, '204 status');
      assertEq(await r204.text(), '', '204 empty body');

      const r304 = await fetch(base + '/status/304');
      assertEq(r304.status, 304, '304 status');
      assertEq(r304.headers.get('etag'), '"w10-v1"', '304 ETag');
      assertEq(await r304.text(), '', '304 empty body');
    }
  } finally {
    await new Promise((resolve) => server.close(resolve));
  }
}

async function main() {
  testPureWasmRegExpCaptures();
  if (typeof process === 'object' && typeof process.getBuiltinModule === 'function') {
    const http = process.getBuiltinModule('node:http');
    testIncomingHeadersUnit(http);
    await testLiveHttpKeepAliveAndRegExp(http);
  }
  console.log('wave10-http-worker-local-regexp ok');
}

main().catch((err) => {
  console.error(err);
  if (typeof process === 'object') {
    process.exitCode = 1;
  } else {
    setTimeout(() => {
      throw err;
    }, 0);
  }
});
