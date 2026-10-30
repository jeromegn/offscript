function check(value, label) { if (!value) throw new Error(label); }

// Locale-sensitive case mapping uses the default mappings.
check('abc'.toLocaleUpperCase() === 'ABC', 'toLocaleUpperCase');
check('ABC'.toLocaleLowerCase() === 'abc', 'toLocaleLowerCase');
check('ß'.toLocaleUpperCase() === 'SS', 'toLocaleUpperCase sharp s');
check(String.prototype.toLocaleUpperCase.length === 0, 'toLocaleUpperCase length');
check(String.prototype.toLocaleLowerCase.name === 'toLocaleLowerCase', 'toLocaleLowerCase name');
var threw = false;
try { String.prototype.toLocaleUpperCase.call(null); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'toLocaleUpperCase null this throws TypeError');
threw = false;
try { new String.prototype.toLocaleLowerCase(); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'toLocaleLowerCase is not a constructor');

// Strings whose receiver is an object with a numeric toString.
var holder = { toString: function () { return 'Q'; } };
check(String.prototype.toLocaleUpperCase.call(holder) === 'Q', 'toLocaleUpperCase ToString(this)');
