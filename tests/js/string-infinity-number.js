function check(value, label) { if (!value) throw new Error(label); }

check(isNaN('Infinity') === false, "isNaN('Infinity') is false");
check(isNaN('-Infinity') === false, "isNaN('-Infinity') is false");
check(isNaN('+Infinity') === false, "isNaN('+Infinity') is false");
check(isNaN('this is not a number') === true, 'isNaN of a non-numeric string');
check(isNaN('Infinit') === true, 'a prefix of Infinity is not a number');
check(isNaN('Infinityx') === true, 'Infinity followed by other text is not a number');
check(Number('Infinity') === Infinity, "Number('Infinity')");
check(Number('-Infinity') === -Infinity, "Number('-Infinity')");
check(Number(' Infinity ') === Infinity, 'surrounding whitespace is trimmed');
check(isNaN(undefined) === true && isNaN(null) === false, 'isNaN of undefined and null');
