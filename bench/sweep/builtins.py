#!/usr/bin/env python3
"""Built-in coverage sweep (docs/builtin-sweep.md): one micro-loop per
built-in function or syntactic operation, measured in Offscript, node
--jitless and QuickJS.

Each row is `for (var i = 0; i < n; i++) { BODY }` inside a function with a
local `s`, after SETUP. Its cost is instructions:u of (n iterations minus 0
iterations) / n, minus the same for its BASE body (default `s = i;`), so
setup, compilation and start-up cancel. Every program prints a digest of `s`,
compared across engines.

  bench/sweep/builtins.py list
  bench/sweep/builtins.py run --engine offscript=target/release/offscript --cache DIR \\
      --engine v8 --engine qjs --jobs 4 --out OUT.jsonl [--rows REGEX] [--names FILE]
  bench/sweep/builtins.py table OUT.jsonl --tsv docs/builtin-sweep.tsv --md SUMMARY.md

Engines: `offscript=BIN` (native), `interp=BIN` (OFFSCRIPT_TIER_THRESHOLD=inf
run --tiered), `v8` (node --jitless), `qjs`. Node and QuickJS default to the
zoo-compare tool builds; override with SWEEP_NODE and SWEEP_QJS. Generated
programs go to SWEEP_WORK (default target/sweep), never into the tree.
"""
import argparse, json, math, os, re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOOLS = '/data/ferro-agents/agents/zoo-compare/target/tools'
NODE = os.environ.get('SWEEP_NODE', TOOLS + '/node-v26.13.0/bin/node')
QJS = os.environ.get('SWEEP_QJS', TOOLS + '/quickjs-ng-bowser/qjs')
WORK = os.environ.get('SWEEP_WORK', os.path.join(ROOT, 'target/sweep'))

ROWS = []
NAMES = set()


# Web platform APIs, not ECMAScript: an embedder supplies them, so a failure
# is "host API, by design" rather than a missing built-in.
HOST_APIS = {'typed.TextEncoder.encode', 'typed.TextDecoder.decode', 'typed.structuredClone-object'}


def row(area, name, body, setup='', base='s = i;', n=100000, glob=''):
    assert name not in NAMES, name
    NAMES.add(name)
    ROWS.append(dict(area=area, name=name, body=body, setup=setup, base=base, n=n, glob=glob))


# ---------------------------------------------------------------- arrays
A8 = 'var a = [1, 2, 3, 4, 5, 6, 7, 8];'
S8 = "var a = ['h', 'b', 'f', 'd', 'a', 'g', 'c', 'e'];"
O8 = 'var a = []; for (var k = 0; k < 8; k++) a.push({ v: k });'
for label, setup in (('num', A8), ('str', S8), ('obj', O8)):
    row('array', f'array.slice/{label}8', 's = a.slice(2, 6);', setup)
    row('array', f'array.concat/{label}8', 's = a.concat(a);', setup)
    row('array', f'array.indexOf-hit/{label}8', 's = a.indexOf(a[i & 7]);', setup, base='s = a[i & 7];')
    row('array', f'array.includes/{label}8', 's = a.includes(a[i & 7]);', setup, base='s = a[i & 7];')
    row('array', f'array.join/{label}8', "s = a.join(',');", setup)
    row('array', f'array.reverse/{label}8', 's = a.reverse();', setup)
    row('array', f'array.sort-default/{label}8', 's = a.slice().sort();', setup, base='s = a.slice();')
    row('array', f'array.spread/{label}8', 's = [...a];', setup)
    row('array', f'array.for-of/{label}8', 'for (var x of a) s = x;', setup)
    row('array', f'array.Array.from/{label}8', 's = Array.from(a);', setup)
row('array', 'array.push-pop', 'a.push(i); s = a.pop();', A8)
row('array', 'array.push-grow', 'a.push(i); if (a.length > 1000) a = [];', 'var a = [];', base='if (a.length > 1000) a = [];')
row('array', 'array.shift-unshift', 'a.unshift(i); s = a.shift();', A8)
row('array', 'array.shift-queue', 'a.push(i); s = a.shift();', 'var a = []; for (var k = 0; k < 100; k++) a.push(k);')
row('array', 'array.splice-insert-remove', 'a.splice(3, 0, i); s = a.splice(3, 1);', A8)
row('array', 'array.toSpliced', 's = a.toSpliced(2, 1, 9);', A8)
row('array', 'array.lastIndexOf', 's = a.lastIndexOf(i & 7);', A8, base='s = i & 7;')
row('array', 'array.indexOf-miss/num100', 's = a.indexOf(-1);', 'var a = []; for (var k = 0; k < 100; k++) a.push(k);')
row('array', 'array.find', 's = a.find(function (x) { return x === 5; });', A8)
row('array', 'array.findIndex', 's = a.findIndex(function (x) { return x === 5; });', A8)
row('array', 'array.findLast', 's = a.findLast(function (x) { return x < 5; });', A8)
row('array', 'array.findLastIndex', 's = a.findLastIndex(function (x) { return x < 5; });', A8)
row('array', 'array.filter', 's = a.filter(function (x) { return x & 1; });', A8)
row('array', 'array.map', 's = a.map(function (x) { return x * 2; });', A8)
row('array', 'array.map-arrow', 's = a.map(x => x * 2);', A8)
row('array', 'array.forEach', 'a.forEach(function (x) { s = x; });', A8)
row('array', 'array.reduce', 's = a.reduce(function (p, x) { return p + x; }, 0);', A8)
row('array', 'array.reduceRight', 's = a.reduceRight(function (p, x) { return p + x; }, 0);', A8)
row('array', 'array.some', 's = a.some(function (x) { return x > 6; });', A8)
row('array', 'array.every', 's = a.every(function (x) { return x > 0; });', A8)
row('array', 'array.flat', 's = n2.flat();', 'var n2 = [[1, 2], [3, 4], [5, [6]]];')
row('array', 'array.flatMap', 's = a.flatMap(function (x) { return [x, x]; });', A8)
row('array', 'array.fill', 's = a.fill(0);', A8)
row('array', 'array.copyWithin', 's = a.copyWithin(0, 4);', A8)
row('array', 'array.at', 's = a.at(-1 - (i & 3));', A8, base='s = -1 - (i & 3);')
row('array', 'array.keys-iterate', 'for (var x of a.keys()) s = x;', A8)
row('array', 'array.values-iterate', 'for (var x of a.values()) s = x;', A8)
row('array', 'array.entries-iterate', 'for (var x of a.entries()) s = x;', A8)
row('array', 'array.with', 's = a.with(1, 9);', A8)
row('array', 'array.toReversed', 's = a.toReversed();', A8)
row('array', 'array.toSorted', 's = a.toSorted();', S8)
row('array', 'array.sort-comparator/num8', 's = a.slice().sort(function (x, y) { return y - x; });', A8, base='s = a.slice();')
row('array', 'array.sort-comparator/num100', 's = b.slice().sort(function (x, y) { return x - y; });', 'var b = []; for (var k = 0; k < 100; k++) b.push((k * 37) % 101);', base='s = b.slice();', n=10000)
row('array', 'array.sort-default/str100', 's = b.slice().sort();', "var b = []; for (var k = 0; k < 100; k++) b.push('k' + ((k * 37) % 101));", base='s = b.slice();', n=10000)
row('array', 'array.of', 's = Array.of(1, 2, 3);')
row('array', 'array.isArray', 's = Array.isArray(v[i & 1]);', 'var v = [[], {}];', base='s = v[i & 1];')
row('array', 'array.from-arraylike', 's = Array.from({ length: 4, 0: 1, 1: 2, 2: 3, 3: 4 });')
row('array', 'array.from-map-fn', 's = Array.from(a, function (x) { return x + 1; });', A8)
row('array', 'array.from-set', 's = Array.from(st);', 'var st = new Set([1, 2, 3, 4, 5, 6, 7, 8]);')
row('array', 'array.new-Array(n)', 's = new Array(8);')
row('array', 'array.literal-8', 's = [i, 2, 3, 4, 5, 6, 7, 8];')
row('array', 'array.literal-holes', 's = [1, , 3, , 5];')
row('array', 'array.length-truncate', 'a.length = 4; a.push(5, 6, 7, 8); s = a.length;', A8)
row('array', 'array.length-read', 's = a.length;', A8, base='s = a;')
row('array', 'array.index-read', 's = a[i & 7];', A8, base='s = i & 7;')
row('array', 'array.index-write', 'a[i & 7] = i;', A8, base='s = i & 7;')
row('array', 'array.sparse-write-read', 'b[1000 + (i & 7)] = i; s = b[1000 + (i & 7)];', 'var b = [];', base='s = 1000 + (i & 7);')
row('array', 'array.large-read/10k', 's = big[(i * 7) & 8191];', 'var big = []; for (var k = 0; k < 10000; k++) big.push(k);', base='s = (i * 7) & 8191;')
row('array', 'array.destructure-2', 'var [p, q] = a; s = p + q;', A8)
row('array', 'array.destructure-rest', 'var [p, ...r] = a; s = r;', A8)
row('array', 'array.spread-call', 's = Math.max(...a);', A8)
row('array', 'array.join-numbers100', "s = b.join(',');", 'var b = []; for (var k = 0; k < 100; k++) b.push(k * 1.5);', n=10000)
row('array', 'array.toString', 's = a.toString();', A8)
row('array', 'array.delete-index', 'delete b[i & 7]; b[i & 7] = i;', 'var b = [1, 2, 3, 4, 5, 6, 7, 8];', base='s = i & 7;')

