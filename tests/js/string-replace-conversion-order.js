function check(value, label) { if (!value) throw new Error(label); }

// The search value is converted to a string before the replacement value.
var log = [];
var search = { toString: function () { log.push('search'); throw new RangeError('search'); } };
var replacement = { toString: function () { log.push('replacement'); return 'x'; } };
var threw = null;
try { 'abc'.replace(search, replacement); } catch (error) { threw = error; }
check(threw instanceof RangeError && threw.message === 'search', 'search conversion error is raised');
check(log.join() === 'search', 'replacement is not converted after a failing search conversion');

log = [];
var ok = 'a-b'.replace({ toString: function () { log.push('search'); return '-'; } }, { toString: function () { log.push('replacement'); return '+'; } });
check(ok === 'a+b', 'replacement string applied');
check(log.join() === 'search,replacement', 'search converted before replacement');
