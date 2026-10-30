function check(value, label) { if (!value) throw new Error(label); }

// An argument with @@matchAll receives the receiver string.
var result = {};
var seen = null;
var matcher = {};
matcher[Symbol.matchAll] = function (text) { seen = { self: this, text: text }; return result; };
check('abc'.matchAll(matcher) === result, 'custom matcher result returned');
check(seen.self === matcher && seen.text === 'abc', 'custom matcher receives this and the string');

// Primitive arguments are not looked up for @@matchAll on their prototypes.
var primitiveReads = 0;
Object.defineProperty(Number.prototype, Symbol.matchAll, { get: function () { primitiveReads++; return undefined; }, configurable: true });
try { 'x'.matchAll(1); } catch (error) { }
check(primitiveReads === 0, 'primitive argument does not read its prototype @@matchAll');
delete Number.prototype[Symbol.matchAll];
var threw = false;
try { String.prototype.matchAll.call(undefined, 'a'); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'undefined receiver throws TypeError');
threw = false;
try { new String.prototype.matchAll('a'); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'matchAll is not a constructor');
check(String.prototype.matchAll.length === 1, 'length');
check(String.prototype.matchAll.name === 'matchAll', 'name');
check(Object.getOwnPropertyDescriptor(String.prototype, 'matchAll').enumerable === false, 'non-enumerable');