# ---------------------------------------------------------------- strings
ST = "var str = 'The quick brown fox jumps over the lazy dog';"
WD = "var str = 'Gr\\u00fc\\u00dfe \\u4e16\\u754c \\u0442\\u0435\\u043a\\u0441\\u0442 \\u03b1\\u03b2\\u03b3 more text here';"
for label, setup in (('ascii', ST), ('twobyte', WD)):
    row('strings', f'string.charAt/{label}', 's = str.charAt(i & 31);', setup, base='s = i & 31;')
    row('strings', f'string.charCodeAt/{label}', 's = str.charCodeAt(i & 31);', setup, base='s = i & 31;')
    row('strings', f'string.codePointAt/{label}', 's = str.codePointAt(i & 31);', setup, base='s = i & 31;')
    row('strings', f'string.at/{label}', 's = str.at(i & 31);', setup, base='s = i & 31;')
    row('strings', f'string.index/{label}', 's = str[i & 31];', setup, base='s = i & 31;')
    row('strings', f'string.indexOf/{label}', "s = str.indexOf('over');", setup)
    row('strings', f'string.lastIndexOf/{label}', "s = str.lastIndexOf('e');", setup)
    row('strings', f'string.includes/{label}', "s = str.includes('lazy');", setup)
    row('strings', f'string.slice/{label}', 's = str.slice(4, 9 + (i & 7));', setup, base='s = 9 + (i & 7);')
    row('strings', f'string.substring/{label}', 's = str.substring(4, 9 + (i & 7));', setup, base='s = 9 + (i & 7);')
    row('strings', f'string.substr/{label}', 's = str.substr(4, 5 + (i & 7));', setup, base='s = 5 + (i & 7);')
    row('strings', f'string.split-string/{label}', "s = str.split(' ');", setup)
    row('strings', f'string.replace-string/{label}', "s = str.replace('o', '0');", setup)
    row('strings', f'string.replaceAll-string/{label}', "s = str.replaceAll('o', '0');", setup)
    row('strings', f'string.toUpperCase/{label}', 's = str.toUpperCase();', setup)
    row('strings', f'string.toLowerCase/{label}', 's = str.toLowerCase();', setup)
    row('strings', f'string.iterate/{label}', 'for (var c of str) s = c;', setup, n=20000)
    row('strings', f'string.length/{label}', 's = str.length;', setup, base='s = str;')
    row('strings', f'string.concat-method/{label}', "s = str.concat('!', i);", setup)
    row('strings', f'string.normalize-NFC/{label}', 's = str.normalize();', setup, n=20000)
row('strings', 'string.startsWith', "s = str.startsWith('The');", ST)
row('strings', 'string.endsWith', "s = str.endsWith('dog');", ST)
row('strings', 'string.trim', 's = t.trim();', "var t = '   padded text   ';")
row('strings', 'string.trimStart', 's = t.trimStart();', "var t = '   padded text   ';")
row('strings', 'string.trimEnd', 's = t.trimEnd();', "var t = '   padded text   ';")
row('strings', 'string.padStart', "s = String(i & 255).padStart(8, '0');", base='s = String(i & 255);')
row('strings', 'string.padEnd', "s = String(i & 255).padEnd(8, '.');", base='s = String(i & 255);')
row('strings', 'string.repeat', "s = 'ab'.repeat(8);")
row('strings', 'string.localeCompare', "s = 'apple'.localeCompare(w[i & 1]);", "var w = ['banana', 'apple'];", base='s = w[i & 1];')
row('strings', 'string.fromCharCode', 's = String.fromCharCode(65 + (i & 15));', base='s = 65 + (i & 15);')
row('strings', 'string.fromCharCode-3', 's = String.fromCharCode(72, 105, 33);')
row('strings', 'string.fromCodePoint', 's = String.fromCodePoint(0x1F600 + (i & 15));', base='s = 0x1F600 + (i & 15);')
row('strings', 'string.raw', 's = String.raw`a\\nb${i}c`;')
row('strings', 'string.template-2', 's = `id-${i}-${t}`;', "var t = 'x';")
row('strings', 'string.template-accumulate', "t = `${t}<li>${i & 7}</li>`; if ((i & 1023) === 0) t = '';", "var t = '';", base="if ((i & 1023) === 0) t = '';")
row('strings', 'string.plus-accumulate', "t = t + '<li>' + (i & 7) + '</li>'; if ((i & 1023) === 0) t = '';", "var t = '';", base="if ((i & 1023) === 0) t = '';")
row('strings', 'string.concat-plus-2', 's = a + b;', "var a = 'hello', b = 'world';")
row('strings', 'string.concat-plus-number', "s = 'k' + i;")
row('strings', 'string.append-char-loop', "t += 'a'; if ((i & 1023) === 0) t = '';", "var t = '';", base='if ((i & 1023) === 0) s = i;')
row('strings', 'string.compare-lt', 's = w[i & 1] < w[1 - (i & 1)];', "var w = ['apple', 'banana'];", base='s = w[i & 1];')
row('strings', 'string.equal-computed', "s = t === 'Identifier';", "var t = ['Ident', 'ifier'].join('');")
row('strings', 'string.equal-literals', "s = w[i & 1] === 'apple';", "var w = ['apple', 'banana'];", base='s = w[i & 1];')
row('strings', 'string.long-indexOf/10k', "s = big.indexOf('needle');", "var big = 'x'.repeat(10000) + 'needle';", n=10000)
row('strings', 'string.long-slice/10k', 's = big.slice(100, 5000);', "var big = 'x'.repeat(10000);", n=20000)
row('strings', 'string.long-split/1k', "s = big.split(',');", "var big = []; for (var k = 0; k < 200; k++) big.push('w' + k); big = big.join(',');", n=2000)
row('strings', 'string.long-toUpperCase/1k', 's = big.toUpperCase();', "var big = 'abcdefghij'.repeat(100);", n=5000)
row('strings', 'string.long-concat/1k', 's = big + big;', "var big = 'abcdefghij'.repeat(100);", n=20000)
row('strings', 'string.String-ctor-number', 's = String(i);')
row('strings', 'string.number-plus-empty', "s = '' + i;")
row('strings', 'string.number-toString', 's = i.toString();')
row('strings', 'string.number-toString-16', 's = i.toString(16);')
row('strings', 'string.number-toString-2', 's = i.toString(2);')
row('strings', 'string.float-toString', 's = String(i * 0.37);', base='s = i * 0.37;')
row('strings', 'string.toFixed', 's = (i * 0.37).toFixed(2);', base='s = i * 0.37;')
row('strings', 'string.toPrecision', 's = (i * 0.37).toPrecision(4);', base='s = i * 0.37;')
row('strings', 'string.toExponential', 's = (i * 0.37).toExponential(3);', base='s = i * 0.37;')
row('strings', 'string.unary-plus', 's = +w[i & 3];', "var w = ['12', '3.5', '-7', '1e3'];", base='s = w[i & 3];')
row('strings', 'string.Number-ctor', 's = Number(w[i & 3]);', "var w = ['12', '3.5', '-7', '1e3'];", base='s = w[i & 3];')
row('strings', 'string.parseInt', 's = parseInt(w[i & 3]);', "var w = ['12', '35', '-7', '1000'];", base='s = w[i & 3];')
row('strings', 'string.parseInt-radix16', "s = parseInt('ff' + (i & 7), 16);", base="s = 'ff' + (i & 7);")
row('strings', 'string.parseFloat', 's = parseFloat(w[i & 3]);', "var w = ['12', '3.5', '-7', '1e3'];", base='s = w[i & 3];')
row('strings', 'string.Number.parseFloat', 's = Number.parseFloat(w[i & 3]);', "var w = ['12', '3.5', '-7', '1e3'];", base='s = w[i & 3];')
row('strings', 'string.encodeURIComponent', "s = encodeURIComponent('a b&c=' + (i & 7));", base="s = 'a b&c=' + (i & 7);")
row('strings', 'string.decodeURIComponent', "s = decodeURIComponent('a%20b%26c%3D' + (i & 7));", base="s = 'a%20b%26c%3D' + (i & 7);")
row('strings', 'string.escape-html-chain', "s = t.split('&').join('&amp;').split('<').join('&lt;');", "var t = 'a < b & c < d';")

