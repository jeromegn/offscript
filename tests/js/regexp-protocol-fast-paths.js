// RegExp protocol fast paths (docs/regexp-engine.md): String methods calling
// a plain RegExp's builtin @@method directly, @@split and @@matchAll without
// the species lookup, flags getter or Construct, @@search without a match
// array, and the lastIndex cell. Every observable change takes the
// specification's path. The output matches Node.
function show() {
  var parts = [];
  for (var i = 0; i < arguments.length; i++) parts.push(JSON.stringify(arguments[i]));
  console.log(parts.join(' '));
}

// The fast paths themselves.
var re = /a(b)?/g;
show('x ab a ab'.replace(re, '[$1]'), re.lastIndex);
show('a,b,,c'.split(/,/), 'a,b'.split(/(,)/, 2), 'a,b,c'.split(/,/, 0), 'abc'.split(/x*/));
show(''.split(/x/), ''.split(/(?:)/), ''.split(/x?/y));
show('xxabyy'.search(/ab/), 'xx'.search(/ab/), 'ab'.search(/b/y), 'b'.search(/b/y));
var sticky = /b/y; sticky.lastIndex = 5;
show('ab'.search(sticky), sticky.lastIndex);
var global = /b/g; global.lastIndex = 2;
show('abc'.search(global), global.lastIndex);
show([...'a1b2c3'.matchAll(/\d/g)].map(m => m[0] + m.index));
show([...'x1y22'.matchAll(/(?<d>\d+)/g)].map(m => m.groups.d));
var carried = /a/g; carried.lastIndex = 2;
show([...'aaaa'.matchAll(carried)].map(m => m.index), carried.lastIndex);
show('aXbX'.replaceAll(/X/g, '-'), 'abc'.match(/b/).index, 'abcb'.match(/b/g));
show('abc'.match('b')[0], 'abc'.search('c'), [...'abab'.matchAll('b')].length);
show('\u{1D7D8}\u{1D7D9}'.split(/(?:)/u).length, '\u{1D7D8}\u{1D7D9}'.split(/(?:)/).length);
show('a\u{1D7D8}'.search(/\uDFD8/u), 'a\u{1D7D8}'.search(/\uDFD8/));
show('A-b-C'.split(/-/i), 'a1b2'.split(/\d/, 1), 'a1b2'.split(/(\d)/));
try { 'a'.replaceAll(/a/, 'b'); } catch (e) { show('replaceAll', e.constructor.name); }
try { 'a'.matchAll(/a/); } catch (e) { show('matchAll', e.constructor.name); }

// A non-writable lastIndex: the specification's Set throws.
var frozen = /b/g;
Object.defineProperty(frozen, 'lastIndex', { writable: false, value: 0 });
try { show('abc'.search(frozen)); } catch (e) { show('search', e.constructor.name); }
var frozenOne = /b/;
Object.defineProperty(frozenOne, 'lastIndex', { writable: false, value: 3 });
try { show('abc'.search(frozenOne)); } catch (e) { show('search', e.constructor.name); }
// An object lastIndex is set to 0 before exec reads it, and restored.
var boxed = /b/;
var box = { valueOf() { show('valueOf'); return 0; } };
boxed.lastIndex = box;
show('abc'.search(boxed), boxed.lastIndex === box);
var negativeZero = /b/g; negativeZero.lastIndex = -0;
show('abc'.search(negativeZero), Object.is(negativeZero.lastIndex, -0));

// A subclass and its species.
class Sub extends RegExp {}
show('a-b'.split(new Sub('-')), [...'a1b2'.matchAll(new Sub('\\d', 'g'))].length);
var made = [];
class Species extends RegExp {
  static get [Symbol.species]() { made.push('species'); return RegExp; }
}
show('a-b'.split(new Species('-')), made);

// An own property: constructor, flags, exec, Symbol.split, Symbol.match.
var ownConstructor = /-/;
ownConstructor.constructor = function () {};
try { show('a-b'.split(ownConstructor)); } catch (e) { show('own constructor', e.constructor.name); }
var ownFlags = /-/;
Object.defineProperty(ownFlags, 'flags', { value: 'gy' });
show('a-b'.split(ownFlags));
var ownExec = /b/;
ownExec.exec = function (s) { show('own exec', s); return null; };
show('abc'.search(ownExec), 'abc'.replace(ownExec, 'x'), 'a-b'.split(/-/));
var ownSplit = /-/;
ownSplit[Symbol.split] = function () { return 'own split'; };
show('a-b'.split(ownSplit));
var ownMatch = /-/;
var matchReads = 0;
Object.defineProperty(ownMatch, Symbol.match, { get() { matchReads++; return true; } });
show('a-b'.split(ownMatch), matchReads);

