function check(value, label) { if (!value) throw new Error(label); }

// An argument with @@matchAll receives the receiver string.
var result = {};
var seen = null;
var matcher = {};
matcher[Symbol.matchAll] = function (text) { seen = { self: this, text: text }; return result; };
check('abc'.matchAll(matcher) === result, 'custom matcher result returned');
check(seen.self === matcher && seen.text === 'abc', 'custom matcher receives this and the string');

// Primitive arguments reach their prototype's @@matchAll with the primitive as this.
Number.prototype[Symbol.matchAll] = function (text) { 'use strict'; return typeof this + ':' + text; };
check('x'.matchAll(1) === 'number:x', 'primitive matcher keeps its primitive receiver');
var threw = false;
try { String.prototype.matchAll.call(undefined, 'a'); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'undefined receiver throws TypeError');
threw = false;
try { new String.prototype.matchAll('a'); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'matchAll is not a constructor');
check(String.prototype.matchAll.length === 1, 'length');
check(String.prototype.matchAll.name === 'matchAll', 'name');
check(Object.getOwnPropertyDescriptor(String.prototype, 'matchAll').enumerable === false, 'non-enumerable');