# ---------------------------------------------------------------- objects
O5 = "var o = { id: 1, type: 'a', x: 2, y: 3, z: 4 };"
row('objects', 'object.keys', 's = Object.keys(o);', O5)
row('objects', 'object.values', 's = Object.values(o);', O5)
row('objects', 'object.entries', 's = Object.entries(o);', O5)
row('objects', 'object.fromEntries', 's = Object.fromEntries(e);', "var e = [['a', 1], ['b', 2], ['c', 3]];")
row('objects', 'object.assign', 's = Object.assign({}, o);', O5)
row('objects', 'object.assign-2-sources', 's = Object.assign({}, o, { w: i });', O5)
row('objects', 'object.create-proto', 's = Object.create(o);', O5)
row('objects', 'object.create-null', 's = Object.create(null);')
row('objects', 'object.create-descriptors', "s = Object.create(o, { w: { value: i, enumerable: true } });", O5)
row('objects', 'object.defineProperty-value', "Object.defineProperty(t, 'p' + (i & 7), { value: i, writable: true, configurable: true });", 'var t = {};', base="s = 'p' + (i & 7);")
row('objects', 'object.defineProperty-getter', "s = Object.defineProperty({}, 'g', { get: function () { return 1; } });")
row('objects', 'object.defineProperties', "s = Object.defineProperties({}, { a: { value: 1 }, b: { value: 2 } });")
row('objects', 'object.getOwnPropertyNames', 's = Object.getOwnPropertyNames(o);', O5)
row('objects', 'object.getOwnPropertyDescriptor', "s = Object.getOwnPropertyDescriptor(o, 'x');", O5)
row('objects', 'object.getOwnPropertyDescriptors', 's = Object.getOwnPropertyDescriptors(o);', O5)
row('objects', 'object.getOwnPropertySymbols', 's = Object.getOwnPropertySymbols(o);', O5)
row('objects', 'object.getPrototypeOf', 's = Object.getPrototypeOf(o);', O5)
row('objects', 'object.setPrototypeOf', 's = Object.setPrototypeOf({ a: i }, p);', 'var p = { m: 1 };')
row('objects', 'object.freeze', 's = Object.freeze({ a: i, b: 2 });')
row('objects', 'object.isFrozen', 's = Object.isFrozen(o);', O5)
row('objects', 'object.seal', 's = Object.seal({ a: i, b: 2 });')
row('objects', 'object.isSealed', 's = Object.isSealed(o);', O5)
row('objects', 'object.preventExtensions', 's = Object.preventExtensions({ a: i });')
row('objects', 'object.hasOwn', "s = Object.hasOwn(o, k[i & 1]);", O5 + " var k = ['x', 'q'];", base='s = k[i & 1];')
row('objects', 'object.hasOwnProperty', "s = o.hasOwnProperty(k[i & 1]);", O5 + " var k = ['x', 'q'];", base='s = k[i & 1];')
row('objects', 'object.propertyIsEnumerable', "s = o.propertyIsEnumerable('x');", O5)
row('objects', 'object.is', 's = Object.is(i, -0);')
row('objects', 'object.literal-3', 's = { a: i, b: 2, c: 3 };')
row('objects', 'object.literal-computed-key', "s = { [k[i & 3]]: i };", "var k = ['a', 'b', 'c', 'd'];", base='s = k[i & 3];')
row('objects', 'object.literal-getter', 's = { get v() { return 1; }, w: i };')
row('objects', 'object.getter-read', 's = g.v;', 'var g = { get v() { return 7; } };', base='s = g;')
row('objects', 'object.setter-write', 'g.v = i;', 'var g = { set v(x) { this._v = x; } };', base='s = g;')
row('objects', 'object.spread', 's = { ...o };', O5)
row('objects', 'object.spread-plus', 's = { ...o, w: i };', O5)
row('objects', 'object.rest', 'var { id, ...rest } = o; s = rest;', O5)
row('objects', 'object.destructure-3', 'var { x, y, z } = o; s = x + y + z;', O5)
row('objects', 'object.delete', 't.q = i; delete t.q;', 'var t = { a: 1 };', base='s = t;')
row('objects', 'object.in-literal-key', "s = 'x' in o;", O5)
row('objects', 'object.in-variable-key', 's = k[i & 1] in o;', O5 + " var k = ['x', 'q'];", base='s = k[i & 1];')
row('objects', 'object.for-in-5', 'for (var key in o) s = key;', O5)
row('objects', 'object.for-in-inherited', 'for (var key in c) s = key;', O5 + ' var c = Object.create(o); c.own = 1;')
row('objects', 'object.optional-chain-hit', 's = o?.x;', O5, base='s = o;')
row('objects', 'object.optional-chain-miss', 's = u?.x;', 'var u = null;', base='s = u;')
row('objects', 'object.optional-call', 's = o.m?.();', O5)
row('objects', 'object.computed-read', 's = o[k[i & 3]];', O5 + " var k = ['id', 'type', 'x', 'y'];", base='s = k[i & 3];')
row('objects', 'object.computed-write', 'o[k[i & 3]] = i;', O5 + " var k = ['id', 'type', 'x', 'y'];", base='s = k[i & 3];')
row('objects', 'object.integer-keys-enumerate', 's = Object.keys(t);', "var t = { b: 1, 2: 1, a: 1, 1: 1 };")
row('objects', 'object.dictionary-50-read', 's = d[k[i & 31]];', "var d = {}, k = []; for (var j = 0; j < 50; j++) { d['key' + j] = j; k.push('key' + j); }", base='s = k[i & 31];')
row('objects', 'object.toString', 's = Object.prototype.toString.call(v[i & 1]);', 'var v = [[], {}];', base='s = v[i & 1];')
row('objects', 'object.valueOf-coercion', 's = w + 1;', 'var w = { valueOf: function () { return 5; } };')
row('objects', 'object.toString-coercion', "s = '' + w;", "var w = { toString: function () { return 'w'; } };")
row('objects', 'object.megamorphic-8', 's = objs[i & 7].type;', "var objs = [{type: 'A', x: 1}, {start: 0, type: 'B'}, {a: 1, b: 2, type: 'C'}, {type: 'D', loc: null, range: 3}, {k: 1, type: 'E', v: 2}, {q: 1, w: 2, e: 3, type: 'F'}, {type: 'G'}, {z: 0, y: 1, x: 2, w: 3, type: 'H'}];", base='s = objs[i & 7];')

