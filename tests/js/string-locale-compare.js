function check(value, label) { if (!value) throw new Error(label); }

check('a'.localeCompare('a') === 0, 'equal strings');
check('a'.localeCompare('b') === -1, 'less');
check('b'.localeCompare('a') === 1, 'greater');
check('😀'.localeCompare('￿') === -1, 'compares UTF-16 code units');
check('h'.localeCompare(new String('h')) === 0, 'String object argument');
check(String(undefined).localeCompare() === 0, 'missing argument is "undefined"');
check('undefined'.localeCompare() === 0, 'missing argument equals "undefined"');
check('null'.localeCompare(null) === 0, 'null argument is "null"');
var threw = false;
try { String.prototype.localeCompare.call(undefined, 'a'); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'null or undefined receiver throws TypeError');
threw = false;
try { new String.prototype.localeCompare('a'); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'localeCompare is not a constructor');
check(String.prototype.localeCompare.length === 1, 'length');
check(Object.getOwnPropertyDescriptor(String.prototype, 'localeCompare').enumerable === false, 'non-enumerable');
