function check(value, label) { if (!value) throw new Error(label); }
class Sub extends Array {}
var identity = function (x) { return x; };

var a = [1, 2];
check(a.map(identity).constructor === Array, 'default species before any change');

// A redefined Array[Symbol.species] is observed by the next call.
var originalSpecies = Object.getOwnPropertyDescriptor(Array, Symbol.species);
Object.defineProperty(Array, Symbol.species, { get: function () { return Sub; }, configurable: true });
check(a.map(identity) instanceof Sub, 'species getter change takes effect');
Object.defineProperty(Array, Symbol.species, originalSpecies);
check(a.map(identity).constructor === Array, 'species getter restored');

// A changed Array.prototype.constructor is observed by the next call.
var originalConstructor = Array.prototype.constructor;
Array.prototype.constructor = Sub;
check(a.map(identity) instanceof Sub, 'Array.prototype.constructor change takes effect');
Array.prototype.constructor = originalConstructor;
check(a.map(identity).constructor === Array, 'Array.prototype.constructor restored');

// An own constructor on one receiver affects only that receiver.
var b = [3, 4];
b.constructor = Sub;
check(b.map(identity) instanceof Sub, 'own constructor on the receiver takes effect');
check(a.map(identity).constructor === Array, 'other arrays unaffected by an own constructor');

// A getter that observes the lookup must run exactly as the spec requires.
var seen = 0;
var watched = [5];
Object.defineProperty(watched, 'constructor', { get: function () { seen++; return Array; }, configurable: true });
var mapped = watched.map(identity);
check(seen === 1, 'accessor own constructor is read once');
check(mapped.constructor === Array, 'accessor own constructor yields an ordinary result');