# ---------------------------------------------------------------- functions and classes
FN = 'function f(a, b, c) { return a + b + c; }'
row('calls', 'call.direct', 's = f(i, 2, 3);', glob=FN)
row('calls', 'call.call', 's = f.call(null, i, 2, 3);', glob=FN)
row('calls', 'call.apply-array', 's = f.apply(null, args);', 'var args = [1, 2, 3];', glob=FN)
row('calls', 'call.apply-arguments', 's = fwd(i, 2, 3);', glob=FN + ' function fwd() { return f.apply(this, arguments); }')
row('calls', 'call.bind-create', 's = f.bind(null, 1);', glob=FN)
row('calls', 'call.bound-call', 's = bf(i, 3);', 'var bf = f.bind(null, 1);', glob=FN)
row('calls', 'call.closure-create', 's = mk(i);', glob='function mk(x) { return function () { return x; }; }')
row('calls', 'call.closure-call', 's = c();', 'var c = mk(5);', glob='function mk(x) { return function () { return x; }; }')
row('calls', 'call.arrow-call', 's = ar(i);', 'var ar = (x) => x + 1;')
row('calls', 'call.default-params', 's = d(i);', glob='function d(a, b = 2, c = 3) { return a + b + c; }')
row('calls', 'call.rest-params', 's = r(i, 2, 3);', glob='function r(...a) { return a.length; }')
row('calls', 'call.arguments-length', 's = al(i, 2, 3);', glob='function al() { return arguments.length; }')
row('calls', 'call.arguments-index', 's = ai(i, 2, 3);', glob='function ai() { return arguments[1]; }')
row('calls', 'call.spread-args', 's = f(...args);', 'var args = [1, 2, 3];', glob=FN)
row('calls', 'call.method', 's = obj.m(i);', 'var obj = { m: function (x) { return x; } };')
row('calls', 'call.recursion-fib10', 's = fib(10);', glob='function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }', n=5000)
row('calls', 'call.function-name-read', 's = f.name;', glob=FN, base='s = f;')
row('calls', 'call.function-length-read', 's = f.length;', glob=FN, base='s = f;')
row('calls', 'call.function-toString', 's = f.toString();', glob=FN, n=20000)
row('calls', 'call.tagged-template', 's = tag`a${i}b${2}c`;', glob='function tag(strs, a, b) { return strs.length + a; }')
row('calls', 'call.new-Function', 's = new Function("a", "return a + " + (i & 3));', n=500, base='s = "return a + " + (i & 3);')
CLS = '''class P { constructor(x) { this.x = x; } get gx() { return this.x; } set sx(v) { this.x = v; } m() { return this.x; } static st() { return 1; } }
class Q extends P { constructor(x) { super(x); this.y = 2; } m() { return super.m() + 1; } }
class F { a = 1; b = 2; c = 3; }
class Pr { #p = 1; #m() { return this.#p; } get() { return this.#m(); } has(o) { return #p in o; } }
class NT { constructor() { this.t = new.target === NT; } }'''
row('classes', 'class.new', 's = new P(i);', glob=CLS)
row('classes', 'class.new-derived', 's = new Q(i);', glob=CLS)
row('classes', 'class.new-fields', 's = new F();', glob=CLS)
row('classes', 'class.new-private', 's = new Pr();', glob=CLS)
row('classes', 'class.new.target', 's = new NT();', glob=CLS)
row('classes', 'class.method', 's = p.m();', 'var p = new P(1);', glob=CLS)
row('classes', 'class.super-method', 's = q.m();', 'var q = new Q(1);', glob=CLS)
row('classes', 'class.getter', 's = p.gx;', 'var p = new P(1);', glob=CLS, base='s = p;')
row('classes', 'class.setter', 'p.sx = i;', 'var p = new P(1);', glob=CLS, base='s = p;')
row('classes', 'class.static', 's = P.st();', glob=CLS)
row('classes', 'class.private-method', 's = pr.get();', 'var pr = new Pr();', glob=CLS)
row('classes', 'class.private-in', 's = pr.has(v[i & 1]);', 'var pr = new Pr(); var v = [pr, {}];', glob=CLS, base='s = v[i & 1];')
row('classes', 'class.instanceof-hit', 's = q instanceof P;', 'var q = new Q(1);', glob=CLS)
row('classes', 'class.instanceof-miss', 's = p instanceof Q;', 'var p = new P(1);', glob=CLS)
row('classes', 'class.constructor-function-new', 's = new CF(i);', glob='function CF(x) { this.x = x; this.y = 2; this.z = 3; }')
row('classes', 'class.prototype-method', 's = cf.m();', 'var cf = new CF(1);', glob='function CF(x) { this.x = x; } CF.prototype.m = function () { return this.x; };')

# ---------------------------------------------------------------- numbers, Math, BigInt
MATH1 = ['abs', 'acos', 'acosh', 'asin', 'asinh', 'atan', 'atanh', 'cbrt', 'ceil', 'clz32', 'cos', 'cosh', 'exp', 'expm1',
         'floor', 'fround', 'log', 'log10', 'log1p', 'log2', 'round', 'sign', 'sin', 'sinh', 'sqrt', 'tan', 'tanh', 'trunc']
for fn in MATH1:
    row('numbers', f'math.{fn}', f's = Math.{fn}(x[i & 3]);', 'var x = [0.25, 0.5, 0.75, 0.9];', base='s = x[i & 3];')
for fn in ('atan2', 'pow', 'imul', 'hypot', 'max', 'min'):
    row('numbers', f'math.{fn}', f's = Math.{fn}(x[i & 3], 0.5);', 'var x = [0.25, 0.5, 0.75, 0.9];', base='s = x[i & 3];')
row('numbers', 'math.max-4', 's = Math.max(x[i & 3], 1, 2, 3);', 'var x = [0.25, 0.5, 0.75, 0.9];', base='s = x[i & 3];')
row('numbers', 'math.random', 's = Math.random();')
row('numbers', 'math.via-local-ref', 's = flo(x[i & 3] * 10);', 'var flo = Math.floor; var x = [0.25, 0.5, 0.75, 0.9];', base='s = x[i & 3] * 10;')
for fn in ('isInteger', 'isFinite', 'isNaN', 'isSafeInteger'):
    row('numbers', f'number.{fn}', f's = Number.{fn}(x[i & 3]);', 'var x = [1, 0.5, NaN, Infinity];', base='s = x[i & 3];')
row('numbers', 'number.global-isNaN', 's = isNaN(x[i & 3]);', 'var x = [1, 0.5, NaN, Infinity];', base='s = x[i & 3];')
row('numbers', 'number.parseInt-method', "s = Number.parseInt('42');")
row('numbers', 'arith.int-add-mul', 's = (s + i * 3) | 0;', base='s = i;')
row('numbers', 'arith.float-mul-add', 's = s * 0.5 + i * 0.25;', base='s = i;')
row('numbers', 'arith.mod-int', 's = i % 7;')
row('numbers', 'arith.mod-float', 's = (i * 0.5) % 1.5;', base='s = i * 0.5;')
row('numbers', 'arith.pow-operator', 's = (i & 7) ** 2;', base='s = i & 7;')
row('numbers', 'arith.pow-float', 's = 1.0001 ** (i & 7);', base='s = i & 7;')
row('numbers', 'arith.div', 's = i / 3;')
row('numbers', 'arith.bitops', 's = ((i << 3) ^ (i >>> 2)) & 0xffff;')
row('numbers', 'arith.shift-unsigned-big', 's = (i * 65537) >>> 0;')
row('numbers', 'arith.increment-var', 's++;', base='s = s;')
row('numbers', 'arith.compare-mixed', 's = i < 1e9;')
row('numbers', 'arith.number-to-bool', 's = !!(i & 1);')
row('numbers', 'arith.typeof-number', "s = typeof i === 'number';")
row('numbers', 'bigint.add', 's = b + 1n;', 'var b = 12345678901234567890n;', base='s = b;')
row('numbers', 'bigint.mul', 's = b * 3n;', 'var b = 12345678901234567890n;', base='s = b;')
row('numbers', 'bigint.div', 's = b / 7n;', 'var b = 12345678901234567890n;', base='s = b;')
row('numbers', 'bigint.shift', 's = b << 3n;', 'var b = 12345678901234567890n;', base='s = b;')
row('numbers', 'bigint.compare', 's = b > 100n;', 'var b = 12345678901234567890n;', base='s = b;')
row('numbers', 'bigint.from-number', 's = BigInt(i);')
row('numbers', 'bigint.to-number', 's = Number(b);', 'var b = 12345678901234567n;', base='s = b;')
row('numbers', 'bigint.toString', 's = b.toString();', 'var b = 12345678901234567890n;', base='s = b;')
row('numbers', 'bigint.asUintN', 's = BigInt.asUintN(64, b);', 'var b = 12345678901234567890n;', base='s = b;')

