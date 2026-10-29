function check(value, label) { if (!value) throw new Error(label); }

check((123.456).toExponential(2) === '1.23e+2', 'fraction digits round');
check((0).toExponential(2) === '0.00e+0', 'zero with fraction digits');
check((0).toExponential() === '0e+0', 'zero shortest');
check((-1.5e-7).toExponential(3) === '-1.500e-7', 'negative small value');
check((9.99).toExponential(1) === '1.0e+1', 'rounding carries into exponent');
check((123).toExponential() === '1.23e+2', 'shortest digits');
check((1e21).toExponential(0) === '1e+21', 'zero fraction digits');
check((5e-324).toExponential() === '5e-324', 'smallest subnormal shortest');
check((0.1).toExponential(20) === '1.00000000000000005551e-1', 'exact binary expansion');
check(Infinity.toExponential(1) === 'Infinity', 'Infinity');
check(NaN.toExponential(200) === 'NaN', 'NaN checked before range');
var threw = false;
try { (1).toExponential(101); } catch (error) { threw = error instanceof RangeError; }
check(threw, 'fraction digits above 100 throw RangeError');
threw = false;
try { (1).toExponential(-1); } catch (error) { threw = error instanceof RangeError; }
check(threw, 'negative fraction digits throw RangeError');
check(Number.prototype.toExponential.length === 1, 'length');
check(Object.getOwnPropertyDescriptor(Number.prototype, 'toExponential').enumerable === false, 'non-enumerable');
