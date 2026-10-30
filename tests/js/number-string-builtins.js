function check(value, label) { if (!value) throw new Error(label); }

// Infinity and -Infinity string conversions.
check(Number('Infinity') === Infinity, 'Number("Infinity")');
check(Number('-Infinity') === -Infinity, 'Number("-Infinity")');
check(Number('+Infinity') === Infinity, 'Number("+Infinity")');
check(isNaN(Number('Infinityx')), 'Number("Infinityx") is NaN');
check(isNaN(Number('Infi')), 'Number("Infi") is NaN');

// Constructor lengths are 1 and remain constructors.
check(Number.length === 1, 'Number.length');
check(String.length === 1, 'String.length');
check(Object.getOwnPropertyDescriptor(Number, 'parseInt').enumerable === false, 'Number.parseInt non-enumerable');
