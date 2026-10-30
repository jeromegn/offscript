function check(value, label) { if (!value) throw new Error(label); }

// A subclass result is built through its own constructor.
class Sub extends Array {}
var sub = new Sub(1, 2, 3);
check(sub.map(function (x) { return x + 1; }) instanceof Sub, 'map uses subclass species');
check(sub.filter(function (x) { return x > 1; }) instanceof Sub, 'filter uses subclass species');
check(sub.slice(1) instanceof Sub, 'slice uses subclass species');
check(sub.concat([4]) instanceof Sub, 'concat uses subclass species');

// A species constructor that is not a constructor throws before any element is read.
var reads = 0;
var bad = [1, 2];
bad.constructor = {};
bad.constructor[Symbol.species] = 5;
var threw = null;
try { bad.map(function (x) { reads++; return x; }); } catch (error) { threw = error; }
check(threw instanceof TypeError, 'non-constructor species throws TypeError');
check(reads === 0, 'non-constructor species throws before callback');

// Results are written with CreateDataPropertyOrThrow: a read-only index on the species result throws.
function Locked(length) {
  this.length = length;
  Object.defineProperty(this, 0, { value: 'locked', writable: false, enumerable: true, configurable: false });
}
var locked = [1];
locked.constructor = {};
locked.constructor[Symbol.species] = Locked;
threw = null;
try { locked.map(function (x) { return x; }); } catch (error) { threw = error; }
check(threw instanceof TypeError, 'non-writable species index throws TypeError');

// Ordinary results remain plain arrays.
var plain = [1, 2, 3].map(function (x) { return x * 2; });
check(Array.isArray(plain) && plain.length === 3 && plain[2] === 6, 'ordinary map result');
