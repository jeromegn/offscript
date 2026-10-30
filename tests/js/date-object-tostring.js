function check(value, label) { if (!value) throw new Error(label); }

// Object.prototype.toString reports the Date brand from the [[DateValue]] slot.
check(Object.prototype.toString.call(new Date(0)) === '[object Date]', 'valid Date tag');
check(Object.prototype.toString.call(new Date(NaN)) === '[object Date]', 'invalid Date keeps the tag');
check(Object.prototype.toString.call(Date.UTC) === '[object Function]', 'Date.UTC is a function');

// Date.prototype is an ordinary object, not a Date.
check(Object.prototype.toString.call(Date.prototype) === '[object Object]', 'Date.prototype is not a Date');

// An object that merely inherits from a Date has no [[DateValue]] slot.
check(Object.prototype.toString.call(Object.create(new Date(0))) === '[object Object]', 'inheritor is not a Date');

// An own @@toStringTag still takes precedence over the builtin tag.
var tagged = new Date(0);
tagged[Symbol.toStringTag] = 'Tagged';
check(Object.prototype.toString.call(tagged) === '[object Tagged]', 'own toStringTag wins');

// The method works when copied onto a Date and called through the receiver.
Date.prototype.toString = Object.prototype.toString;
check(new Date(1899, 11).toString() === '[object Date]', 'copied toString reads the brand');