# ---------------------------------------------------------------- collections
row('collections', 'map.set-number', 'm.set(i & 1023, i);', 'var m = new Map();')
row('collections', 'map.get-number', 's = m.get(i & 1023);', 'var m = new Map(); for (var k = 0; k < 1024; k++) m.set(k, k);')
row('collections', 'map.get-string', 's = m.get(ks[i & 63]);', "var m = new Map(), ks = []; for (var k = 0; k < 64; k++) { ks.push('k' + k); m.set('k' + k, k); }", base='s = ks[i & 63];')
row('collections', 'map.get-object', 's = m.get(ks[i & 63]);', 'var m = new Map(), ks = []; for (var k = 0; k < 64; k++) { var o = {}; ks.push(o); m.set(o, k); }', base='s = ks[i & 63];')
row('collections', 'map.has', 's = m.has(i & 1023);', 'var m = new Map(); for (var k = 0; k < 1024; k++) m.set(k, k);')
row('collections', 'map.delete-set', 'm.delete(i & 63); m.set(i & 63, i);', 'var m = new Map();')
row('collections', 'map.size', 's = m.size;', 'var m = new Map([[1, 1]]);', base='s = m;')
row('collections', 'map.forEach-8', 'm.forEach(function (v) { s = v; });', 'var m = new Map(); for (var k = 0; k < 8; k++) m.set(k, k);')
row('collections', 'map.for-of-8', 'for (var e of m) s = e;', 'var m = new Map(); for (var k = 0; k < 8; k++) m.set(k, k);')
row('collections', 'map.keys-spread-8', 's = [...m.keys()];', 'var m = new Map(); for (var k = 0; k < 8; k++) m.set(k, k);')
row('collections', 'map.new-from-pairs-4', 's = new Map(p);', 'var p = [[1, 1], [2, 2], [3, 3], [4, 4]];')
row('collections', 'map.new-empty', 's = new Map();')
row('collections', 'map.clear', 'm.set(1, 1); m.clear();', 'var m = new Map();')
row('collections', 'map.groupBy', 's = Map.groupBy(a, function (x) { return x & 1; });', A8)
row('collections', 'set.add', 'st.add(i & 1023);', 'var st = new Set();')
row('collections', 'set.has-string', 's = st.has(ks[i & 63]);', "var st = new Set(), ks = []; for (var k = 0; k < 64; k++) { ks.push('k' + k); st.add('k' + k); }", base='s = ks[i & 63];')
row('collections', 'set.new-from-array8', 's = new Set(a);', A8)
row('collections', 'set.spread-8', 's = [...st];', 'var st = new Set([1, 2, 3, 4, 5, 6, 7, 8]);')
row('collections', 'set.for-of-8', 'for (var x of st) s = x;', 'var st = new Set([1, 2, 3, 4, 5, 6, 7, 8]);')
row('collections', 'set.union', 's = st.union(st2);', 'var st = new Set([1, 2, 3, 4]); var st2 = new Set([3, 4, 5, 6]);')
row('collections', 'set.intersection', 's = st.intersection(st2);', 'var st = new Set([1, 2, 3, 4]); var st2 = new Set([3, 4, 5, 6]);')
row('collections', 'set.difference', 's = st.difference(st2);', 'var st = new Set([1, 2, 3, 4]); var st2 = new Set([3, 4, 5, 6]);')
row('collections', 'weakmap.set-get', 'wm.set(ks[i & 15], i); s = wm.get(ks[i & 15]);', 'var wm = new WeakMap(), ks = []; for (var k = 0; k < 16; k++) ks.push({});', base='s = ks[i & 15];')
row('collections', 'weakmap.has', 's = wm.has(ks[i & 15]);', 'var wm = new WeakMap(), ks = []; for (var k = 0; k < 16; k++) { ks.push({}); wm.set(ks[k], k); }', base='s = ks[i & 15];')
row('collections', 'weakset.add-has', 'ws.add(ks[i & 15]); s = ws.has(ks[i & 15]);', 'var ws = new WeakSet(), ks = []; for (var k = 0; k < 16; k++) ks.push({});', base='s = ks[i & 15];')
row('collections', 'weakref.new-deref', 's = new WeakRef(t).deref();', 'var t = {};')
TYPED = ['Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array',
         'Float32Array', 'Float64Array', 'BigInt64Array']
for ty in TYPED:
    one = '1n' if ty.startswith('Big') else '1'
    val = 'BigInt(i & 127)' if ty.startswith('Big') else '(i & 127)'
    setup = f'var ta = new {ty}(1024);'
    row('typedarrays', f'typed.{ty}.write-read', f'ta[i & 1023] = {val}; s = ta[(i + 1) & 1023];', setup, base=f's = {val};')
    row('typedarrays', f'typed.{ty}.new-16', f's = new {ty}(16);')
    row('typedarrays', f'typed.{ty}.subarray', 's = ta.subarray(8, 24);', setup)
    row('typedarrays', f'typed.{ty}.slice', 's = ta.slice(8, 24);', setup)
    row('typedarrays', f'typed.{ty}.fill', f's = ta.fill({one}, 0, 64);', setup)
    row('typedarrays', f'typed.{ty}.indexOf', f's = ta.indexOf({one});', setup, n=20000)
    row('typedarrays', f'typed.{ty}.set-from', 'ta.set(src, 100);', setup + f' var src = new {ty}(32);')
    row('typedarrays', f'typed.{ty}.sort-64', 's = ta.subarray(0, 64).sort();', setup, base='s = ta.subarray(0, 64);', n=20000)
row('typedarrays', 'typed.Float64Array.from-array', 's = Float64Array.from(a);', A8)
row('typedarrays', 'typed.Uint8Array.for-of-16', 'for (var x of u) s = x;', 'var u = new Uint8Array(16);')
row('typedarrays', 'typed.ArrayBuffer.new-64', 's = new ArrayBuffer(64);')
row('typedarrays', 'typed.ArrayBuffer.slice', 's = buf.slice(8, 40);', 'var buf = new ArrayBuffer(64);')
row('typedarrays', 'typed.DataView.getInt32', 's = dv.getInt32((i & 15) * 4, true);', 'var dv = new DataView(new ArrayBuffer(64));', base='s = (i & 15) * 4;')
row('typedarrays', 'typed.DataView.setFloat64', 'dv.setFloat64((i & 7) * 8, i);', 'var dv = new DataView(new ArrayBuffer(64));', base='s = (i & 7) * 8;')
row('typedarrays', 'typed.TextEncoder.encode', "s = te.encode('hello world ' + (i & 7));", 'var te = new TextEncoder();', base="s = 'hello world ' + (i & 7);")
row('typedarrays', 'typed.TextDecoder.decode', 's = td.decode(bytes);', "var td = new TextDecoder(); var bytes = new TextEncoder().encode('hello world');")
row('typedarrays', 'typed.structuredClone-object', 's = structuredClone(o);', O5, n=20000)

