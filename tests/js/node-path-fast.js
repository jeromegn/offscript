// POSIX path operations against a segment-list model, over every short path
// of separators, dots and names, and over longer generated paths. The script
// runner has no Node modules, so it only checks the model there. Run this
// file with `offscript run --node` or Node.js to check node:path itself.
function check(value, message) { if (!value) throw new Error(message); }

function segments(path, absolute) {
  const out = [];
  for (const part of path.split('/')) {
    if (part === '' || part === '.') continue;
    if (part !== '..') out.push(part);
    else if (out.length > 0 && out[out.length - 1] !== '..') out.pop();
    else if (!absolute) out.push(part);
  }
  return out;
}
function normalize(path) {
  if (path === '') return '.';
  const absolute = path[0] === '/';
  const body = segments(path, absolute).join('/');
  if (body === '') return absolute ? '/' : path.endsWith('/') ? './' : '.';
  return (absolute ? '/' : '') + body + (path.endsWith('/') ? '/' : '');
}
function join(...parts) { return normalize(parts.filter((part) => part !== '').join('/')); }
function resolve(cwd, ...parts) {
  let path = cwd;
  for (const part of parts) path = part[0] === '/' ? part : path + '/' + part;
  return '/' + segments(path, true).join('/');
}
function relative(cwd, from, to) {
  const a = segments(resolve(cwd, from), true), b = segments(resolve(cwd, to), true);
  let same = 0;
  while (same < a.length && same < b.length && a[same] === b[same]) same++;
  return [...a.slice(same).fill('..'), ...b.slice(same)].join('/');
}

check(normalize('/a/.b/./../c../') === '/a/c../', 'model normalize');
check(relative('/w', 'a/b', '/w/a/c') === '../c', 'model relative');

if (typeof process === 'object' && process.getBuiltinModule) {
  const path = process.getBuiltinModule('node:path').posix;
  const same = (actual, expected, ...input) =>
    check(actual === expected, `${JSON.stringify(input)}: ${JSON.stringify(actual)} !== ${JSON.stringify(expected)}`);
  const realCwd = process.cwd;
  const pair = (cwd, a, b) => {
    same(path.join(a, b), join(a, b), 'join', a, b);
    same(path.resolve(a, b), resolve(cwd, a, b), 'resolve', cwd, a, b);
    same(path.relative(a, b), relative(cwd, a, b), 'relative', cwd, a, b);
  };
  try {
    // Every path of up to six units, then every pair of up to three.
    const levels = [['']];
    for (let n = 1; n <= 6; n++)
      levels.push(levels[n - 1].flatMap((head) => ['/', '.', 'a'].map((unit) => head + unit)));
    process.cwd = () => '/work/.dir';
    for (const input of levels.flat()) {
      same(path.normalize(input), normalize(input), 'normalize', input);
      same(path.join(input), join(input), 'join', input);
      same(path.resolve(input), resolve('/work/.dir', input), 'resolve', input);
    }
    const short = levels.slice(0, 4).flat();
    for (const cwd of ['/work/.dir', '/']) {
      process.cwd = () => cwd;
      for (const a of short) for (const b of short) pair(cwd, a, b);
    }

    // Longer paths, in one-byte, two-byte and unflattened strings.
    let seed = 12345;
    const random = (n) => (seed = (Math.imul(seed, 1103515245) + 12345) >>> 0, (seed >>> 8) % n);
    const names = ['', '.', '..', '...', 'a', '.next', 'file.js', 'name.', '..x', 'x..', 'node_modules', 'é', '雪', '🌲',
      'a-directory-name-longer-than-thirty-two-units'];
    const make = () => {
      let out = random(2) ? '/' : '';
      for (let n = random(7); n >= 0; n--) out += names[random(names.length)] + (n || !random(4) ? '/' : '');
      return out;
    };
    for (let n = 0; n < 3000; n++) {
      const a = make(), b = make(), c = make();
      same(path.normalize(a), normalize(a), 'normalize', a);
      pair('/', a, b);
      pair('/', a, a + b);
      pair('/', a, a + '/' + b);
      // The spelled-out prefix that relative() answers directly.
      pair('/', a, resolve('/', a) + '/' + b);
      pair('/', resolve('/', a) + '/' + b, a);
      same(path.join(a, '', b, '', c), join(a, b, c), 'join', a, b, c);
      same(path.resolve(a, '', b, c, ''), resolve('/', a, b, c), 'resolve', a, b, c);
    }

    process.cwd = () => '/w//x';
    for (const base of ['', '.'])
      same(path.relative(base, '/w//x/y'), '../../x/y', 'unnormalized cwd');

    // A working directory that isn't absolute, as when cwd() fails.
    process.cwd = () => 'gone';
    same(path.resolve('a/../b/'), 'gone/b', 'relative cwd');
    same(path.resolve('..'), '.', 'relative cwd');
  } finally {
    process.cwd = realCwd;
  }

  same(path.join(), '.', 'join');
  same(path.join('', ''), '.', 'join', '', '');
  const list = ['a', '', 'b'];
  path.join(...list);
  same(list.join('|'), 'a||b', 'the argument array is the caller\'s');

  // Validation order: join reads left to right. resolve reads right to left
  // and stops at an absolute path, and names the argument's position.
  const message = (run) => {
    try { run(); } catch (error) { return `${error.code} ${error.message}`; }
    return 'no error';
  };
  const expected = 'ERR_INVALID_ARG_TYPE The "';
  check(message(() => path.join('a', 1, null)).startsWith(expected + 'path" argument must be of type string. Received type number'), 'join');
  check(message(() => path.resolve(1, null, 'a')).startsWith(expected + 'paths[1]" '), 'resolve');
  same(path.resolve(1, '/a'), '/a', 'resolve stops');
  check(message(() => path.relative('/a', 1)).startsWith(expected + 'to" '), 'relative');

  // relative() goes through the public resolve, even for a plain prefix.
  const original = path.resolve;
  const seen = [];
  try {
    path.resolve = (value) => { seen.push(value); return original(value); };
    same(path.relative('/a', '/a/b'), 'b', 'replaced resolve');
  } finally {
    path.resolve = original;
  }
  same(seen.join(), '/a,/a/b', 'resolve calls');
  let reads = 0;
  const descriptor = Object.getOwnPropertyDescriptor(path, 'resolve');
  try {
    Object.defineProperty(path, 'resolve', {configurable: true, get() {
      ++reads;
      return function(value) {
        check(this === path, 'resolve receiver');
        return original(value);
      };
    }});
    same(path.relative('/a', '/a/b'), 'b', 'resolve accessor');
    same(reads, 2, 'resolve getter calls');
    Object.defineProperty(path, 'resolve', {configurable: true, get() {
      Object.defineProperty(path, 'resolve', descriptor);
      return () => '/w//x';
    }});
    same(path.relative('/a', '/w//x/y'), '../../x/y', 'only first resolve replaced');
  } finally {
    Object.defineProperty(path, 'resolve', descriptor);
  }
}
console.log('ok');