// Modified prototype getters and methods.
var flagsDescriptor = Object.getOwnPropertyDescriptor(RegExp.prototype, 'flags');
var flagReads = [];
Object.defineProperty(RegExp.prototype, 'flags', {
  get() { flagReads.push('flags'); return flagsDescriptor.get.call(this); }, configurable: true
});
show('a-b'.split(/-/), [...'a1b2'.matchAll(/\d/g)].length, 'aa'.replaceAll(/a/g, 'b'), flagReads);
Object.defineProperty(RegExp.prototype, 'flags', flagsDescriptor);
var unicodeDescriptor = Object.getOwnPropertyDescriptor(RegExp.prototype, 'unicode');
Object.defineProperty(RegExp.prototype, 'unicode', { get() { return true; }, configurable: true });
show('\u{1D7D8}'.split(/(?:)/).length);
Object.defineProperty(RegExp.prototype, 'unicode', unicodeDescriptor);
var replace = RegExp.prototype[Symbol.replace];
RegExp.prototype[Symbol.replace] = function () { return 'patched replace'; };
show('abc'.replace(/b/, 'x'), 'abc'.replaceAll(/b/g, 'x'));
RegExp.prototype[Symbol.replace] = replace;
show('abc'.replace(/b/, 'x'));
var search = RegExp.prototype[Symbol.search];
Object.defineProperty(RegExp.prototype, Symbol.search, {
  get() { return function () { return 'patched search'; }; }, configurable: true
});
show('abc'.search(/b/), 'abc'.search('b'));
Object.defineProperty(RegExp.prototype, Symbol.search, { value: search, writable: true, configurable: true });
show('abc'.search(/b/));
var match = RegExp.prototype[Symbol.match];
delete RegExp.prototype[Symbol.match];
try { 'abc'.match(/b/); } catch (e) { show('match', e.constructor.name); }
show('a-b'.split(/-/), 'abc'.search(/c/));
RegExp.prototype[Symbol.match] = match;
show('abc'.match(/b/)[0]);
var matchAll = RegExp.prototype[Symbol.matchAll];
RegExp.prototype[Symbol.matchAll] = function () { return ['patched matchAll'][Symbol.iterator](); };
show([...'abc'.matchAll(/b/g)], [...'abc'.matchAll('b')]);
RegExp.prototype[Symbol.matchAll] = matchAll;
var split = RegExp.prototype[Symbol.split];
RegExp.prototype[Symbol.split] = function () { return 'patched split'; };
show('a-b'.split(/-/));
RegExp.prototype[Symbol.split] = split;

// The prototype's constructor and %RegExp%'s species.
var constructor = RegExp.prototype.constructor;
var constructed = 0;
function Other(pattern, flags) { constructed++; return new constructor(pattern, flags); }
Other[Symbol.species] = Other;
RegExp.prototype.constructor = Other;
show('a-b'.split(/-/), [...'a1'.matchAll(/\d/g)].length, constructed);
RegExp.prototype.constructor = constructor;
show('a-b'.split(/-/), constructed);
var speciesDescriptor = Object.getOwnPropertyDescriptor(RegExp, Symbol.species);
var speciesReads = 0;
Object.defineProperty(RegExp, Symbol.species, {
  get() { speciesReads++; return RegExp; }, configurable: true
});
show('a-b'.split(/-/), [...'a1'.matchAll(/\d/g)].length, speciesReads);
Object.defineProperty(RegExp, Symbol.species, speciesDescriptor);
show('a-b'.split(/-/), speciesReads);
var matchDescriptor = Object.getOwnPropertyDescriptor(RegExp.prototype, Symbol.match);
var isRegExpReads = 0;
Object.defineProperty(RegExp.prototype, Symbol.match, {
  get() { isRegExpReads++; return match; }, configurable: true
});
show('a-b'.split(/-/), isRegExpReads);
Object.defineProperty(RegExp.prototype, Symbol.match, matchDescriptor);

// The limit's conversion runs after the splitter exists; changing exec or
// recompiling the RegExp then affects only later matching.
var exec = RegExp.prototype.exec;
var limited = /-/;
show('a-b-c'.split(limited, {
  valueOf() {
    RegExp.prototype.exec = function (s) { show('patched exec', this.source, this.flags, this.lastIndex); return null; };
    return 5;
  }
}));
RegExp.prototype.exec = exec;
var recompiled = /-/;
show('a-b+c'.split(recompiled, { valueOf() { recompiled.compile('\\+'); return 5; } }), recompiled.source);
show('a-b'.split(/-/));