# ---------------------------------------------------------------- generators, iterators, async
GEN = 'function* g3() { yield 1; yield 2; yield 3; } function* inner() { yield 1; yield 2; } function* outer() { yield* inner(); yield 3; }'
row('generators', 'gen.create', 's = g3();', glob=GEN)
row('generators', 'gen.next-3', 'var it = g3(); it.next(); it.next(); s = it.next();', glob=GEN)
row('generators', 'gen.for-of-3', 'for (var x of g3()) s = x;', glob=GEN)
row('generators', 'gen.spread-3', 's = [...g3()];', glob=GEN)
row('generators', 'gen.yield-star', 'for (var x of outer()) s = x;', glob=GEN)
row('generators', 'gen.early-return', 'for (var x of g3()) { s = x; break; }', glob=GEN)
row('generators', 'gen.destructure', 'var [p, q] = g3(); s = p + q;', glob=GEN)
row('generators', 'gen.infinite-take-8', 'var it = nat(); for (var k = 0; k < 8; k++) s = it.next().value;', glob='function* nat() { var n = 0; while (true) yield n++; }')
row('generators', 'iter.manual-protocol', 'for (var x of ob) s = x;', 'var ob = { [Symbol.iterator]() { var n = 0; return { next() { return n < 3 ? { value: n++, done: false } : { value: undefined, done: true }; } }; } };')
row('generators', 'iter.helpers-map-toArray', 's = [1, 2, 3].values().map(function (x) { return x * 2; }).toArray();')
row('generators', 'iter.Iterator.from', 's = Iterator.from([1, 2, 3]).toArray();')
row('async', 'async.call-return', 's = af(i);', glob='async function af(x) { return x; }')
row('async', 'async.await-1', 's = aw(i);', glob='async function aw(x) { var y = await x; return y; }')
row('async', 'async.await-3', 's = aw3(i);', glob='async function aw3(x) { await x; await x; return await x; }')
row('async', 'promise.resolve-then', 's = Promise.resolve(i).then(function (v) { return v; });')
row('async', 'promise.new-resolve', 's = new Promise(function (r) { r(i); });')
row('async', 'promise.then-chain-3', 's = Promise.resolve(i).then(id).then(id).then(id);', glob='function id(v) { return v; }')
row('async', 'promise.all-3', 's = Promise.all([1, Promise.resolve(2), 3]);')
row('async', 'promise.race-2', 's = Promise.race([Promise.resolve(1), 2]);')
row('async', 'promise.allSettled-2', 's = Promise.allSettled([Promise.resolve(1), Promise.reject(2)]);')
row('async', 'promise.any-2', 's = Promise.any([Promise.reject(1), Promise.resolve(2)]);')
row('async', 'promise.withResolvers', 's = Promise.withResolvers();')
row('async', 'queueMicrotask', 'queueMicrotask(noop);', glob='function noop() {}')
row('async', 'async.generator-next', 's = ag().next();', glob='async function* ag() { yield 1; }')

# ---------------------------------------------------------------- exceptions, symbols, proxies, Reflect, Date, JSON, syntax
row('exceptions', 'try-catch-no-throw', 'try { s = i; } catch (e) { s = 0; }')
row('exceptions', 'throw-catch-object', 'try { throw obj; } catch (e) { s = e; }', 'var obj = {};')
row('exceptions', 'throw-catch-Error', 'try { throw new Error("x"); } catch (e) { s = e; }', n=20000)
row('exceptions', 'throw-catch-nested-call', 'try { thrower(); } catch (e) { s = e; }', glob='function thrower() { throw 1; }')
row('exceptions', 'try-finally', 'try { s = i; } finally { s = s + 1; }')
row('exceptions', 'Error.new', 's = new Error("x");', n=20000)
row('exceptions', 'TypeError.new', 's = new TypeError("x");', n=20000)
row('exceptions', 'Error.stack-read', 's = e.stack;', 'var e = new Error("x");', base='s = e;')
row('exceptions', 'Error.message-read', 's = e.message;', 'var e = new Error("x");', base='s = e;')
row('exceptions', 'error-from-builtin', 'try { null.x; } catch (e) { s = e; }', n=20000)
row('symbols', 'symbol.create', "s = Symbol('d');")
row('symbols', 'symbol.for', "s = Symbol.for('k' + (i & 7));", base="s = 'k' + (i & 7);")
row('symbols', 'symbol.keyed-read', 's = o[sym];', 'var sym = Symbol("p"); var o = {}; o[sym] = 1;', base='s = sym;')
row('symbols', 'symbol.description', 's = sym.description;', 'var sym = Symbol("p");', base='s = sym;')
row('symbols', 'symbol.toPrimitive', 's = +tp;', 'var tp = { [Symbol.toPrimitive]() { return 3; } };')
row('symbols', 'symbol.toStringTag', "s = Object.prototype.toString.call(tt);", "var tt = { [Symbol.toStringTag]: 'T' };")
PX = 'var tgt = { a: 1, b: 2 };'
row('proxies', 'proxy.get-no-trap', 's = p.a;', PX + ' var p = new Proxy(tgt, {});', base='s = p;')
row('proxies', 'proxy.get-trap', 's = p.a;', PX + ' var p = new Proxy(tgt, { get: function (t, k) { return t[k]; } });', base='s = p;')
row('proxies', 'proxy.set-trap', 'p.a = i;', PX + ' var p = new Proxy(tgt, { set: function (t, k, v) { t[k] = v; return true; } });', base='s = p;')
row('proxies', 'proxy.has-trap', "s = 'a' in p;", PX + ' var p = new Proxy(tgt, { has: function (t, k) { return k in t; } });')
row('proxies', 'proxy.ownKeys-keys', 's = Object.keys(p);', PX + ' var p = new Proxy(tgt, { ownKeys: function (t) { return Reflect.ownKeys(t); } });')
row('proxies', 'proxy.apply-trap', 's = pf(i);', 'var pf = new Proxy(function (x) { return x; }, { apply: function (t, th, a) { return t(a[0]); } });')
row('proxies', 'proxy.construct-trap', 's = new pc(i);', 'var pc = new Proxy(function (x) { this.x = x; }, { construct: function (t, a) { return { x: a[0] }; } });')
row('proxies', 'proxy.new', 's = new Proxy(tgt, h);', PX + ' var h = {};')
row('proxies', 'reflect.get', "s = Reflect.get(tgt, 'a');", PX)
row('proxies', 'reflect.set', "s = Reflect.set(tgt, 'a', i);", PX)
row('proxies', 'reflect.has', "s = Reflect.has(tgt, 'a');", PX)
row('proxies', 'reflect.ownKeys', 's = Reflect.ownKeys(tgt);', PX)
row('proxies', 'reflect.apply', 's = Reflect.apply(Math.max, null, [1, i]);')
row('proxies', 'reflect.construct', 's = Reflect.construct(Date, [0]);')
row('proxies', 'reflect.defineProperty', "s = Reflect.defineProperty({}, 'a', { value: i });")
row('proxies', 'reflect.getPrototypeOf', 's = Reflect.getPrototypeOf(tgt);', PX)
DT = 'var d = new Date(2024, 4, 17, 13, 45, 30);'
row('dates', 'date.now', 's = Date.now();')
row('dates', 'date.new-now', 's = new Date();')
row('dates', 'date.new-ms', 's = new Date(1700000000000 + i);')
row('dates', 'date.new-fields', 's = new Date(2024, i & 11, 17);', base='s = i & 11;')
row('dates', 'date.parse-iso', "s = Date.parse('2024-05-17T13:45:30Z');")
row('dates', 'date.new-string', "s = new Date('2024-05-17T13:45:30Z');")
row('dates', 'date.UTC', 's = Date.UTC(2024, i & 11, 17);', base='s = i & 11;')
for getter in ('getTime', 'getFullYear', 'getMonth', 'getDate', 'getDay', 'getHours', 'getMinutes', 'getSeconds',
               'getMilliseconds', 'getTimezoneOffset', 'getUTCFullYear', 'getUTCHours', 'valueOf'):
    row('dates', f'date.{getter}', f's = d.{getter}();', DT)
