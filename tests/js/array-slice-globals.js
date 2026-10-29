function check(value, label) { if (!value) throw new Error(label); }

// Array.prototype.slice keeps its working variables local: user globals with the same names survive.
var result = 'user result';
var n = 'user n';

var sliced = [1, 2, 3, 4].slice(1, 3);
check(result === 'user result', 'slice leaves a global result alone');
check(n === 'user n', 'slice leaves a global n alone');
check(sliced.length === 2 && sliced[0] === 2 && sliced[1] === 3, 'slice result');

// The receiver is converted with ToObject, so primitive strings slice as array-like objects.
var fromString = Array.prototype.slice.call('abc', 1);
check(fromString.length === 2 && fromString[0] === 'b' && fromString[1] === 'c', 'slice on a string receiver');
check(result === 'user result' && n === 'user n', 'globals still intact after string slice');