row('dates', 'date.setMinutes', 'd.setMinutes(i & 59);', DT, base='s = i & 59;')
row('dates', 'date.toISOString', 's = d.toISOString();', DT)
row('dates', 'date.toString', 's = d.toString();', DT, n=20000)
row('dates', 'date.toUTCString', 's = d.toUTCString();', DT, n=20000)
row('dates', 'date.toDateString', 's = d.toDateString();', DT, n=20000)
row('dates', 'date.toJSON', 's = d.toJSON();', DT)
row('dates', 'date.toLocaleDateString', 's = d.toLocaleDateString();', DT, n=5000)
row('dates', 'date.subtract', 's = d2 - d;', DT + ' var d2 = new Date(2025, 0, 1);')
row('json', 'json.stringify-small', 's = JSON.stringify(o);', O5)
row('json', 'json.stringify-array', 's = JSON.stringify(a);', A8)
row('json', 'json.stringify-nested', 's = JSON.stringify(nest);', "var nest = { a: [1, 2, { b: 'c' }], d: { e: null, f: true } };")
row('json', 'json.stringify-string-escape', 's = JSON.stringify(t);', "var t = 'line\\nwith \"quotes\" and \\\\ slash';")
row('json', 'json.stringify-indent', 's = JSON.stringify(o, null, 2);', O5)
row('json', 'json.parse-small', 's = JSON.parse(js);', 'var js = \'{"id":1,"type":"a","x":2,"y":3,"z":4}\';')
row('json', 'json.parse-array', 's = JSON.parse(js);', "var js = '[1,2,3,4,5,6,7,8]';")
row('json', 'json.parse-nested', 's = JSON.parse(js);', 'var js = \'{"a":[1,2,{"b":"c"}],"d":{"e":null,"f":true}}\';')
row('json', 'json.parse-number', "s = JSON.parse('12345.678');")
row('json', 'json.roundtrip-clone', 's = JSON.parse(JSON.stringify(o));', O5)
row('syntax', 'syntax.typeof-object', "s = typeof v[i & 1] === 'object';", 'var v = [{}, 1];', base='s = v[i & 1];')
row('syntax', 'syntax.switch-int-8', 'switch (i & 7) { case 0: s = 1; break; case 1: s = 2; break; case 2: s = 3; break; case 3: s = 4; break; case 4: s = 5; break; case 5: s = 6; break; case 6: s = 7; break; default: s = 8; }')
row('syntax', 'syntax.switch-string-4', "switch (w[i & 3]) { case 'a': s = 1; break; case 'b': s = 2; break; case 'c': s = 3; break; default: s = 4; }", "var w = ['a', 'b', 'c', 'd'];", base='s = w[i & 3];')
row('syntax', 'syntax.labelled-break', 'outer: for (var k = 0; k < 2; k++) { for (var m = 0; m < 2; m++) { if (m === 1) continue outer; s = k; } }')
row('syntax', 'syntax.comma-ternary', 's = (i & 1) ? (s, 1) : (s, 2);')
row('syntax', 'syntax.nullish', 's = u ?? i;', 'var u = null;')
row('syntax', 'syntax.logical-assign', 't.x ||= i; t.y ??= i; t.z &&= i;', 'var t = { x: 0, y: null, z: 1 };', base='s = t;')
row('syntax', 'syntax.delete-var-property', 'g.p = i; s = delete g.p;', 'var g = {};', base='s = g;')
row('syntax', 'syntax.loose-equal-mixed', "s = w[i & 3] == 1;", "var w = ['1', 1, true, null];", base='s = w[i & 3];')
row('syntax', 'syntax.strict-equal-mixed', "s = w[i & 3] === 1;", "var w = ['1', 1, true, null];", base='s = w[i & 3];')
row('syntax', 'syntax.let-block-closure', '{ let x = i; s = function () { return x; }; }')
row('syntax', 'syntax.with-statement', 'with (wo) { s = a; }', 'var wo = { a: 1 };', glob='')
row('syntax', 'syntax.globalThis-read', 's = globalThis.Math;')
row('syntax', 'syntax.void-and-in', "s = void 0 === undefined && 'x' in vo;", 'var vo = { x: 1 };')
row('intl', 'intl.NumberFormat-format', 's = nf.format(i * 1.5);', "var nf = new Intl.NumberFormat('en-US');", base='s = i * 1.5;', n=5000)
row('intl', 'intl.toLocaleString-number', 's = (i * 1.5).toLocaleString();', base='s = i * 1.5;', n=5000)
row('intl', 'intl.Collator-compare', "s = co.compare('a', w[i & 1]);", "var co = new Intl.Collator('en'); var w = ['b', 'a'];", base='s = w[i & 1];', n=5000)

# ---------------------------------------------------------------- runner
TEMPLATE = '''if (typeof print === 'undefined') globalThis.print = function (v) {{ console.log(v); }};
function digest(v) {{
  try {{
    if (typeof v === 'object' && v !== null) {{
      if (typeof v.then === 'function') return 'promise';
      var tag = Object.prototype.toString.call(v);
      if (Array.isArray(v) || ArrayBuffer.isView(v)) return tag + ':' + v.length + ':' + String(v[0]);
      if (v instanceof Map || v instanceof Set) return tag + ':' + v.size;
      if (v instanceof Date) return tag;
      if (v instanceof Error) return tag + ':' + v.message;
      return tag + ':' + Object.keys(v).join(',');
    }}
    if (typeof v === 'symbol') return 'symbol';
    if (typeof v === 'function') return 'function';
    return typeof v + ':' + String(v).slice(0, 40);
  }} catch (e) {{ return 'digest-error'; }}
}}
{glob}
function bench(n) {{
  var s = 0;
  {setup}
  for (var i = 0; i < n; i++) {{ {body} }}
  return s;
}}
var r = bench({n});
print('done ' + digest(r));
'''

ENGINE_LABELS = {}


def engine_command(engine, path, cache):
    env = dict(os.environ)
    env.pop('OFFSCRIPT_TIMINGS', None)
    kind, _, binary = engine.partition('=')
    if kind == 'v8':
        return [NODE, '--jitless', path], env
    if kind == 'node':
        # V8 with its JIT tiers. perf stat counts every thread of the
        # process, so background compilation is included.
        return [NODE, path], env
    if kind == 'qjs':
        return [QJS, path], env
    env['OFFSCRIPT_CACHE_DIR'] = cache
    if kind == 'interp':
        env['OFFSCRIPT_TIER_THRESHOLD'] = 'inf'
        return [binary, 'run', '--tiered', path], env
    return [binary, 'run', path], env


def count(cmd, env, cpu, timeout):
    try:
        p = subprocess.run(['taskset', '-c', cpu, 'perf', 'stat', '-x,', '-e', 'instructions:u'] + cmd, env=env,
                           capture_output=True, text=True, errors='replace', timeout=timeout)
    except subprocess.TimeoutExpired:
        return None, 'timeout'
    m = re.search(r'^(\d+),,instructions', p.stderr, re.M)
    out = p.stdout.strip().splitlines()
    done = [line for line in out if line.startswith('done ')]
    if p.returncode != 0 or not done or not m:
        tail = (p.stdout + p.stderr).strip().replace('\n', ' | ')
        return None, 'error: ' + tail[-300:]
    return int(m.group(1)), done[-1][5:]


# The JIT engine runs NODE_SCALE times the row's iterations, so that its
# optimizing tiers have taken over; it also runs the row's own count, and a
# per-operation cost at that count more than twice the scaled one marks the
# row as dominated by warm-up and compilation.
NODE_SCALE = 10


def measure(r, engine, cache, cpu, timeout):
    if engine.split('=')[0] == 'node':
        long = measure_at(r, engine, cache, cpu, timeout, r['n'] * NODE_SCALE)
        if long.get('status') != 'ok':
            return long
        short = measure_at(r, engine, cache, cpu, timeout, r['n'])
        if short.get('status') == 'ok':
            long['per_op_short'] = short['per_op']
            long['warmup'] = short['per_op'] > 2 * max(long['per_op'], 20.0)
        return long
    return measure_at(r, engine, cache, cpu, timeout, r['n'])


def measure_at(r, engine, cache, cpu, timeout, iterations):
    os.makedirs(WORK, exist_ok=True)
    safe = re.sub(r'[^A-Za-z0-9_.-]', '_', r['name']) + '.' + engine.split('=')[0]
    results = {}
    digest = None
    for kind in ('op', 'base'):
        counts = []
        for n in (iterations, 0):
            path = os.path.join(WORK, f'{safe}.{kind}.{n}.js')
            with open(path, 'w') as f:
                f.write(TEMPLATE.format(glob=r['glob'], setup=r['setup'], body=r['body'] if kind == 'op' else r['base'], n=n))
            cmd, env = engine_command(engine, path, cache)
            if engine.startswith(('offscript', 'interp')):
                count(cmd, env, cpu, timeout)  # compile into the cache
            value, extra = count(cmd, env, cpu, timeout)
            if value is None:
                return dict(status=extra)
            if kind == 'op' and n:
                digest = extra
            counts.append(value)
        results[kind] = (counts[0] - counts[1]) / iterations
    return dict(status='ok', per_op=results['op'] - results['base'], digest=digest)


def cmd_run(args):
    rows = [r for r in ROWS if re.search(args.rows, r['name'])]
    if args.names:
        wanted = set(open(args.names).read().split())
        rows = [r for r in rows if r['name'] in wanted]
    engines = args.engine
    cpus = args.cpus.split(',')
    tasks = [(r, e) for r in rows for e in engines]
    done = set()
    if os.path.exists(args.out):
        for line in open(args.out):
            rec = json.loads(line)
            done.add((rec['name'], rec['engine']))
    tasks = [t for t in tasks if (t[0]['name'], t[1]) not in done]
    out = open(args.out, 'a')
    free = list(cpus)
    import threading
    lock = threading.Lock()

    def work(task):
        r, engine = task
        with lock:
            cpu = free.pop()
        try:
            res = measure(r, engine, args.cache, cpu, args.timeout)
        finally:
            with lock:
                free.append(cpu)
        rec = dict(name=r['name'], area=r['area'], engine=engine.split('=')[0], **res)
        with lock:
            out.write(json.dumps(rec) + '\n')
            out.flush()
            print(rec['name'], rec['engine'], rec.get('per_op', rec['status']), flush=True)

    with ThreadPoolExecutor(max_workers=len(cpus)) as pool:
        list(pool.map(work, tasks))


def load(path):
    table = {}
    for line in open(path):
        rec = json.loads(line)
        table.setdefault(rec['name'], {})[rec['engine']] = rec
    return table


def cmd_table(args):
    table = load(args.input)
    area = {r['name']: r['area'] for r in ROWS}
    lines = ['name\tarea\toffscript\tv8_jitless\tqjs\tinterp\toffscript_over_v8\tstatus\tdigest_match\tnode_jit\toffscript_over_node\tjitless_over_jit\tnode_warmup']
    ratios = []
    node_ratios = []
    jit_effect = []
    for name, by in table.items():
        def val(e):
            rec = by.get(e)
            if not rec:
                return None
            return rec.get('per_op') if rec['status'] == 'ok' else None
        f, v, q, it, nj = val('offscript'), val('v8'), val('qjs'), val('interp'), val('node')
        status = ';'.join(f"{e}:{by[e]['status'][:120]}" for e in by if by[e]['status'] != 'ok') or 'ok'
        if name in HOST_APIS and status != 'ok':
            status = 'host API, by design: ' + status
        digests = {e: by[e].get('digest') for e in by if by[e]['status'] == 'ok' and e not in ('interp', 'node')}
        match = 'yes' if len(set(digests.values())) <= 1 else 'NO ' + ' '.join(f'{e}={d}' for e, d in digests.items())
        # Costs below 20 instructions are within noise; floor both for the ratio.
        ratio = (max(f, 20.0) / max(v, 20.0)) if f is not None and v is not None else None
        if ratio is not None:
            ratios.append(ratio)
        node_ratio = (max(f, 20.0) / max(nj, 20.0)) if f is not None and nj is not None else None
        if node_ratio is not None:
            node_ratios.append(node_ratio)
        effect = (max(v, 20.0) / max(nj, 20.0)) if v is not None and nj is not None else None
        warm = by.get('node', {}).get('warmup')
        if effect is not None:
            jit_effect.append((effect, name, v, nj, warm))
        fmt = lambda x: '' if x is None else f'{x:.0f}'
        lines.append('\t'.join([name, area.get(name, '?'), fmt(f), fmt(v), fmt(q), fmt(it),
                                '' if ratio is None else f'{ratio:.2f}', status, match, fmt(nj),
                                '' if node_ratio is None else f'{node_ratio:.2f}',
                                '' if effect is None else f'{effect:.2f}', 'yes' if warm else '']))
    body = sorted(lines[1:], key=lambda l: -float(l.split('\t')[6] or 0))
    with open(args.tsv, 'w') as f:
        f.write('\n'.join([lines[0]] + body) + '\n')
    if args.md:
        n = len(ratios)
        geo = math.exp(sum(math.log(r) for r in ratios) / n) if n else 0
        with open(args.md, 'w') as f:
            f.write(f'rows with both offscript and v8: {n}; geometric mean offscript/v8 {geo:.2f}\n\n')
            for limit in (5, 3, 2, 1.5):
                f.write(f'- over {limit}x: {sum(1 for r in ratios if r > limit)}\n')
            if node_ratios:
                m = len(node_ratios)
                node_geo = math.exp(sum(math.log(r) for r in node_ratios) / m)
                f.write(f'\nrows with both offscript and node (JIT): {m}; geometric mean offscript/node {node_geo:.2f}\n\n')
                for limit in (10, 5, 3, 2, 1.5):
                    f.write(f'- over {limit}x: {sum(1 for r in node_ratios if r > limit)}\n')
            if jit_effect:
                jit_effect.sort()
                f.write('\n| row | v8 jitless | node | jitless/JIT | warm-up dominated |\n| --- | ---: | ---: | ---: | --- |\n')
                for e, name_, v_, n_, w_ in jit_effect[::-1][:args.top // 2] + jit_effect[:args.top // 2]:
                    f.write(f'| `{name_}` | {v_:.0f} | {n_:.0f} | {e:.2f} | {"yes" if w_ else ""} |\n')
            f.write('\n| row | area | offscript | v8 jitless | qjs | node | ratio | ratio vs node |\n| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |\n')
            for l in body[:args.top]:
                c = l.split('\t')
                f.write(f'| `{c[0]}` | {c[1]} | {c[2]} | {c[3]} | {c[4]} | {c[9]} | {c[6]} | {c[10]} |\n')


def main():
    p = argparse.ArgumentParser()
    sub = p.add_subparsers(dest='cmd', required=True)
    sub.add_parser('list')
    r = sub.add_parser('run')
    r.add_argument('--engine', action='append', required=True)
    r.add_argument('--cache', default=os.path.join(WORK, 'cache'))
    r.add_argument('--rows', default='.')
    r.add_argument('--names')
    r.add_argument('--cpus', default='12,13,14,15')
    r.add_argument('--timeout', type=float, default=60)
    r.add_argument('--out', required=True)
    t = sub.add_parser('table')
    t.add_argument('input')
    t.add_argument('--tsv', required=True)
    t.add_argument('--md')
    t.add_argument('--top', type=int, default=50)
    args = p.parse_args()
    if args.cmd == 'list':
        for r in ROWS:
            print(r['area'], r['name'])
        print(len(ROWS), 'rows', file=sys.stderr)
    elif args.cmd == 'run':
        cmd_run(args)
    else:
        cmd_table(args)


if __name__ == '__main__':
    main()
